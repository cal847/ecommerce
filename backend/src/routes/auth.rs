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
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/register", post(register))
        .route("/login", post(login))
        .route("/refresh", post(refresh))
        .route("/logout", post(logout))
        .route("/google", post(google_login))
        .route("/me", get(me))
        .route("/email/verify", post(verify_email))
        .route("/email/resend-verification", post(resend_verification))
        .route("/password/forgot", post(forgot_password))
        .route("/password/reset", post(reset_password))
        .route("/password/change", post(change_password))
        .route("/sessions", get(sessions))
        .route("/sessions/{id}", axum::routing::delete(revoke_session))
        .route("/sessions/revoke-others", post(revoke_other_sessions))
}

#[derive(Serialize)]
struct AuthResponse {
    user: User,
    #[serde(flatten)]
    tokens: TokenPair,
}

async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<Json<AuthResponse>> {
    let agent = user_agent(&headers);
    let (user, tokens) = services::auth::register(&state, req, agent.as_deref()).await?;
    Ok(Json(AuthResponse { user, tokens }))
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let agent = user_agent(&headers);
    let (user, tokens) = services::auth::login(&state, req, agent.as_deref()).await?;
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
    headers: HeaderMap,
    Json(req): Json<GoogleLoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let agent = user_agent(&headers);
    let (user, tokens) =
        services::auth::google_login(&state, &req.id_token, agent.as_deref()).await?;
    Ok(Json(AuthResponse { user, tokens }))
}

#[derive(Deserialize)]
struct EmailRequest {
    email: String,
}

async fn resend_verification(
    State(state): State<AppState>,
    Json(req): Json<EmailRequest>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::request_email_verification(&state, &req.email).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct TokenRequest {
    token: String,
}

async fn verify_email(
    State(state): State<AppState>,
    Json(req): Json<TokenRequest>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::verify_email(&state, &req.token).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn forgot_password(
    State(state): State<AppState>,
    Json(req): Json<EmailRequest>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::request_password_reset(&state, &req.email).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ResetPasswordRequest {
    token: String,
    new_password: String,
}

async fn reset_password(
    State(state): State<AppState>,
    Json(req): Json<ResetPasswordRequest>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::reset_password(&state, &req.token, req.new_password).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    Json(req): Json<ChangePasswordRequest>,
) -> AppResult<Json<TokenPair>> {
    let agent = user_agent(&headers);
    Ok(Json(
        services::auth::change_password(
            &state,
            auth.id,
            req.current_password,
            req.new_password,
            agent.as_deref(),
        )
        .await?,
    ))
}

#[derive(Serialize)]
struct SessionView {
    id: Uuid,
    user_agent: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    last_used_at: chrono::DateTime<chrono::Utc>,
    current: bool,
}

async fn sessions(
    State(state): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<SessionView>>> {
    let sessions = services::auth::sessions(&state, auth.id).await?;
    Ok(Json(
        sessions
            .into_iter()
            .map(|session| SessionView {
                current: session.id == auth.session_id,
                id: session.id,
                user_agent: session.user_agent,
                created_at: session.created_at,
                last_used_at: session.last_used_at,
            })
            .collect(),
    ))
}

async fn revoke_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::revoke_session(&state, auth.id, id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn revoke_other_sessions(
    State(state): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    services::auth::revoke_other_sessions(&state, auth.id, auth.session_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.chars().take(512).collect())
        .filter(|value: &String| !value.is_empty())
}
