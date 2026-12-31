use crate::models::delivery::DeliveryTracking;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "order_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    PendingPayment,
    Paid,
    Processing,
    OutForDelivery,
    Delivered,
    Cancelled,
}

impl OrderStatus {
    // Defines order state transitions
    pub fn can_transition_to(self, next: OrderStatus) -> bool {
        use OrderStatus::*;
        matches!(
            (self, next),
            (PendingPayment, Paid)
                | (PendingPayment, Cancelled)
                | (Paid, Processing)
                | (Processing, OutForDelivery)
                | (OutForDelivery, Delivered)
                | (OutForDelivery, Processing)
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, OrderStatus::Delivered | OrderStatus::Cancelled)
    }
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct Order {
    pub id: Uuid,
    pub order_number: i64,
    pub public_token: Uuid,
    pub user_id: Option<Uuid>,
    pub status: OrderStatus,
    pub customer_name: String,
    pub customer_phone: String,
    pub delivery_address: String,
    pub delivery_notes: Option<String>,
    pub subtotal_cents: i64,
    pub delivery_fee_cents: i64,
    pub total_cents: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct OrderItem {
    pub id: Uuid,
    pub order_id: Uuid,
    pub variant_id: Option<Uuid>,
    pub product_name: String,
    pub variant_name: String,
    pub sku: String,
    pub unit_price_cents: i64,
    pub quantity: i32,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct OrderStatusHistory {
    pub id: Uuid,
    pub order_id: Uuid,
    pub from_status: Option<OrderStatus>,
    pub to_status: OrderStatus,
    pub changed_by: Option<Uuid>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Deserialize, Debug)]
pub struct CheckoutRequest {
    pub customer_name: String,
    pub customer_phone: String,
    pub delivery_address: String,
    pub delivery_notes: Option<String>,
}

/// What customers and admins see: the order, its lines, and when the payment window closes.
#[derive(Serialize, Debug)]
pub struct OrderView {
    #[serde(flatten)]
    pub order: Order,
    pub items: Vec<OrderItem>,
    pub payment_expires_at: Option<DateTime<Utc>>,
    pub delivery: Option<DeliveryTracking>,
}

#[derive(sqlx::FromRow)]
pub struct CheckoutLine {
    pub variant_id: Uuid,
    pub quantity: i32,
    pub price_cents: i64,
    pub sku: String,
    pub variant_name: String,
    pub product_name: String,
    pub sellable: bool,
    pub on_hand: i32,
}

#[cfg(test)]
mod tests {
    use super::OrderStatus::*;

    #[test]
    fn valid_transitions() {
        assert!(PendingPayment.can_transition_to(Paid));
        assert!(Paid.can_transition_to(Processing));
    }

    #[test]
    fn invalid_transitions() {
        assert!(!Delivered.can_transition_to(Processing));
        assert!(!Cancelled.can_transition_to(Paid));
        assert!(!PendingPayment.can_transition_to(Delivered));
    }
}
