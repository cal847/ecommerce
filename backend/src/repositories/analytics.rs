use crate::{
    error::AppResult,
    models::{
        analytics::{LowStockItem, RevenuePoint, ReviewSummary, TopGroup, TopProduct, TopSort},
        order::OrderStatus,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{PgConnection, PgExecutor, Postgres, QueryBuilder};

/// One row per bucket between the dates, zero-filled. Each order has exactly one `paid` history row
/// (the state machine only allows paid from pending_payment), so nothing is counted twice.
pub async fn revenue_series(
    db: impl PgExecutor<'_>,
    unit: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    from_date: NaiveDate,
    to_date: NaiveDate,
) -> AppResult<Vec<RevenuePoint>> {
    Ok(sqlx::query_as(
        "WITH paid AS (
             SELECT date_trunc($1::text, h.created_at AT TIME ZONE 'Africa/Nairobi') AS bucket,
                    o.total_cents, o.subtotal_cents, o.delivery_fee_cents
             FROM order_status_history h
             JOIN orders o ON o.id = h.order_id
             WHERE h.to_status = 'paid' AND h.created_at >= $2 AND h.created_at < $3
         )
         SELECT s.bucket::date AS period,
                COUNT(p.bucket) AS orders,
                COALESCE(SUM(p.total_cents), 0)::bigint AS revenue_cents,
                COALESCE(SUM(p.subtotal_cents), 0)::bigint AS goods_cents,
                COALESCE(SUM(p.delivery_fee_cents), 0)::bigint AS delivery_cents
         FROM generate_series(
                  date_trunc($1::text, $4::date::timestamp),
                  date_trunc($1::text, $5::date::timestamp),
                  ('1 ' || $1::text)::interval) AS s(bucket)
         LEFT JOIN paid p ON p.bucket = s.bucket
         GROUP BY s.bucket ORDER BY s.bucket",
    )
    .bind(unit)
    .bind(from)
    .bind(to)
    .bind(from_date)
    .bind(to_date)
    .fetch_all(db)
    .await?)
}

/// (orders, revenue_cents) paid inside [from, to).
pub async fn revenue_total(
    db: impl PgExecutor<'_>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> AppResult<(i64, i64)> {
    Ok(sqlx::query_as(
        "SELECT COUNT(*)::bigint, COALESCE(SUM(o.total_cents), 0)::bigint
         FROM order_status_history h JOIN orders o ON o.id = h.order_id
         WHERE h.to_status = 'paid' AND h.created_at >= $1 AND h.created_at < $2",
    )
    .bind(from)
    .bind(to)
    .fetch_one(db)
    .await?)
}

pub async fn top_products(
    db: impl PgExecutor<'_>,
    group: TopGroup,
    sort: TopSort,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: i64,
) -> AppResult<Vec<TopProduct>> {
    let mut qb = QueryBuilder::<Postgres>::new("SELECT ");
    qb.push(match group {
        TopGroup::Product => "v.product_id, MAX(oi.product_name) AS product_name, NULL::text AS variant_name, NULL::text AS sku, ",
        TopGroup::Variant => "NULL::uuid AS product_id, MAX(oi.product_name) AS product_name, MAX(oi.variant_name) AS variant_name, oi.sku AS sku, ",
    });
    qb.push(
        "SUM(oi.quantity)::bigint AS units, SUM(oi.unit_price_cents * oi.quantity)::bigint AS revenue_cents
         FROM order_items oi
         JOIN orders o ON o.id = oi.order_id
         JOIN order_status_history h ON h.order_id = o.id AND h.to_status = 'paid'
         LEFT JOIN product_variants v ON v.id = oi.variant_id
         WHERE h.created_at >= ",
    )
    .push_bind(from).push(" AND h.created_at < ").push_bind(to);
    qb.push(match group {
        // A deleted variant (variant_id is NULL) falls back to the name snapshot.
        TopGroup::Product => {
            " GROUP BY v.product_id, (CASE WHEN v.product_id IS NULL THEN oi.product_name END)"
        }
        TopGroup::Variant => " GROUP BY oi.sku",
    });
    qb.push(match sort {
        TopSort::Revenue => " ORDER BY revenue_cents DESC, units DESC, product_name",
        TopSort::Units => " ORDER BY units DESC, revenue_cents DESC, product_name",
    });
    qb.push(" LIMIT ").push_bind(limit);
    Ok(qb.build_query_as::<TopProduct>().fetch_all(db).await?)
}

/// By the order's current status, for orders created inside [from, to).
pub async fn status_counts(
    db: impl PgExecutor<'_>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> AppResult<Vec<(OrderStatus, i64)>> {
    Ok(sqlx::query_as(
        "SELECT status, COUNT(*)::bigint FROM orders WHERE created_at >= $1 AND created_at < $2 GROUP BY status",
    )
    .bind(from).bind(to).fetch_all(db).await?)
}

pub async fn pending_payment_count(db: impl PgExecutor<'_>) -> AppResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE status = 'pending_payment'")
            .fetch_one(db)
            .await?,
    )
}

fn push_low_stock_from(qb: &mut QueryBuilder<Postgres>, threshold: i32) {
    qb.push(
        " FROM product_variants v
          JOIN products p ON p.id = v.product_id
          LEFT JOIN LATERAL (
              SELECT COALESCE(SUM(sr.quantity), 0)::bigint AS reserved FROM stock_reservations sr
              WHERE sr.variant_id = v.id AND sr.status = 'active' AND sr.expires_at > now()
          ) r ON TRUE
          WHERE v.is_active AND p.is_active AND GREATEST(v.stock_on_hand - r.reserved, 0) <= ",
    )
    .push_bind(threshold);
}

pub async fn low_stock_count(db: impl PgExecutor<'_>, threshold: i32) -> AppResult<i64> {
    let mut qb = QueryBuilder::<Postgres>::new("SELECT COUNT(*)");
    push_low_stock_from(&mut qb, threshold);
    Ok(qb.build_query_scalar::<i64>().fetch_one(db).await?)
}

pub async fn low_stock(
    conn: &mut PgConnection,
    threshold: i32,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<LowStockItem>, i64)> {
    let total = low_stock_count(&mut *conn, threshold).await?;

    let mut qb = QueryBuilder::<Postgres>::new(
        "SELECT p.id AS product_id, v.id AS variant_id, p.name AS product_name, v.name AS variant_name, v.sku,
                v.stock_on_hand, r.reserved::int AS reserved,
                GREATEST(v.stock_on_hand - r.reserved, 0)::int AS available",
    );
    push_low_stock_from(&mut qb, threshold);
    qb.push(" ORDER BY available, p.name, v.name LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let items = qb
        .build_query_as::<LowStockItem>()
        .fetch_all(&mut *conn)
        .await?;
    Ok((items, total))
}

pub async fn review_summary(db: impl PgExecutor<'_>) -> AppResult<ReviewSummary> {
    Ok(sqlx::query_as(
        "SELECT COUNT(*)::bigint AS count, COALESCE(SUM(amount_cents), 0)::bigint AS amount_cents,
                MIN(created_at) AS oldest_at
         FROM payments WHERE needs_review",
    )
    .fetch_one(db)
    .await?)
}
