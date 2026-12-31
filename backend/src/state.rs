use crate::{auth::google::GoogleKeys, config::Config};
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    pub google: Arc<GoogleKeys>,
    pub mpesa: Arc<dyn crate::services::mpesa_client::MpesaGateway>,
}
