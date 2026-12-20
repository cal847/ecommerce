use crate::{
    auth::extractor::RiderUser,
    error::AppResult,
    models::{delivery::RiderDelivery, payment::DeliveryStatus},
    pagination::Page,
    services,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, patch},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/deliveries", get(list_my_deliveries))
        .route("/deliveries/{id}/status", patch(update_status))
}

#[derive(Deserialize)]
struct ListParams {
    status: Option<DeliveryStatus>,
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list_my_deliveries(
    State(state): State<AppState>,
    RiderUser(rider): RiderUser,
    Query(params): Query<ListParams>,
) -> AppResult<Json<Page<RiderDelivery>>> {
    Ok(Json(
        services::deliveries::list_for_rider(
            &state,
            rider.id,
            params.status,
            params.page,
            params.per_page,
        )
        .await?,
    ))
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
    let order_status =
        services::deliveries::update_for_rider(&state, rider.id, id, req.status, req.note).await?;
    Ok(Json(
        json!({ "id": id, "status": req.status, "order_status": order_status }),
    ))
}
