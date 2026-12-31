use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::{
        delivery::{AdminDelivery, AssignRequest, RiderSummary},
        payment::{Delivery, DeliveryStatus},
    },
    pagination::Page,
    repositories::deliveries::AdminFilter,
    services::deliveries,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/riders", get(list_riders))
        .route("/deliveries", get(queue))
        .route("/deliveries/{id}/assign", post(assign))
}

async fn list_riders(
    State(s): State<AppState>,
    _a: AdminUser,
) -> AppResult<Json<Vec<RiderSummary>>> {
    Ok(Json(deliveries::list_riders(&s.db).await?))
}

#[derive(Deserialize)]
struct Params {
    status: Option<DeliveryStatus>,
    rider_id: Option<Uuid>,
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn queue(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<Params>,
) -> AppResult<Json<Page<AdminDelivery>>> {
    let filter = AdminFilter {
        status: p.status,
        rider_id: p.rider_id,
    };
    Ok(Json(
        deliveries::admin_queue(&s.db, filter, p.page, p.per_page).await?,
    ))
}

async fn assign(
    State(s): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<AssignRequest>,
) -> AppResult<Json<Delivery>> {
    Ok(Json(
        deliveries::assign(&s.db, a.id, id, req.rider_id).await?,
    ))
}
