use crate::{
    error::{AppError, AppResult},
    models::catalogue::{
        Category, Product, ProductDetail, ProductImage, ProductSummary, PublicVariant,
    },
    pagination::Page,
    repositories,
    state::AppState,
};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Newest,
    PriceAsc,
    PriceDesc,
}

impl Sort {
    fn order_by(self) -> &'static str {
        match self {
            Sort::Newest => "p.created_at DESC, p.id",
            Sort::PriceAsc => "MIN(v.price_cents), p.id",
            Sort::PriceDesc => "MIN(v.price_cents) DESC, p.id",
        }
    }
}

#[derive(Deserialize)]
pub struct ListParams {
    pub q: Option<String>,
    pub category: Option<String>,
    pub min_price_cents: Option<i64>,
    pub max_price_cents: Option<i64>,
    pub in_stock: Option<bool>,
    #[serde(default)]
    pub sort: Sort,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Public,
    Admin,
}

pub async fn run_listing(
    state: &AppState,
    params: &ListParams,
    scope: Scope,
) -> AppResult<Page<ProductSummary>> {
    repositories::catalogue::list_products(
        &state.db,
        params.q.as_deref(),
        params.category.as_deref(),
        params.min_price_cents,
        params.max_price_cents,
        params.in_stock,
        params.sort.order_by(),
        params.page,
        params.per_page,
        scope == Scope::Public,
    )
    .await
}

#[derive(Serialize)]
pub struct PublicProductDetail {
    #[serde(flatten)]
    product: Product,
    variants: Vec<PublicVariant>,
    images: Vec<ProductImage>,
}

pub async fn public_detail(state: &AppState, slug: &str) -> AppResult<PublicProductDetail> {
    let product = repositories::catalogue::find_public_product(&state.db, slug)
        .await?
        .ok_or(AppError::NotFound("product"))?;
    let variants = repositories::catalogue::list_public_variants(&state.db, product.id).await?;
    let images = repositories::catalogue::list_product_images(&state.db, product.id).await?;
    Ok(PublicProductDetail {
        product,
        variants,
        images,
    })
}

pub async fn categories(state: &AppState) -> AppResult<Vec<Category>> {
    repositories::catalogue::list_categories(&state.db).await
}

pub async fn admin_detail(state: &AppState, id: uuid::Uuid) -> AppResult<ProductDetail> {
    repositories::catalogue::admin_detail(&state.db, id).await
}
