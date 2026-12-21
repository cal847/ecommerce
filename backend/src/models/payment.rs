use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use crate::models::{mpesa::MpesaKind, order::OrderStatus};

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "reservation_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ReservationStatus {
    Active,
    Consumed,
    Released,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct StockReservation {
    pub id: Uuid,
    pub order_id: Uuid,
    pub variant_id: Uuid,
    pub quantity: i32,
    pub status: ReservationStatus,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "payment_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum PaymentStatus {
    Pending,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Payment {
    pub id: Uuid,
    pub order_id: Uuid,
    pub status: PaymentStatus,
    pub phone: String,
    pub amount_cents: i64,
    pub merchant_request_id: Option<String>,
    pub checkout_request_id: Option<String>,
    pub mpesa_receipt: Option<String>,
    pub result_code: Option<i32>,
    pub result_desc: Option<String>,

    // internal, don't expose raw Safaricom payloads
    #[serde(skip_serializing)]
    pub raw_callback: Option<serde_json::Value>,

    pub kind: MpesaKind,
    pub shortcode: String,
    pub till_number: Option<String>,
    pub needs_review: bool,
    pub review_reason: Option<String>,

    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Serialize, Debug)]
pub struct PaymentStatusView {
    pub order_status: OrderStatus,
    pub payment_status: Option<PaymentStatus>, // None = no prompt sent yet
    pub amount_cents: i64,
    pub mpesa_receipt: Option<String>,
    pub message: Option<String>,
    pub can_retry: bool,
    pub attempts_left: i64,
    pub payment_expires_at: Option<DateTime<Utc>>, // drive a countdown from this
}

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "delivery_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Unassigned,
    Assigned,
    PickedUp,
    Delivered,
    Failed,
}

impl DeliveryStatus {
    pub fn can_transition_to(self, next: DeliveryStatus) -> bool {
        use DeliveryStatus::*;
        matches!(
            (self, next),
            (Unassigned, Assigned)
                | (Assigned, Assigned)   // reassignment
                | (Assigned, PickedUp)
                | (PickedUp, Delivered)
                | (PickedUp, Failed)
                | (Failed, Assigned) // admin reassigns after a failed attempt
        )
    }
}

#[cfg(test)]
mod tests {
    use super::DeliveryStatus::*;

    #[test]
    fn delivery_transitions() {
        assert!(Assigned.can_transition_to(PickedUp));
        assert!(Failed.can_transition_to(Assigned));
        assert!(!Delivered.can_transition_to(Assigned));
        assert!(!Unassigned.can_transition_to(PickedUp)); // can't pick up an unassigned parcel
    }
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Delivery {
    pub id: Uuid,
    pub order_id: Uuid,
    pub rider_id: Option<Uuid>,
    pub status: DeliveryStatus,
    pub assigned_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
}
