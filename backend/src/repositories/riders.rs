use crate::{error::AppResult, models::delivery::RiderSummary};
use sqlx::PgExecutor;
use uuid::Uuid;

pub async fn list_active_with_workload(db: impl PgExecutor<'_>) -> AppResult<Vec<RiderSummary>> {
    Ok(sqlx::query_as(
        "SELECT u.id, u.full_name, u.phone,
                COUNT(d.id) FILTER (WHERE d.status IN ('assigned', 'picked_up')) AS active_deliveries
         FROM users u LEFT JOIN deliveries d ON d.rider_id = u.id
         WHERE u.role = 'rider' AND u.is_active
         GROUP BY u.id ORDER BY u.full_name",
    )
    .fetch_all(db).await?)
}

pub async fn is_active_rider(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1 AND role = 'rider' AND is_active)",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}
