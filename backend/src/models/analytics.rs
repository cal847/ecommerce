use crate::{models::order::OrderStatus, pagination::Page};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    #[default]
    Day,
    Week,
    Month,
    Year,
}

impl Granularity {
    /// A Postgres date_trunc unit. It is bound as a parameter, never spliced into SQL.
    pub fn unit(self) -> &'static str {
        match self {
            Granularity::Day => "day",
            Granularity::Week => "week",
            Granularity::Month => "month",
            Granularity::Year => "year",
        }
    }
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TopGroup {
    #[default]
    Product,
    Variant,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TopSort {
    #[default]
    Revenue,
    Units,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct RevenuePoint {
    pub period: NaiveDate, // first day of the day/week/month/year
    pub orders: i64,
    pub revenue_cents: i64,
    pub goods_cents: i64,
    pub delivery_cents: i64,
}

#[derive(Serialize, Debug, Default)]
pub struct RevenueTotals {
    pub orders: i64,
    pub revenue_cents: i64,
    pub goods_cents: i64,
    pub delivery_cents: i64,
    pub average_order_cents: i64,
}

#[derive(Serialize, Debug)]
pub struct RevenueReport {
    pub granularity: Granularity,
    pub from: NaiveDate, // effective range, after rounding and clamping
    pub to: NaiveDate,
    pub timezone: &'static str,
    pub totals: RevenueTotals,
    pub points: Vec<RevenuePoint>,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct TopProduct {
    pub product_id: Option<Uuid>,
    pub product_name: String,
    pub variant_name: Option<String>, // only when grouped by variant
    pub sku: Option<String>,
    pub units: i64,
    pub revenue_cents: i64, // goods only, excludes delivery fees
}

#[derive(Serialize, Debug)]
pub struct TopProductsReport {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub items: Vec<TopProduct>,
}

#[derive(Serialize, Debug)]
pub struct StatusCount {
    pub status: OrderStatus,
    pub count: i64,
}

#[derive(Serialize, Debug)]
pub struct OrdersByStatus {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub total: i64,
    pub statuses: Vec<StatusCount>, // every status, zero-filled
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct LowStockItem {
    pub product_id: Uuid,
    pub variant_id: Uuid,
    pub product_name: String,
    pub variant_name: String,
    pub sku: String,
    pub stock_on_hand: i32,
    pub reserved: i32,
    pub available: i32,
}

#[derive(Serialize, Debug)]
pub struct LowStockReport {
    pub threshold: i32,
    #[serde(flatten)]
    pub page: Page<LowStockItem>,
}

#[derive(Serialize, Debug)]
pub struct PeriodTotals {
    pub orders: i64,
    pub revenue_cents: i64,
}

#[derive(sqlx::FromRow, Serialize, Debug)]
pub struct ReviewSummary {
    pub count: i64,
    pub amount_cents: i64, // the amounts the orders expected, not what was actually received
    pub oldest_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, Debug)]
pub struct Overview {
    pub today: PeriodTotals,
    pub this_month: PeriodTotals,
    pub pending_payment_orders: i64,
    pub low_stock_count: i64,
    pub low_stock_threshold: i32,
    pub payments_needing_review: ReviewSummary,
}
