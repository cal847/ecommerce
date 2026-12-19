use axum::{extract::State, routing::get, Json, Router};
use crate::{
    auth::extractor::AdminUser,
    error::AppResult,
    models::settings::{ShopSettings, UpdateSettings},
    services::settings,
    state::AppState,
};

/// Public: React reads this to show the minimum order and disable checkout early.
pub async fn get_public(State(s): State<AppState>) -> AppResult<Json<ShopSettings>> {
    let mut conn = s.db.acquire().await?;
    Ok(Json(settings::get(&mut conn).await?))
}

pub fn admin_router() -> Router<AppState> {
    Router::new().route("/settings", get(get_public_admin).patch(update))
}

async fn get_public_admin(State(s): State<AppState>, _a: AdminUser) -> AppResult<Json<ShopSettings>> {
    get_public(State(s)).await
}

async fn update(
    State(s): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<UpdateSettings>,
) -> AppResult<Json<ShopSettings>> {
    Ok(Json(settings::update(&s.db, admin.id, req).await?))
}