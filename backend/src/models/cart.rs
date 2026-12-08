
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Cart {
    pub id: Uuid,
    pub token: Uuid,
    pub user_id: Option<Uuid>, 
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct CartItem {
    pub cart_id: Uuid,
    pub variant_id: Uuid,
    pub quantity: i32,
}

#[derive(Deserialize, Debug)]
pub struct AddToCart {
    pub variant_id: Uuid,
    pub quantity: i32, 
}