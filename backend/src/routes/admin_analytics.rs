use crate::{
    auth::extractor::AdminUser, error::AppResult, models::analytics::*, services::analytics,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use chrono::NaiveDate;
use serde::Deserialize;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/analytics/overview", get(overview))
        .route("/analytics/revenue", get(revenue))
        .route("/analytics/top-products", get(top_products))
        .route("/analytics/orders-by-status", get(orders_by_status))
        .route("/analytics/low-stock", get(low_stock))
}

async fn overview(State(s): State<AppState>, _a: AdminUser) -> AppResult<Json<Overview>> {
    Ok(Json(analytics::overview(&s.db).await?))
}

#[derive(Deserialize)]
struct RevenueParams {
    #[serde(default)]
    granularity: Granularity,
    from: Option<NaiveDate>, // YYYY-MM-DD, Nairobi date
    to: Option<NaiveDate>,
}

async fn revenue(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<RevenueParams>,
) -> AppResult<Json<RevenueReport>> {
    Ok(Json(
        analytics::revenue(&s.db, p.granularity, p.from, p.to).await?,
    ))
}

#[derive(Deserialize)]
struct TopParams {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    #[serde(default)]
    by: TopGroup,
    #[serde(default)]
    sort: TopSort,
    limit: Option<i64>,
}

async fn top_products(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<TopParams>,
) -> AppResult<Json<TopProductsReport>> {
    Ok(Json(
        analytics::top_products(&s.db, p.from, p.to, p.by, p.sort, p.limit).await?,
    ))
}

#[derive(Deserialize)]
struct RangeParams {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

async fn orders_by_status(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<RangeParams>,
) -> AppResult<Json<OrdersByStatus>> {
    Ok(Json(
        analytics::orders_by_status(&s.db, p.from, p.to).await?,
    ))
}

#[derive(Deserialize)]
struct LowStockParams {
    threshold: Option<i32>, // optional override of the shop setting
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn low_stock(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(p): Query<LowStockParams>,
) -> AppResult<Json<LowStockReport>> {
    Ok(Json(
        analytics::low_stock(&s.db, p.threshold, p.page, p.per_page).await?,
    ))
}
