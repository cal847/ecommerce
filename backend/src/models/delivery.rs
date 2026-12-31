use crate::models::{order::OrderStatus, payment::DeliveryStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// What a rider may see: enough to deliver, nothing about payments.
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

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct AdminDelivery {
    pub id: Uuid,
    pub order_id: Uuid,
    pub order_number: i64,
    pub status: DeliveryStatus,
    pub customer_name: String,
    pub delivery_address: String,
    pub total_cents: i64,
    pub rider_id: Option<Uuid>,
    pub rider_name: Option<String>,
    pub assigned_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct RiderSummary {
    pub id: Uuid,
    pub full_name: Option<String>,
    pub phone: Option<String>,
    pub active_deliveries: i64,
}

/// Raw join row. The privacy rules are applied in the service, not in SQL.
#[derive(sqlx::FromRow, Debug)]
pub struct TrackingRow {
    pub status: DeliveryStatus,
    pub rider_name: Option<String>,
    pub rider_phone: Option<String>,
    pub assigned_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
}

/// What customers see on their order.
#[derive(Serialize, Debug)]
pub struct DeliveryTracking {
    pub status: DeliveryStatus,
    pub rider_first_name: Option<String>,
    pub rider_phone: Option<String>, // only while the parcel is with the rider
    pub assigned_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
pub struct AssignRequest {
    pub rider_id: Uuid,
}

#[derive(Deserialize)]
pub struct RiderStatusUpdate {
    pub status: DeliveryStatus,
    pub note: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct RiderUpdateResult {
    pub id: Uuid,
    pub status: DeliveryStatus,
    pub order_status: OrderStatus,
}
