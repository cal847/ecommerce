use crate::{
    error::AppResult,
    models::order::{CheckoutLine, Order, OrderItem, OrderStatus},
};
use sqlx::{PgConnection, PgExecutor, PgPool};
use uuid::Uuid;

#[derive(Default)]
pub struct Filter {
    pub status: Option<OrderStatus>,
    pub q: Option<String>, // order number, or part of a phone number
}

pub async fn list(
    conn: &mut PgConnection,
    filter: &Filter,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<Order>, i64)> {
    let total = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM orders
         WHERE ($1::order_status IS NULL OR status = $1)
           AND ($2::text IS NULL OR order_number::text ILIKE '%' || $2 || '%'
                OR customer_phone ILIKE '%' || $2 || '%')",
    )
    .bind(filter.status)
    .bind(filter.q.as_deref())
    .fetch_one(&mut *conn)
    .await?;

    let items = sqlx::query_as::<_, Order>(
        "SELECT * FROM orders
         WHERE ($1::order_status IS NULL OR status = $1)
           AND ($2::text IS NULL OR order_number::text ILIKE '%' || $2 || '%'
                OR customer_phone ILIKE '%' || $2 || '%')
         ORDER BY created_at DESC
         LIMIT $3 OFFSET $4",
    )
    .bind(filter.status)
    .bind(filter.q.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;

    Ok((items, total))
}

