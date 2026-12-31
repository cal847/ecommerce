use serde::{Deserialize, Serialize};

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct PublicShopSettings {
    pub shop_name: String,
    pub reservation_ttl_minutes: i32,
    pub min_order_cents: i64,
    pub delivery_fee_cents: i64,
    pub free_delivery_threshold_cents: Option<i64>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct ShopSettings {
    pub shop_name: String,
    pub reservation_ttl_minutes: i32,
    pub min_order_cents: i64,
    pub delivery_fee_cents: i64,
    pub free_delivery_threshold_cents: Option<i64>,
    pub low_stock_threshold: i32,
}

#[derive(Deserialize)]
pub struct UpdateSettings {
    pub shop_name: Option<String>,
    pub reservation_ttl_minutes: Option<i32>,
    pub min_order_cents: Option<i64>,
    pub delivery_fee_cents: Option<i64>,
    pub free_delivery_threshold_cents: Option<i64>,
    pub low_stock_threshold: Option<i32>,
}

impl From<ShopSettings> for PublicShopSettings {
    fn from(s: ShopSettings) -> Self {
        Self {
            shop_name: s.shop_name,
            reservation_ttl_minutes: s.reservation_ttl_minutes,
            min_order_cents: s.min_order_cents,
            delivery_fee_cents: s.delivery_fee_cents,
            free_delivery_threshold_cents: s.free_delivery_threshold_cents,
        }
    }
}
