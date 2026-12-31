use crate::{error::AppResult, state::AppState};
use axum::{Json, extract::State};
use serde_json::{Value, json};

pub async fn health(State(state): State<AppState>) -> AppResult<Json<Value>> {
    crate::services::health::check(&state.db).await?;
    Ok(Json(json!({ "status": "ok" })))
}
