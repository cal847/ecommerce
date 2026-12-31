use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::catalogue::{
        AddImage, AdjustStock, Category, CreateCategory, CreateProduct, CreateVariant, Product,
        ProductDetail, ProductImage, ProductSummary, ProductVariant, UpdateCategory, UpdateProduct,
        UpdateVariant,
    },
    pagination::Page,
    services::{
        self,
        catalogue::{ListParams, Scope},
    },
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, patch, post},
};
use serde_json::json;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/products", get(admin_list).post(create_product))
        .route(
            "/products/{id}",
            get(admin_get)
                .patch(update_product)
                .delete(deactivate_product),
        )
        .route("/products/{id}/variants", post(add_variant))
        .route("/products/{id}/images", post(add_image))
        .route("/variants/{id}", patch(update_variant))
        .route("/variants/{id}/stock", post(adjust_stock))
        .route("/images/{id}", delete(delete_image))
        .route("/categories", post(create_category))
        .route("/categories/{id}", patch(update_category))
}

async fn admin_list(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(params): Query<ListParams>,
) -> AppResult<Json<Page<ProductSummary>>> {
    Ok(Json(
        services::catalogue::run_listing(&state, &params, Scope::Admin).await?,
    ))
}

async fn admin_get(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ProductDetail>> {
    Ok(Json(services::catalogue::admin_detail(&state, id).await?))
}

async fn create_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateProduct>,
) -> AppResult<(StatusCode, Json<ProductDetail>)> {
    Ok((
        StatusCode::CREATED,
        Json(services::admin_catalogue::create_product(&state, admin.id, req).await?),
    ))
}

async fn update_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateProduct>,
) -> AppResult<Json<Product>> {
    Ok(Json(
        services::admin_catalogue::update_product(&state, admin.id, id, req).await?,
    ))
}

async fn deactivate_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    services::admin_catalogue::deactivate_product(&state, admin.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_variant(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(product_id): Path<Uuid>,
    Json(req): Json<CreateVariant>,
) -> AppResult<(StatusCode, Json<ProductVariant>)> {
    Ok((
        StatusCode::CREATED,
        Json(services::admin_catalogue::add_variant(&state, admin.id, product_id, req).await?),
    ))
}

async fn update_variant(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateVariant>,
) -> AppResult<Json<ProductVariant>> {
    Ok(Json(
        services::admin_catalogue::update_variant(&state, admin.id, id, req).await?,
    ))
}

async fn adjust_stock(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(variant_id): Path<Uuid>,
    Json(req): Json<AdjustStock>,
) -> AppResult<Json<serde_json::Value>> {
    let stock_on_hand =
        services::admin_catalogue::adjust_stock(&state, admin.id, variant_id, req).await?;
    Ok(Json(
        json!({ "variant_id": variant_id, "stock_on_hand": stock_on_hand }),
    ))
}

async fn add_image(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(product_id): Path<Uuid>,
    Json(req): Json<AddImage>,
) -> AppResult<(StatusCode, Json<ProductImage>)> {
    Ok((
        StatusCode::CREATED,
        Json(services::admin_catalogue::add_image(&state, admin.id, product_id, req).await?),
    ))
}

async fn delete_image(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    services::admin_catalogue::delete_image(&state, admin.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_category(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateCategory>,
) -> AppResult<(StatusCode, Json<Category>)> {
    Ok((
        StatusCode::CREATED,
        Json(services::admin_catalogue::create_category(&state, admin.id, req).await?),
    ))
}

async fn update_category(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateCategory>,
) -> AppResult<Json<Category>> {
    Ok(Json(
        services::admin_catalogue::update_category(&state, admin.id, id, req).await?,
    ))
}
