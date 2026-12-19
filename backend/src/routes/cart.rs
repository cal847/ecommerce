use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{HeaderMap, request::Parts},
    routing::{get, patch, post},
};
use uuid::Uuid;

use crate::{
    auth::extractor::{AuthUser, MaybeAuth},
    error::{AppError, AppResult},
    models::cart::{AddToCart, CartView, SetQuantity},
    services::cart::{self, Owner},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(get_cart))
        .route("/items", post(add_item))
        .route(
            "/items/{variant_id}",
            patch(set_quantity).delete(remove_item),
        )
        .route("/merge", post(merge))
}

/// Header parsing is an HTTP concern, so it lives here and not in the service.
fn cart_token(headers: &HeaderMap) -> AppResult<Option<Uuid>> {
    match headers.get("x-cart-token") {
        None => Ok(None),
        Some(v) => v
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .map(Some)
            .ok_or_else(|| AppError::Validation("invalid X-Cart-Token header".into())),
    }
}

/// Extractor: logged in -> the user's cart; otherwise the cart named by X-Cart-Token.
pub struct CartOwner(pub Owner);

impl FromRequestParts<AppState> for CartOwner {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let MaybeAuth(user) = MaybeAuth::from_request_parts(parts, state).await?;
        Ok(CartOwner(match user {
            Some(u) => Owner::User(u.id),
            None => Owner::Guest(cart_token(&parts.headers)?),
        }))
    }
}

async fn get_cart(
    State(s): State<AppState>,
    CartOwner(owner): CartOwner,
) -> AppResult<Json<CartView>> {
    Ok(Json(cart::get(&s.db, owner).await?))
}

async fn add_item(
    State(s): State<AppState>,
    CartOwner(owner): CartOwner,
    Json(req): Json<AddToCart>,
) -> AppResult<Json<CartView>> {
    Ok(Json(cart::add_item(&s.db, owner, req).await?))
}

async fn set_quantity(
    State(s): State<AppState>,
    CartOwner(owner): CartOwner,
    Path(variant_id): Path<Uuid>,
    Json(req): Json<SetQuantity>,
) -> AppResult<Json<CartView>> {
    Ok(Json(
        cart::set_quantity(&s.db, owner, variant_id, req.quantity).await?,
    ))
}

async fn remove_item(
    State(s): State<AppState>,
    CartOwner(owner): CartOwner,
    Path(variant_id): Path<Uuid>,
) -> AppResult<Json<CartView>> {
    Ok(Json(cart::remove_item(&s.db, owner, variant_id).await?))
}

async fn merge(
    State(s): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
) -> AppResult<Json<CartView>> {
    Ok(Json(
        cart::merge(&s.db, auth.id, cart_token(&headers)?).await?,
    ))
}
