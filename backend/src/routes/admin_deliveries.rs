use crate::{
    auth::extractor::AdminUser, error::AppResult, models::delivery::RiderSummary, services,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/riders", get(list_riders))
        .route("/deliveries/{id}/assign", post(assign_rider))
}

async fn list_riders(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<RiderSummary>>> {
    Ok(Json(services::deliveries::list_riders(&state).await?))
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
    services::deliveries::assign(&state, &admin, id, req.rider_id).await?;
    Ok(Json(
        json!({ "id": id, "status": "assigned", "rider_id": req.rider_id }),
    ))
}