pub async fn find(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Order>> {
    Ok(
        sqlx::query_as::<_, Order>("SELECT * FROM orders WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn find_for_update(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Order>> {
    Ok(
        sqlx::query_as::<_, Order>("SELECT * FROM orders WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn set_status(conn: &mut PgConnection, id: Uuid, status: OrderStatus) -> AppResult<()> {
    sqlx::query("UPDATE orders SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(status)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn claim(
    conn: &mut PgConnection,
    token: Uuid,
    phone: &str,
    user_id: Uuid,
) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "UPDATE orders
         SET user_id = $3, updated_at = now()
         WHERE public_token = $1 AND customer_phone = $2
           AND (user_id IS NULL OR user_id = $3)
         RETURNING id",
    )
    .bind(token)
    .bind(phone)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn checkout_id(
    conn: &mut PgConnection,
    scope: &str,
    key: &str,
) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM orders WHERE idempotency_scope = $1 AND idempotency_key = $2",
    )
    .bind(scope)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn checkout_lines(
    conn: &mut PgConnection,
    cart_id: Uuid,
) -> AppResult<Vec<CheckoutLine>> {
    Ok(sqlx::query_as::<_, CheckoutLine>(
        "SELECT ci.variant_id, ci.quantity, v.price_cents, v.sku, v.name AS variant_name,
                p.name AS product_name, (v.is_active AND p.is_active) AS sellable,
                v.stock_on_hand AS on_hand
         FROM cart_items ci
         JOIN product_variants v ON v.id = ci.variant_id
         JOIN products p ON p.id = v.product_id
         WHERE ci.cart_id = $1
         ORDER BY v.id
         FOR UPDATE OF v",
    )
    .bind(cart_id)
    .fetch_all(&mut *conn)
    .await?)
}

pub async fn reserved_quantity(conn: &mut PgConnection, variant_id: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::bigint FROM stock_reservations
         WHERE variant_id = $1 AND status = 'active' AND expires_at > now()",
    )
    .bind(variant_id)
    .fetch_one(&mut *conn)
    .await?)
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_order(
    conn: &mut PgConnection,
    user_id: Option<Uuid>,
    name: &str,
    phone: &str,
    address: &str,
    notes: &Option<String>,
    subtotal: i64,
    fee: i64,
    total: i64,
    scope: &str,
    key: &str,
) -> Result<Order, sqlx::Error> {
    sqlx::query_as::<_, Order>(
        "INSERT INTO orders (user_id, customer_name, customer_phone, delivery_address, delivery_notes,
                             subtotal_cents, delivery_fee_cents, total_cents, idempotency_scope, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING *",
    )
    .bind(user_id)
    .bind(name)
    .bind(phone)
    .bind(address)
    .bind(notes)
    .bind(subtotal)
    .bind(fee)
    .bind(total)
    .bind(scope)
    .bind(key)
    .fetch_one(&mut *conn)
    .await
}

pub async fn insert_order_item(
    conn: &mut PgConnection,
    order_id: Uuid,
    line: &CheckoutLine,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO order_items (order_id, variant_id, product_name, variant_name, sku, unit_price_cents, quantity)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(order_id)
    .bind(line.variant_id)
    .bind(&line.product_name)
    .bind(&line.variant_name)
    .bind(&line.sku)
    .bind(line.price_cents)
    .bind(line.quantity)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn insert_reservation(
    conn: &mut PgConnection,
    order_id: Uuid,
    variant_id: Uuid,
    quantity: i32,
    ttl_minutes: i32,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO stock_reservations (order_id, variant_id, quantity, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(mins => $4))",
    )
    .bind(order_id)
    .bind(variant_id)
    .bind(quantity)
    .bind(ttl_minutes)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn insert_order_history(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
    from: Option<OrderStatus>,
    to: OrderStatus,
    changed_by: Option<Uuid>,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(order_id)
    .bind(from)
    .bind(to)
    .bind(changed_by)
    .bind(note)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn record_placed(
    conn: &mut PgConnection,
    order_id: Uuid,
    user_id: Option<Uuid>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, NULL, 'pending_payment', $2, 'order placed')",
    )
    .bind(order_id)
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub struct OrderParts {
    pub order: Order,
    pub items: Vec<OrderItem>,
    pub payment_expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn load_view(conn: &mut PgConnection, id: Uuid) -> AppResult<OrderParts> {
    let order = sqlx::query_as::<_, Order>("SELECT * FROM orders WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    let items = sqlx::query_as::<_, OrderItem>(
        "SELECT * FROM order_items WHERE order_id = $1 ORDER BY product_name, variant_name",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    let payment_expires_at = sqlx::query_scalar(
        "SELECT MAX(expires_at) FROM stock_reservations WHERE order_id = $1 AND status = 'active'",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(OrderParts {
        order,
        items,
        payment_expires_at,
    })
}

pub async fn find_for_owner(
    conn: &mut PgConnection,
    token: Uuid,
    owner_id: Uuid,
    for_update: bool,
) -> AppResult<Option<Uuid>> {
    let lock = if for_update { " FOR UPDATE" } else { "" };
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM orders WHERE public_token = $1 AND user_id = $2{lock}"
    )))
    .bind(token)
    .bind(owner_id)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn find_for_phone(
    conn: &mut PgConnection,
    token: Uuid,
    phone: &str,
    for_update: bool,
) -> AppResult<Option<Uuid>> {
    let lock = if for_update { " FOR UPDATE" } else { "" };
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM orders WHERE public_token = $1 AND customer_phone = $2{lock}"
    )))
    .bind(token)
    .bind(phone)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn history(
    db: &PgPool,
    user_id: Uuid,
    per_page: i64,
    offset: i64,
) -> AppResult<(i64, Vec<Order>)> {
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(db)
        .await?;
    let items = sqlx::query_as::<_, Order>(
        "SELECT * FROM orders WHERE user_id = $1 ORDER BY created_at DESC LIMIT $2 OFFSET $3",
    )
    .bind(user_id)
    .bind(per_page)
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok((total, items))
}

pub async fn status(conn: &mut PgConnection, id: Uuid) -> AppResult<OrderStatus> {
    Ok(
        sqlx::query_scalar("SELECT status FROM orders WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn has_pending_payment(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM payments WHERE order_id = $1 AND status = 'pending')",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn cancel_order(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE orders SET status = 'cancelled', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE stock_reservations SET status = 'released' WHERE order_id = $1 AND status = 'active'")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn record_cancellation(
    conn: &mut PgConnection,
    id: Uuid,
    actor: Option<Uuid>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, 'pending_payment', 'cancelled', $2, 'cancelled by customer')",
    )
    .bind(id)
    .bind(actor)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn expire_stale(db: &PgPool) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "WITH stale AS (
             SELECT o.id FROM orders o
             WHERE o.status = 'pending_payment'
               AND NOT EXISTS (SELECT 1 FROM stock_reservations r
                               WHERE r.order_id = o.id AND r.status = 'active' AND r.expires_at > now())
             ORDER BY o.created_at LIMIT 100
             FOR UPDATE OF o SKIP LOCKED
         ),
         cancelled AS (
             UPDATE orders SET status = 'cancelled', updated_at = now()
             WHERE id IN (SELECT id FROM stale) RETURNING id
         ),
         released AS (
             UPDATE stock_reservations SET status = 'released'
             WHERE order_id IN (SELECT id FROM cancelled) AND status = 'active' RETURNING order_id
         ),
         history AS (
             INSERT INTO order_status_history (order_id, from_status, to_status, note)
             SELECT id, 'pending_payment', 'cancelled', 'payment window expired' FROM cancelled
         )
         SELECT COUNT(*) FROM cancelled",
    )
    .fetch_one(db)
    .await?)
}

pub async fn find_id_for_owner(
    db: impl PgExecutor<'_>,
    token: Uuid,
    user: Uuid,
) -> AppResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM orders WHERE public_token = $1 AND user_id = $2")
            .bind(token)
            .bind(user)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn find_id_for_phone(
    db: impl PgExecutor<'_>,
    token: Uuid,
    phone: &str,
) -> AppResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM orders WHERE public_token = $1 AND customer_phone = $2")
            .bind(token)
            .bind(phone)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn decrement_stock(db: impl PgExecutor<'_>, variant_id: Uuid, qty: i32) -> AppResult<()> {
    sqlx::query("UPDATE product_variants SET stock_on_hand = stock_on_hand - $2 WHERE id = $1")
        .bind(variant_id)
        .bind(qty)
        .execute(db)
        .await?;
    Ok(())
}
