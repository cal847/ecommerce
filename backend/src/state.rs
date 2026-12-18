use std::sync::Arc;
use sqlx::PgPool;
use crate::{auth::google::GoogleKeys, config::Config};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    pub google: Arc<GoogleKeys>,
}