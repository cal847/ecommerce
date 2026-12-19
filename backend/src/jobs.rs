use crate::services::{cart, orders};
use sqlx::PgPool;
use std::time::Duration;

/// Deletes guest carts untouched for 30 days. User carts are kept.
pub fn spawn_cart_cleanup(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match cart::delete_stale_guest_carts(&db).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(deleted = n, "expired guest carts removed"),
                Err(e) => tracing::error!(error = ?e, "guest cart cleanup failed"),
            }
        }
    });
}

/// Every 15s, cancels unpaid orders and releases their stock.
pub fn spawn_order_expiry(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            match orders::expire_stale(&db).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(expired = n, "unpaid orders expired and stock released"),
                Err(e) => tracing::error!(error = ?e, "order expiry job failed"),
            }
        }
    });
}
