use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Category {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub slug: String,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Product {
    pub id: Uuid,
    pub category_id: Option<Uuid>,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct ProductVariant {
    pub id: Uuid,
    pub product_id: Uuid,
    pub sku: String,
    pub name: String,
    pub price_cents: i64,
    pub stock_on_hand: i32,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct ProductImage {
    pub id: Uuid,
    pub product_id: Uuid,
    pub url: String,
    pub position: i32,
}

// Admin View, single product
#[derive(Serialize, Debug)]
pub struct ProductDetail {
    #[serde(flatten)]
    pub product: Product,
    pub variants: Vec<ProductVariant>,
    pub images: Vec<ProductImage>,
}

// Listing card (public and admin).
#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct ProductSummary {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub category_id: Option<Uuid>,
    pub is_active: bool,
    pub min_price_cents: i64,
    pub max_price_cents: i64,
    pub available: i64,
    pub image_url: Option<String>,
}

//Public view
#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct PublicVariant {
    pub id: Uuid,
    pub sku: String,
    pub name: String,
    pub price_cents: i64,
    pub available: i32,
}

// ---- Request bodies (what the client may send) ----

#[derive(Deserialize, Debug)]
pub struct CreateVariant {
    pub sku: String,
    pub name: String,
    pub price_cents: i64,
    pub stock_on_hand: i32,
}

#[derive(Deserialize, Debug)]
pub struct CreateProduct {
    pub category_id: Option<Uuid>,
    pub name: String,
    pub description: Option<String>,
    pub variants: Vec<CreateVariant>,
    #[serde(default)]
    pub image_urls: Vec<String>,
}

#[derive(Deserialize, Debug)]
pub struct UpdateProduct {
    pub category_id: Option<Uuid>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub is_active: Option<bool>,
}

#[derive(Deserialize)]
pub struct UpdateVariant {
    pub name: Option<String>,
    pub price_cents: Option<i64>,
    pub is_active: Option<bool>,
}

#[derive(Deserialize)]
pub struct AddImage {
    pub url: String,
}

#[derive(Deserialize)]
pub struct CreateCategory {
    pub name: String,
    pub parent_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct UpdateCategory {
    pub name: Option<String>,
    pub parent_id: Option<Uuid>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StockReason {
    Restock,
    Adjustment,
    Damage,
    Return,
}

#[derive(Deserialize)]
pub struct AdjustStock {
    pub delta: i32,
    pub reason: StockReason,
    pub note: Option<String>,
}
