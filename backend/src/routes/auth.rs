use crate::{
    auth::extractor::AuthUser,
    auth::tokens::TokenPair,
    error::AppResult,
    models::users::{CreateUserRequest, LoginRequest, User},
    services,
    state::AppState,
};
use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/register", post(register))
        .route("/login", post(login))
        .route("/refresh", post(refresh))
        .route("/logout", post(logout))
        .route("/google", post(google_login))
        .route("/me", get(me))
}

#[derive(Serialize)]
struct AuthResponse {
    user: User,
    #[serde(flatten)]
    tokens: TokenPair,
}

async fn register(
    State(state): State<AppState>,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<Json<AuthResponse>> {
    let (user, tokens) = services::auth::register(&state, req).await?;
    Ok(Json(AuthResponse { user, tokens }))
}

async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let (user, tokens) = services::auth::login(&state, req).await?;
    Ok(Json(AuthResponse { user, tokens }))
}

#[derive(Deserialize)]
struct RefreshRequest {
    refresh_token: String,
}

async fn refresh(
    State(state): State<AppState>,
    Json(req): Json<RefreshRequest>,
) -> AppResult<Json<TokenPair>> {
    Ok(Json(
        services::auth::refresh(&state, &req.refresh_token).await?,
    ))
}

async fn logout(
    State(state): State<AppState>,
    Json(req): Json<RefreshRequest>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::logout(&state, &req.refresh_token).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn me(State(state): State<AppState>, auth: AuthUser) -> AppResult<Json<User>> {
    Ok(Json(services::auth::me(&state, auth.id).await?))
}

#[derive(Deserialize)]
struct GoogleLoginRequest {
    id_token: String,
}

async fn google_login(
    State(state): State<AppState>,
    Json(req): Json<GoogleLoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let (user, tokens) = services::auth::google_login(&state, &req.id_token).await?;
    Ok(Json(AuthResponse { user, tokens }))
}
