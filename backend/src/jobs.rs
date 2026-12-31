use crate::repositories::auth;
use crate::services::{cart, mpesa_client::MpesaGateway, orders, payments};
use sqlx::PgPool;
use std::sync::Arc;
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

/// Every 30s: ask Daraja about payments whose callback hasn't arrived.
pub fn spawn_payment_reconciliation(db: PgPool, gateway: Arc<dyn MpesaGateway>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            if let Err(e) = payments::reconcile(&db, gateway.as_ref()).await {
                tracing::error!(error = ?e, "payment reconciliation failed");
            }
        }
    });
}

/// Hourly: remove old authentication and one-time-token records.
pub fn spawn_auth_token_cleanup(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            match auth::cleanup_auth_tokens(&db).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(deleted = n, "expired authentication tokens removed"),
                Err(e) => tracing::error!(error = ?e, "authentication token cleanup failed"),
            }
        }
    });
}
