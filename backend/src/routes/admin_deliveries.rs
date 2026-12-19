use axum::{extract::{Path, State}, routing::{get, post}, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;
use crate::{
    audit,
    auth::extractor::AdminUser,
    error::{AppError, AppResult},
    models::{order::OrderStatus, payment::DeliveryStatus},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/riders", get(list_riders))
        .route("/deliveries/{id}/assign", post(assign_rider))
}

#[derive(sqlx::FromRow, Serialize)]
struct RiderSummary {
    id: Uuid,
    full_name: Option<String>,
    phone: Option<String>,
    active_deliveries: i64,
}

async fn list_riders(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<RiderSummary>>> {
    let riders = sqlx::query_as::<_, RiderSummary>(
        "SELECT u.id, u.full_name, u.phone,
                COUNT(d.id) FILTER (WHERE d.status IN ('assigned', 'picked_up')) AS active_deliveries
         FROM users u
         LEFT JOIN deliveries d ON d.rider_id = u.id
         WHERE u.role = 'rider' AND u.is_active
         GROUP BY u.id
         ORDER BY u.full_name",
    )
    .fetch_all(&state.db).await?;
    Ok(Json(riders))
}

#[derive(Deserialize)]
struct AssignRequest {
    rider_id: Uuid,
}

async fn assign_rider(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AssignRequest>,
) -> AppResult<Json<serde_json::Value>> {
    let mut tx = state.db.begin().await?;

    let row: Option<(Uuid, DeliveryStatus, Option<Uuid>)> = sqlx::query_as(
        "SELECT order_id, status, rider_id FROM deliveries WHERE id = $1 FOR UPDATE",
    )
    .bind(id).fetch_optional(&mut *tx).await?;
    let (order_id, current, previous_rider) = row.ok_or(AppError::NotFound("delivery"))?;

    if !current.can_transition_to(DeliveryStatus::Assigned) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {current:?} cannot be assigned"
        )));
    }

    let (order_status,): (OrderStatus,) = sqlx::query_as("SELECT status FROM orders WHERE id = $1")
        .bind(order_id).fetch_one(&mut *tx).await?;
    if !matches!(order_status, OrderStatus::Paid | OrderStatus::Processing) {
        return Err(AppError::Conflict(format!(
            "order is {order_status:?}; only paid or processing orders can be assigned"
        )));
    }

    // The rider must really be an active rider. The schema can't enforce this, so the code does.
    let is_rider: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1 AND role = 'rider' AND is_active)",
    )
    .bind(req.rider_id).fetch_one(&mut *tx).await?;
    if !is_rider {
        return Err(AppError::Validation("that user is not an active rider".into()));
    }

    sqlx::query(
        "UPDATE deliveries SET rider_id = $2, status = 'assigned', assigned_at = now() WHERE id = $1",
    )
    .bind(id).bind(req.rider_id).execute(&mut *tx).await?;

    audit::record(
        &mut *tx, Some(admin.id), "delivery.assigned", Some(("delivery", id.to_string())),
        json!({ "order_id": order_id, "rider_id": req.rider_id, "previous_rider": previous_rider }),
    ).await?;
    tx.commit().await?;

    tracing::info!(actor = %admin.id, delivery_id = %id, rider = %req.rider_id, "rider assigned");
    Ok(Json(json!({ "id": id, "status": "assigned", "rider_id": req.rider_id })))
}