use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use uuid::Uuid;
use super::cart::CartOwner;
use crate::{
    auth::extractor::{AuthUser, MaybeAuth},
    error::{AppError, AppResult},
    models::order::{CheckoutRequest, Order, OrderView},
    normalize_phone_no::normalize,
    pagination::Page,
    services::{checkout, orders::{self, Access}},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/checkout", post(place_order))
        .route("/orders", get(my_orders))
        .route("/orders/lookup", post(lookup))
        .route("/orders/{token}", get(get_mine))
        .route("/orders/{token}/cancel", post(cancel))
}

async fn place_order(
    State(s): State<AppState>,
    CartOwner(owner): CartOwner,
    headers: HeaderMap,
    Json(req): Json<CheckoutRequest>,
) -> AppResult<(StatusCode, Json<OrderView>)> {
    let key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Validation("the Idempotency-Key header is required".into()))?;
    let placed = checkout::place_order(&s.db, owner, key, req).await?;
    let status = if placed.created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(placed.order)))
}

#[derive(Deserialize)]
struct PageParams {
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn my_orders(
    State(s): State<AppState>,
    auth: AuthUser,
    Query(p): Query<PageParams>,
) -> AppResult<Json<Page<Order>>> {
    Ok(Json(orders::history(&s.db, auth.id, p.page, p.per_page).await?))
}

async fn get_mine(State(s): State<AppState>, auth: AuthUser, Path(token): Path<Uuid>) -> AppResult<Json<OrderView>> {
    Ok(Json(orders::get(&s.db, token, Access::Owner(auth.id)).await?))
}

/// Phone goes in the body, not the URL: URLs end up in proxy and browser logs.
#[derive(Deserialize)]
struct LookupRequest {
    public_token: Uuid,
    phone: String,
}

async fn lookup(State(s): State<AppState>, Json(req): Json<LookupRequest>) -> AppResult<Json<OrderView>> {
    let phone = normalize(&req.phone).ok_or(AppError::NotFound("order"))?;
    Ok(Json(orders::get(&s.db, req.public_token, Access::Phone(phone)).await?))
}

#[derive(Deserialize)]
struct CancelRequest {
    #[serde(default)]
    phone: Option<String>, // guests only; send {} when logged in
}

async fn cancel(
    State(s): State<AppState>,
    MaybeAuth(user): MaybeAuth,
    Path(token): Path<Uuid>,
    Json(req): Json<CancelRequest>,
) -> AppResult<Json<OrderView>> {
    let (access, actor) = match user {
        Some(u) => (Access::Owner(u.id), Some(u.id)),
        None => {
            let phone = req.phone.ok_or_else(|| AppError::Validation("phone is required".into()))?;
            (Access::Phone(normalize(&phone).ok_or(AppError::NotFound("order"))?), None)
        }
    };
    Ok(Json(orders::cancel(&s.db, token, access, actor).await?))
}