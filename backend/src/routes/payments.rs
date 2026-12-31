use crate::{
    auth::extractor::{AuthUser, MaybeAuth},
    error::{AppError, AppResult},
    models::payment::PaymentStatusView,
    normalize_phone_no::normalize,
    services::{orders::Access, payments},
    state::AppState,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::post,
};
use serde::Deserialize;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/orders/{token}/pay", post(pay))
        .route("/orders/{token}/payment", post(status))
}

#[derive(Deserialize, Default)]
struct Body {
    /// Guests prove ownership with the order's phone. Logged-in owners can send {}.
    #[serde(default)]
    phone: Option<String>,
    /// Optional: pay from a different M-Pesa number.
    #[serde(default)]
    pay_with: Option<String>,
}

fn access(user: Option<AuthUser>, phone: Option<&str>) -> AppResult<Access> {
    match user {
        Some(u) => Ok(Access::Owner(u.id)),
        None => {
            let phone = phone.ok_or_else(|| AppError::Validation("phone is required".into()))?;
            Ok(Access::Phone(
                normalize(phone).ok_or(AppError::NotFound("order"))?,
            ))
        }
    }
}

async fn pay(
    State(s): State<AppState>,
    MaybeAuth(user): MaybeAuth,
    Path(token): Path<Uuid>,
    Json(body): Json<Body>,
) -> AppResult<Json<PaymentStatusView>> {
    let access = access(user, body.phone.as_deref())?;
    Ok(Json(
        payments::initiate(&s.db, s.mpesa.clone(), token, access, body.pay_with).await?,
    ))
}

/// React polls this after the prompt. POST keeps the phone out of the URL.
async fn status(
    State(s): State<AppState>,
    MaybeAuth(user): MaybeAuth,
    Path(token): Path<Uuid>,
    Json(body): Json<Body>,
) -> AppResult<Json<PaymentStatusView>> {
    let access = access(user, body.phone.as_deref())?;
    Ok(Json(payments::status(&s.db, token, access).await?))
}
