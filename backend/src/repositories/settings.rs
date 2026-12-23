use crate::{error::AppResult, models::settings::ShopSettings};
use sqlx::PgConnection;

const COLS: &str = "shop_name, reservation_ttl_minutes, min_order_cents, delivery_fee_cents, free_delivery_threshold_cents, low_stock_threshold";

pub async fn get(conn: &mut PgConnection) -> AppResult<ShopSettings> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM shop_settings"
    )))
    .fetch_one(conn)
    .await?)
}

pub async fn update(
    conn: &mut PgConnection,
    name: &Option<String>,
    reservation_ttl_minutes: Option<i32>,
    min_order_cents: Option<i64>,
    delivery_fee_cents: Option<i64>,
    low_stock_threshold: Option<i32>,
    free_delivery_threshold_cents: Option<i64>,
) -> AppResult<ShopSettings> {
    if let Some(t) = req.low_stock_threshold {
        if !(0..=100_000).contains(&t) {
            return Err(AppError::Validation("low_stock_threshold must be between 0 and 100,000".into()));
        }
    }
    
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE shop_settings SET
            shop_name = COALESCE($1, shop_name),
            reservation_ttl_minutes = COALESCE($2, reservation_ttl_minutes),
            min_order_cents = COALESCE($3, min_order_cents),
            delivery_fee_cents = COALESCE($4, delivery_fee_cents),
            low_stock_threshold = COALESCE($6, low_stock_threshold),
            free_delivery_threshold_cents = CASE
                WHEN $5::bigint IS NULL THEN free_delivery_threshold_cents
                WHEN $5 = 0 THEN NULL
                ELSE $5 END
         RETURNING {COLS}"
    )))
    .bind(name)
    .bind(reservation_ttl_minutes)
    .bind(min_order_cents)
    .bind(delivery_fee_cents)
    .bind(low_stock_threshold)
    .bind(free_delivery_threshold_cents)
    .fetch_one(&mut *conn)
    .await?)
}
