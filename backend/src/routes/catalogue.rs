use crate::{
    error::AppResult,
    models::catalogue::{Category, ProductSummary},
    pagination::Page,
    services::catalogue::{self, ListParams, PublicProductDetail, Scope},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};

pub async fn list_products(
    State(state): State<AppState>,
    Query(params): Query<ListParams>,
) -> AppResult<Json<Page<ProductSummary>>> {
    Ok(Json(
        catalogue::run_listing(&state, &params, Scope::Public).await?,
    ))
}

pub async fn get_product(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AppResult<Json<PublicProductDetail>> {
    Ok(Json(catalogue::public_detail(&state, &slug).await?))
}

pub async fn list_categories(State(state): State<AppState>) -> AppResult<Json<Vec<Category>>> {
    Ok(Json(catalogue::categories(&state).await?))
}
