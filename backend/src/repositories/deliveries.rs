use crate::{
    error::AppResult,
    models::{
        delivery::{RiderDelivery, RiderSummary},
        order::OrderStatus,
        payment::DeliveryStatus,
    },
};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

const MINE: &str = "d.rider_id = $1 AND (
    CASE WHEN $2::delivery_status IS NULL
         THEN d.status IN ('assigned', 'picked_up')
         ELSE d.status = $2::delivery_status END)";

pub async fn list_riders(db: &PgPool) -> AppResult<Vec<RiderSummary>> {
    Ok(sqlx::query_as::<_, RiderSummary>(
        "SELECT u.id, u.full_name, u.phone,
                COUNT(d.id) FILTER (WHERE d.status IN ('assigned', 'picked_up')) AS active_deliveries
         FROM users u
         LEFT JOIN deliveries d ON d.rider_id = u.id
         WHERE u.role = 'rider' AND u.is_active
         GROUP BY u.id
         ORDER BY u.full_name",
    )
    .fetch_all(db)
    .await?)
}

pub async fn list_for_rider(
    db: &PgPool,
    rider_id: Uuid,
    status: Option<DeliveryStatus>,
    per_page: i64,
    offset: i64,
) -> AppResult<(i64, Vec<RiderDelivery>)> {
    let (total,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM deliveries d WHERE {MINE}"
    )))
    .bind(rider_id)
    .bind(status)
    .fetch_one(db)
    .await?;

    let items = sqlx::query_as::<_, RiderDelivery>(sqlx::AssertSqlSafe(format!(
        "SELECT d.id, d.order_id, o.order_number, d.status, o.customer_name, o.customer_phone,
                o.delivery_address, o.delivery_notes, d.assigned_at, d.delivered_at
         FROM deliveries d JOIN orders o ON o.id = d.order_id
         WHERE {MINE}
         ORDER BY d.assigned_at DESC NULLS LAST, d.id
         LIMIT $3 OFFSET $4"
    )))
    .bind(rider_id)
    .bind(status)
    .bind(per_page)
    .bind(offset)
    .fetch_all(db)
    .await?;
    Ok((total, items))
}

pub async fn delivery_for_assignment(
    conn: &mut PgConnection,
    id: Uuid,
) -> AppResult<Option<(Uuid, DeliveryStatus, Option<Uuid>)>> {
    Ok(
        sqlx::query_as(
            "SELECT order_id, status, rider_id FROM deliveries WHERE id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?,
    )
}

pub async fn order_status(conn: &mut PgConnection, id: Uuid) -> AppResult<OrderStatus> {
    Ok(
        sqlx::query_scalar("SELECT status FROM orders WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn active_rider_exists(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1 AND role = 'rider' AND is_active)",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn create_unassigned(
    db: impl sqlx::PgExecutor<'_>,
    order_id: uuid::Uuid,
) -> crate::error::AppResult<()> {
    sqlx::query("INSERT INTO deliveries (order_id) VALUES ($1) ON CONFLICT (order_id) DO NOTHING")
        .bind(order_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn assign(conn: &mut PgConnection, delivery_id: Uuid, rider_id: Uuid) -> AppResult<()> {
    sqlx::query(
        "UPDATE deliveries SET rider_id = $2, status = 'assigned', assigned_at = now() WHERE id = $1",
    )
    .bind(delivery_id)
    .bind(rider_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn delivery_for_rider(
    conn: &mut PgConnection,
    id: Uuid,
    rider_id: Uuid,
) -> AppResult<Option<(Uuid, DeliveryStatus)>> {
    Ok(sqlx::query_as(
        "SELECT order_id, status FROM deliveries WHERE id = $1 AND rider_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(rider_id)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn order_status_for_update(
    conn: &mut PgConnection,
    order_id: Uuid,
) -> AppResult<OrderStatus> {
    Ok(
        sqlx::query_scalar("SELECT status FROM orders WHERE id = $1 FOR UPDATE")
            .bind(order_id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn update_delivery_status(
    conn: &mut PgConnection,
    id: Uuid,
    status: DeliveryStatus,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE deliveries
         SET status = $2,
             delivered_at = CASE WHEN $2 = 'delivered' THEN now() ELSE delivered_at END,
             notes = COALESCE($3, notes)
         WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(note)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn update_order_status(
    conn: &mut PgConnection,
    order_id: Uuid,
    status: OrderStatus,
) -> AppResult<()> {
    sqlx::query("UPDATE orders SET status = $2, updated_at = now() WHERE id = $1")
        .bind(order_id)
        .bind(status)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn record_status_history(
    conn: &mut PgConnection,
    order_id: Uuid,
    old: OrderStatus,
    new: OrderStatus,
    rider_id: Uuid,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(order_id)
    .bind(old)
    .bind(new)
    .bind(rider_id)
    .bind(note)
    .execute(&mut *conn)
    .await?;
    Ok(())
}
