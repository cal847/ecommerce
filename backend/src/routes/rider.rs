use crate::{
    auth::extractor::RiderUser,
    error::{AppError, AppResult},
    models::{order::OrderStatus, payment::DeliveryStatus},
    pagination::{Page, clamp},
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, patch},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/deliveries", get(list_my_deliveries))
        .route("/deliveries/{id}/status", patch(update_status))
}

/// What a rider may see: enough to deliver, nothing about payments.
#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct RiderDelivery {
    pub id: Uuid,
    pub order_id: Uuid,
    pub order_number: i64,
    pub status: DeliveryStatus,
    pub customer_name: String,
    pub customer_phone: String,
    pub delivery_address: String,
    pub delivery_notes: Option<String>,
    pub assigned_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct ListParams {
    status: Option<DeliveryStatus>, // default: only active work
    page: Option<i64>,
    per_page: Option<i64>,
}

// Constant SQL; user input only ever arrives through binds.
const MINE: &str = "d.rider_id = $1 AND (
    CASE WHEN $2::delivery_status IS NULL
         THEN d.status IN ('assigned', 'picked_up')
         ELSE d.status = $2::delivery_status END)";

async fn list_my_deliveries(
    State(state): State<AppState>,
    RiderUser(rider): RiderUser,
    Query(p): Query<ListParams>,
) -> AppResult<Json<Page<RiderDelivery>>> {
    let (page, per_page) = clamp(p.page, p.per_page);

    let (total,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM deliveries d WHERE {MINE}"
    )))
    .bind(rider.id)
    .bind(p.status)
    .fetch_one(&state.db)
    .await?;

    let items = sqlx::query_as::<_, RiderDelivery>(sqlx::AssertSqlSafe(format!(
        "SELECT d.id, d.order_id, o.order_number, d.status, o.customer_name, o.customer_phone,
                o.delivery_address, o.delivery_notes, d.assigned_at, d.delivered_at
         FROM deliveries d JOIN orders o ON o.id = d.order_id
         WHERE {MINE}
         ORDER BY d.assigned_at DESC NULLS LAST, d.id
         LIMIT $3 OFFSET $4"
    )))
    .bind(rider.id)
    .bind(p.status)
    .bind(per_page)
    .bind((page - 1) * per_page)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(Page {
        items,
        page,
        per_page,
        total,
    }))
}

#[derive(Deserialize)]
struct UpdateStatus {
    status: DeliveryStatus,
    note: Option<String>,
}

async fn update_status(
    State(state): State<AppState>,
    RiderUser(rider): RiderUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateStatus>,
) -> AppResult<Json<serde_json::Value>> {
    // Riders may only report these three outcomes. Assigning is an admin job.
    let new_order_status = match req.status {
        DeliveryStatus::PickedUp => OrderStatus::OutForDelivery,
        DeliveryStatus::Delivered => OrderStatus::Delivered,
        DeliveryStatus::Failed => OrderStatus::Processing, // back to the shop
        DeliveryStatus::Unassigned | DeliveryStatus::Assigned => {
            return Err(AppError::Validation(
                "riders can only set picked_up, delivered or failed".into(),
            ));
        }
    };
    let note = req.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.len() > 500) {
        return Err(AppError::Validation(
            "note must be under 500 characters".into(),
        ));
    }
    if req.status == DeliveryStatus::Failed && note.is_none() {
        return Err(AppError::Validation(
            "a note explaining the failed delivery is required".into(),
        ));
    }

    let mut tx = state.db.begin().await?;

    // Ownership is part of the WHERE clause: someone else's delivery is simply "not found".
    let row: Option<(Uuid, DeliveryStatus)> = sqlx::query_as(
        "SELECT order_id, status FROM deliveries WHERE id = $1 AND rider_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(rider.id)
    .fetch_optional(&mut *tx)
    .await?;
    let (order_id, current) = row.ok_or(AppError::NotFound("delivery"))?;

    if !current.can_transition_to(req.status) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {current:?} cannot be marked {:?}",
            req.status
        )));
    }

    let (order_status,): (OrderStatus,) =
        sqlx::query_as("SELECT status FROM orders WHERE id = $1 FOR UPDATE")
            .bind(order_id)
            .fetch_one(&mut *tx)
            .await?;
    if !order_status.can_transition_to(new_order_status) {
        return Err(AppError::Conflict(format!(
            "order is {order_status:?}; it cannot move to {new_order_status:?} yet"
        )));
    }

    sqlx::query(
        "UPDATE deliveries
         SET status = $2,
             delivered_at = CASE WHEN $2 = 'delivered' THEN now() ELSE delivered_at END,
             notes = COALESCE($3, notes)
         WHERE id = $1",
    )
    .bind(id)
    .bind(req.status)
    .bind(note)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE orders SET status = $2, updated_at = now() WHERE id = $1")
        .bind(order_id)
        .bind(new_order_status)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(order_id)
    .bind(order_status)
    .bind(new_order_status)
    .bind(rider.id)
    .bind(note)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    match req.status {
        DeliveryStatus::Failed => tracing::warn!(
            rider = %rider.id, delivery_id = %id, order_id = %order_id, "delivery failed"),
        _ => tracing::info!(
            rider = %rider.id, delivery_id = %id, order_id = %order_id,
            status = ?req.status, "delivery status updated"),
    }
    Ok(Json(
        json!({ "id": id, "status": req.status, "order_status": new_order_status }),
    ))
}
