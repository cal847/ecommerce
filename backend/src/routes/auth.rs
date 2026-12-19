use crate::{
    auth::{
        extractor::AuthUser,
        password,
        tokens::{self, TokenPair},
    },
    error::{AppError, AppResult},
    models::users::{CreateUserRequest, LoginRequest, User},
    normalize_phone_no,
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

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_unique_violation())
}

async fn register(
    State(state): State<AppState>,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<Json<AuthResponse>> {
    let phone = normalize_phone_no::normalize(&req.phone)
        .ok_or_else(|| AppError::Validation("invalid phone number".into()))?;
    let email = req
        .email
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty());
    if let Some(e) = &email {
        if !e.contains('@') {
            return Err(AppError::Validation("invalid email".into()));
        }
    }
    if req.password.len() < 8 {
        return Err(AppError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    let full_name = req.full_name.trim().to_string();
    if full_name.is_empty() {
        return Err(AppError::Validation("full_name is required".into()));
    }

    let hash = password::hash(req.password).await?;

    let user = sqlx::query_as::<_, User>(
        "INSERT INTO users (phone, email, password_hash, full_name)
         VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(&phone)
    .bind(&email)
    .bind(&hash)
    .bind(&full_name)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            AppError::Conflict("an account with that phone or email already exists".into())
        } else {
            e.into()
        }
    })?;

    let tokens = tokens::issue_pair(&state, &user).await?;
    Ok(Json(AuthResponse { user, tokens }))
}

async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let id = req.phone_or_email.trim();
    let user = if id.contains('@') {
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
            .bind(id.to_lowercase())
            .fetch_optional(&state.db)
            .await?
    } else {
        let phone = normalize_phone_no::normalize(id).ok_or(AppError::Unauthorized)?;
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE phone = $1")
            .bind(phone)
            .fetch_optional(&state.db)
            .await?
    };

    // Same error for "no such user", "OAuth-only account" and "wrong password".
    let user = user.ok_or(AppError::Unauthorized)?;
    let hash = user.password_hash.clone().ok_or(AppError::Unauthorized)?;
    if !user.is_active || !password::verify(req.password, hash).await? {
        return Err(AppError::Unauthorized);
    }

    let tokens = tokens::issue_pair(&state, &user).await?;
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
    // Atomic: only one concurrent request can revoke a given token.
    let user_id: Option<(uuid::Uuid,)> = sqlx::query_as(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(tokens::hash_refresh(&req.refresh_token))
    .fetch_optional(&state.db)
    .await?;
    let (user_id,) = user_id.ok_or(AppError::Unauthorized)?;

    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1 AND is_active")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;

    Ok(Json(tokens::issue_pair(&state, &user).await?))
}

async fn logout(
    State(state): State<AppState>,
    Json(req): Json<RefreshRequest>,
) -> AppResult<Json<serde_json::Value>> {
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(tokens::hash_refresh(&req.refresh_token))
    .execute(&state.db)
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn me(State(state): State<AppState>, auth: AuthUser) -> AppResult<Json<User>> {
    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(auth.id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found".into()))?;
    Ok(Json(user))
}

#[derive(Deserialize)]
struct GoogleLoginRequest {
    id_token: String,
}

async fn google_login(
    State(state): State<AppState>,
    Json(req): Json<GoogleLoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let claims = state
        .google
        .verify(&req.id_token, &state.config.google_client_id)
        .await?;

    // 1. Already linked?
    let linked = sqlx::query_as::<_, User>(
        "SELECT u.* FROM users u
         JOIN oauth_identities o ON o.user_id = u.id
         WHERE o.provider = 'google' AND o.provider_user_id = $1",
    )
    .bind(&claims.sub)
    .fetch_optional(&state.db)
    .await?;

    let user = match linked {
        Some(u) => u,
        None => {
            // 2. First Google login: only trust a *verified* email.
            if claims.email_verified != Some(true) {
                return Err(AppError::Validation("Google email is not verified".into()));
            }
            let email = claims
                .email
                .as_ref()
                .map(|e| e.to_lowercase())
                .ok_or_else(|| AppError::Validation("Google account has no email".into()))?;

            let mut tx = state.db.begin().await?;
            let existing = sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
                .bind(&email)
                .fetch_optional(&mut *tx)
                .await?;
            let user = match existing {
                Some(u) => u, // link to the existing account
                None => {
                    sqlx::query_as::<_, User>(
                        "INSERT INTO users (email, full_name) VALUES ($1, $2) RETURNING *",
                    )
                    .bind(&email)
                    .bind(&claims.name)
                    .fetch_one(&mut *tx)
                    .await?
                }
            };
            sqlx::query(
                "INSERT INTO oauth_identities (user_id, provider, provider_user_id, email)
                 VALUES ($1, 'google', $2, $3)",
            )
            .bind(user.id)
            .bind(&claims.sub)
            .bind(&email)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            user
        }
    };

    if !user.is_active {
        return Err(AppError::Unauthorized);
    }
    let tokens = tokens::issue_pair(&state, &user).await?;
    Ok(Json(AuthResponse { user, tokens }))
}
