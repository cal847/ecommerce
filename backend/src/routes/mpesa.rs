use crate::{
    error::{AppError, AppResult},
    services::payments,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::post,
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

pub fn router() -> Router<AppState> {
    Router::new().route("/payments/callback/{secret}", post(callback))
}

async fn callback(
    State(s): State<AppState>,
    Path(secret): Path<String>,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    let expected = s.config.mpesa.callback_secret.as_bytes();
    if !bool::from(secret.as_bytes().ct_eq(expected)) {
        tracing::warn!("M-Pesa callback rejected: wrong secret");
        return Err(AppError::NotFound("route"));
    }
    // Always acknowledge. If processing fails, the reconciliation job resolves it via STK query.
    if let Err(e) = payments::handle_callback(&s.db, body).await {
        tracing::error!(error = ?e, "M-Pesa callback processing failed; reconciliation will retry");
    }
    Ok(Json(json!({ "ResultCode": 0, "ResultDesc": "Accepted" })))
}
