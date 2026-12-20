use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use super::payment::DeliveryStatus;

#[derive(sqlx::FromRow, Serialize)]
pub struct RiderSummary {
    pub id: Uuid,
    pub full_name: Option<String>,
    pub phone: Option<String>,
    pub active_deliveries: i64,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct RiderDelivery {
    pub id: Uuid,
    pub order_id: Uuid,
    pub order_number: i64,
    pub status: DeliveryStatus,
    pub customer_name: String,
    pub customer_phone: String,
    pub delivery_address: String,
    pub delivery_notes: Option<String>,
    pub assigned_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
}
