use crate::{
    error::AppResult,
    models::{
        mpesa::MpesaKind,
        payment::{Payment, PaymentStatus},
    },
};
use serde_json::Value;
use sqlx::{PgConnection, PgExecutor, Postgres, QueryBuilder};
use uuid::Uuid;

pub struct NewPayment<'a> {
    pub order_id: Uuid,
    pub phone: &'a str,
    pub amount_cents: i64,
    pub kind: MpesaKind,
    pub shortcode: &'a str,
    pub till_number: Option<&'a str>,
}

pub async fn insert(db: impl PgExecutor<'_>, p: &NewPayment<'_>) -> AppResult<Payment> {
    Ok(sqlx::query_as(
        "INSERT INTO payments (order_id, phone, amount_cents, kind, shortcode, till_number)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(p.order_id)
    .bind(p.phone)
    .bind(p.amount_cents)
    .bind(p.kind)
    .bind(p.shortcode)
    .bind(p.till_number)
    .fetch_one(db)
    .await?)
}

pub async fn find_by_checkout_id(
    db: impl PgExecutor<'_>,
    checkout_request_id: &str,
) -> AppResult<Option<Payment>> {
    Ok(
        sqlx::query_as("SELECT * FROM payments WHERE checkout_request_id = $1")
            .bind(checkout_request_id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_for_update(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<Option<Payment>> {
    Ok(
        sqlx::query_as("SELECT * FROM payments WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn latest_for_order(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
) -> AppResult<Option<Payment>> {
    Ok(sqlx::query_as(
        "SELECT * FROM payments WHERE order_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(order_id)
    .fetch_optional(db)
    .await?)
}

pub async fn has_pending(db: impl PgExecutor<'_>, order_id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM payments WHERE order_id = $1 AND status = 'pending')",
    )
    .bind(order_id)
    .fetch_one(db)
    .await?)
}

/// Attempts that actually reached M-Pesa (a prompt may have been shown).
pub async fn count_sent_for_order(db: impl PgExecutor<'_>, order_id: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM payments WHERE order_id = $1 AND checkout_request_id IS NOT NULL",
    )
    .bind(order_id)
    .fetch_one(db)
    .await?)
}

pub async fn count_recent_for_phone(
    db: impl PgExecutor<'_>,
    phone: &str,
    minutes: i32,
) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM payments
         WHERE phone = $1 AND checkout_request_id IS NOT NULL
           AND created_at > now() - make_interval(mins => $2)",
    )
    .bind(phone)
    .bind(minutes)
    .fetch_one(db)
    .await?)
}

pub async fn set_request_ids(
    db: impl PgExecutor<'_>,
    id: Uuid,
    merchant: &str,
    checkout: &str,
) -> AppResult<()> {
    sqlx::query("UPDATE payments SET merchant_request_id = $2, checkout_request_id = $3, updated_at = now() WHERE id = $1")
        .bind(id).bind(merchant).bind(checkout).execute(db).await?;
    Ok(())
}

pub struct Finalize<'a> {
    pub status: PaymentStatus,
    pub result_code: Option<i32>,
    pub result_desc: Option<&'a str>,
    pub receipt: Option<&'a str>,
    pub raw: Option<&'a Value>,
    pub review_reason: Option<&'a str>, // Some = flag for an admin
}

pub async fn finalize(db: impl PgExecutor<'_>, id: Uuid, f: &Finalize<'_>) -> AppResult<()> {
    sqlx::query(
        "UPDATE payments SET
            status = $2, result_code = $3, result_desc = $4,
            mpesa_receipt = COALESCE($5, mpesa_receipt),
            raw_callback = COALESCE($6, raw_callback),
            needs_review = ($7::text IS NOT NULL), review_reason = $7,
            updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(f.status)
    .bind(f.result_code)
    .bind(f.result_desc)
    .bind(f.receipt)
    .bind(f.raw)
    .bind(f.review_reason)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn set_receipt_if_missing(
    db: impl PgExecutor<'_>,
    id: Uuid,
    receipt: &str,
) -> AppResult<()> {
    sqlx::query("UPDATE payments SET mpesa_receipt = $2, updated_at = now() WHERE id = $1 AND mpesa_receipt IS NULL")
        .bind(id).bind(receipt).execute(db).await?;
    Ok(())
}

/// Pending payments old enough to query but not yet given up on.
pub async fn list_stale_pending(
    db: impl PgExecutor<'_>,
    min_age_secs: f64,
    max_age_secs: f64,
    limit: i64,
) -> AppResult<Vec<Payment>> {
    Ok(sqlx::query_as(
        "SELECT * FROM payments
         WHERE status = 'pending' AND checkout_request_id IS NOT NULL
           AND created_at < now() - make_interval(secs => $1)
           AND created_at > now() - make_interval(secs => $2)
         ORDER BY created_at LIMIT $3",
    )
    .bind(min_age_secs)
    .bind(max_age_secs)
    .bind(limit)
    .fetch_all(db)
    .await?)
}

/// Pending for too long with no answer: stop waiting, and flag it so a human checks the M-Pesa statement.
pub async fn time_out_ancient(db: impl PgExecutor<'_>, max_age_secs: f64) -> AppResult<u64> {
    Ok(sqlx::query(
        "UPDATE payments SET status = 'timed_out', needs_review = TRUE, review_reason = 'no_result',
                result_desc = COALESCE(result_desc, 'no result received'), updated_at = now()
         WHERE status = 'pending' AND created_at < now() - make_interval(secs => $1)",
    )
    .bind(max_age_secs).execute(db).await?.rows_affected())
}

#[derive(Default)]
pub struct Filter {
    pub problem: bool,
    pub status: Option<PaymentStatus>,
}

fn push_filter(qb: &mut QueryBuilder<Postgres>, f: &Filter) {
    qb.push(" WHERE TRUE");
    if f.problem {
        qb.push(" AND needs_review");
    }
    if let Some(s) = f.status {
        qb.push(" AND status = ").push_bind(s);
    }
}

pub async fn list(
    conn: &mut PgConnection,
    f: &Filter,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<Payment>, i64)> {
    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM payments");
    push_filter(&mut count, f);
    let (total,): (i64,) = count.build_query_as().fetch_one(&mut *conn).await?;

    let mut rows = QueryBuilder::new("SELECT * FROM payments");
    push_filter(&mut rows, f);
    rows.push(" ORDER BY created_at DESC LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let items = rows
        .build_query_as::<Payment>()
        .fetch_all(&mut *conn)
        .await?;
    Ok((items, total))
}

pub async fn resolve_review(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<Option<Payment>> {
    Ok(sqlx::query_as("UPDATE payments SET needs_review = FALSE, updated_at = now() WHERE id = $1 AND needs_review RETURNING *")
        .bind(id).fetch_optional(db).await?)
}
