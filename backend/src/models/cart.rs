use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Cart {
    pub id: Uuid,
    pub token: Uuid,
    pub user_id: Option<Uuid>, // None = guest cart
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct CartItem {
    pub cart_id: Uuid,
    pub variant_id: Uuid,
    pub quantity: i32,
}

#[derive(Deserialize)]
pub struct AddToCart {
    pub variant_id: Uuid,
    pub quantity: i32,
}

#[derive(Deserialize)]
pub struct SetQuantity {
    pub quantity: i32,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct CartLine {
    pub variant_id: Uuid,
    pub product_id: Uuid,
    pub product_name: String,
    pub product_slug: String,
    pub variant_name: String,
    pub sku: String,
    pub unit_price_cents: i64,
    pub quantity: i32,
    pub line_total_cents: i64,
    pub available: i32,
    pub purchasable: bool, // false if the variant or product was deactivated
    pub image_url: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct CartView {
    pub cart_token: Option<Uuid>, // guests only
    pub items: Vec<CartLine>,
    pub item_count: i32,
    pub subtotal_cents: i64, // purchasable lines only
    pub has_issues: bool,    // something is unavailable or exceeds stock
}

impl CartView {
    pub fn empty() -> Self {
        Self {
            cart_token: None,
            items: vec![],
            item_count: 0,
            subtotal_cents: 0,
            has_issues: false,
        }
    }
}
