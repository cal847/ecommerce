use crate::{
    auth::extractor::RiderUser,
    error::AppResult,
    models::{
        delivery::{RiderDelivery, RiderStatusUpdate, RiderUpdateResult},
        payment::DeliveryStatus,
    },
    pagination::Page,
    services::deliveries,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, patch},
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/deliveries", get(list))
        .route("/deliveries/{id}/status", patch(update_status))
}

#[derive(Deserialize)]
struct Params {
    status: Option<DeliveryStatus>, // default: only active work
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    RiderUser(r): RiderUser,
    Query(p): Query<Params>,
) -> AppResult<Json<Page<RiderDelivery>>> {
    Ok(Json(
        deliveries::list_for_rider(&s.db, r.id, p.status, p.page, p.per_page).await?,
    ))
}

async fn update_status(
    State(s): State<AppState>,
    RiderUser(r): RiderUser,
    Path(id): Path<Uuid>,
    Json(req): Json<RiderStatusUpdate>,
) -> AppResult<Json<RiderUpdateResult>> {
    Ok(Json(
        deliveries::update_for_rider(&s.db, r.id, id, req).await?,
    ))
}
