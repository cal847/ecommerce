use crate::{
    error::{AppError, AppResult},
    models::order::{Order, OrderItem, OrderStatus, OrderView},
    pagination::{Page, clamp},
};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Proof of ownership. Phone is already normalised by the caller.
pub enum Access {
    Owner(Uuid),
    Phone(String),
}

pub async fn load_view(conn: &mut PgConnection, id: Uuid) -> AppResult<OrderView> {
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
    Ok(OrderView {
        order,
        items,
        payment_expires_at,
    })
}

/// Wrong token, wrong phone and someone else's order are all the same "not found",
/// so order tokens can't be probed.
async fn find_id(
    conn: &mut PgConnection,
    token: Uuid,
    access: &Access,
    for_update: bool,
) -> AppResult<Uuid> {
    let lock = if for_update { " FOR UPDATE" } else { "" };
    let id: Option<Uuid> = match access {
        Access::Owner(user) => {
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT id FROM orders WHERE public_token = $1 AND user_id = $2{lock}"
            )))
            .bind(token)
            .bind(user)
            .fetch_optional(&mut *conn)
            .await?
        }
        Access::Phone(phone) => {
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT id FROM orders WHERE public_token = $1 AND customer_phone = $2{lock}"
            )))
            .bind(token)
            .bind(phone)
            .fetch_optional(&mut *conn)
            .await?
        }
    };
    id.ok_or(AppError::NotFound("order"))
}

pub async fn get(db: &PgPool, token: Uuid, access: Access) -> AppResult<OrderView> {
    let mut conn = db.acquire().await?;
    let id = find_id(&mut conn, token, &access, false).await?;
    load_view(&mut conn, id).await
}

pub async fn history(
    db: &PgPool,
    user: Uuid,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<Order>> {
    let (page, per_page) = clamp(page, per_page);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders WHERE user_id = $1")
        .bind(user)
        .fetch_one(db)
        .await?;
    let items = sqlx::query_as::<_, Order>(
        "SELECT * FROM orders WHERE user_id = $1 ORDER BY created_at DESC LIMIT $2 OFFSET $3",
    )
    .bind(user)
    .bind(per_page)
    .bind((page - 1) * per_page)
    .fetch_all(db)
    .await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

/// Customer cancels an unpaid order and frees the stock.
pub async fn cancel(
    db: &PgPool,
    token: Uuid,
    access: Access,
    actor: Option<Uuid>,
) -> AppResult<OrderView> {
    let mut tx = db.begin().await?;
    let id = find_id(&mut tx, token, &access, true).await?;

    let status: OrderStatus = sqlx::query_scalar("SELECT status FROM orders WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if !status.can_transition_to(OrderStatus::Cancelled) {
        return Err(AppError::Conflict(format!(
            "this order is {status:?} and can no longer be cancelled"
        )));
    }
    let paying: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM payments WHERE order_id = $1 AND status = 'pending')",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if paying {
        return Err(AppError::Conflict(
            "a payment is in progress; wait for it to finish".into(),
        ));
    }

    sqlx::query("UPDATE orders SET status = 'cancelled', updated_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE stock_reservations SET status = 'released' WHERE order_id = $1 AND status = 'active'")
        .bind(id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, 'pending_payment', 'cancelled', $2, 'cancelled by customer')",
    )
    .bind(id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;

    let view = load_view(&mut tx, id).await?;
    tx.commit().await?;
    tracing::info!(order_id = %id, "order cancelled by customer");
    Ok(view)
}

/// Background job: cancel unpaid orders whose holds have all lapsed. Returns how many.
/// SKIP LOCKED means an order that a payment handler is working on right now is left alone.
pub async fn expire_stale(db: &PgPool) -> AppResult<i64> {
    let cancelled: i64 = sqlx::query_scalar(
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
    .fetch_one(db).await?;
    Ok(cancelled)
}
