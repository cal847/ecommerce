use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::order::{Order, OrderStatus, OrderView},
    pagination::Page,
    repositories::orders::Filter,
    services::order_admin,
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
        .route("/orders", get(list))
        .route("/orders/{id}", get(detail))
        .route("/orders/{id}/start-processing", post(start_processing))
}

#[derive(Deserialize)]
struct Params {
    status: Option<OrderStatus>,
    q: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<Params>,
) -> AppResult<Json<Page<Order>>> {
    let q =
        p.q.map(|q| q.trim().chars().take(30).collect::<String>())
            .filter(|q| !q.is_empty());
    Ok(Json(
        order_admin::list(
            &s.db,
            Filter {
                status: p.status,
                q,
            },
            p.page,
            p.per_page,
        )
        .await?,
    ))
}

async fn detail(
    State(s): State<AppState>,
    _a: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OrderView>> {
    Ok(Json(order_admin::get(&s.db, id).await?))
}

async fn start_processing(
    State(s): State<AppState>,
    AdminUser(a): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OrderView>> {
    Ok(Json(order_admin::start_processing(&s.db, a.id, id).await?))
}
