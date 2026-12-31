use crate::error::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgExecutor;
use uuid::Uuid;

pub async fn latest_expiry(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
) -> AppResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT MAX(expires_at) FROM stock_reservations WHERE order_id = $1 AND status = 'active'",
    )
    .bind(order_id)
    .fetch_one(db)
    .await?)
}

pub async fn has_live(db: impl PgExecutor<'_>, order_id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM stock_reservations WHERE order_id = $1 AND status = 'active' AND expires_at > now())",
    )
    .bind(order_id).fetch_one(db).await?)
}

/// Keeps holds alive for at least `secs` more seconds. Never shortens one.
pub async fn extend(db: impl PgExecutor<'_>, order_id: Uuid, secs: f64) -> AppResult<()> {
    sqlx::query(
        "UPDATE stock_reservations SET expires_at = GREATEST(expires_at, now() + make_interval(secs => $2))
         WHERE order_id = $1 AND status = 'active'",
    )
    .bind(order_id).bind(secs).execute(db).await?;
    Ok(())
}

/// Returns (variant_id, quantity) for every hold that was consumed.
pub async fn consume_for_order(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
) -> AppResult<Vec<(Uuid, i32)>> {
    Ok(sqlx::query_as::<_, (Uuid, i32)>(
        "UPDATE stock_reservations SET status = 'consumed'
         WHERE order_id = $1 AND status = 'active' RETURNING variant_id, quantity",
    )
    .bind(order_id)
    .fetch_all(db)
    .await?)
}
