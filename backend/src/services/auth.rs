use crate::{
    auth::{
        password,
        tokens::{self, TokenPair},
    },
    error::{AppError, AppResult},
    models::users::{CreateUserRequest, LoginRequest, User},
    normalize_phone_no, repositories,
    state::AppState,
};

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_unique_violation())
}

pub async fn register(state: &AppState, req: CreateUserRequest) -> AppResult<(User, TokenPair)> {
    let phone = normalize_phone_no::normalize(&req.phone)
        .ok_or_else(|| AppError::Validation("invalid phone number".into()))?;
    let email = req
        .email
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty());
    if let Some(e) = &email
        && !e.contains('@')
    {
        return Err(AppError::Validation("invalid email".into()));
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
    let user = repositories::auth::register_user(&state.db, &phone, &email, &hash, &full_name)
        .await
        .map_err(|e| {
            if is_unique_violation(&e) {
                AppError::Conflict("an account with that phone or email already exists".into())
            } else {
                e.into()
            }
        })?;
    let tokens = tokens::issue_pair(state, &user).await?;
    Ok((user, tokens))
}

pub async fn login(state: &AppState, req: LoginRequest) -> AppResult<(User, TokenPair)> {
    let id = req.phone_or_email.trim();
    let user = if id.contains('@') {
        repositories::auth::find_by_email(&state.db, &id.to_lowercase()).await?
    } else {
        let phone = normalize_phone_no::normalize(id).ok_or(AppError::Unauthorized)?;
        repositories::auth::find_by_phone(&state.db, &phone).await?
    }
    .ok_or(AppError::Unauthorized)?;

    let hash = user.password_hash.clone().ok_or(AppError::Unauthorized)?;
    if !user.is_active || !password::verify(req.password, hash).await? {
        return Err(AppError::Unauthorized);
    }
    let tokens = tokens::issue_pair(state, &user).await?;
    Ok((user, tokens))
}

pub async fn refresh(state: &AppState, raw_token: &str) -> AppResult<TokenPair> {
    let user_id =
        repositories::auth::rotate_refresh_token(&state.db, &tokens::hash_refresh(raw_token))
            .await?
            .ok_or(AppError::Unauthorized)?;
    let user = repositories::auth::find_active_user(&state.db, user_id)
        .await?
        .ok_or(AppError::Unauthorized)?;
    tokens::issue_pair(state, &user).await
}

pub async fn logout(state: &AppState, raw_token: &str) -> AppResult<()> {
    repositories::auth::revoke_refresh_token(&state.db, &tokens::hash_refresh(raw_token)).await
}

pub async fn me(state: &AppState, user_id: uuid::Uuid) -> AppResult<User> {
    repositories::auth::find_user(&state.db, user_id)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found"))
}

pub async fn google_login(state: &AppState, id_token: &str) -> AppResult<(User, TokenPair)> {
    let claims = state
        .google
        .verify(id_token, &state.config.google_client_id)
        .await?;
    let user = match repositories::auth::find_google_user(&state.db, &claims.sub).await? {
        Some(user) => user,
        None => {
            if claims.email_verified != Some(true) {
                return Err(AppError::Validation("Google email is not verified".into()));
            }
            let email = claims
                .email
                .as_ref()
                .map(|email| email.to_lowercase())
                .ok_or_else(|| AppError::Validation("Google account has no email".into()))?;
            let mut tx = state.db.begin().await?;
            let user =
                repositories::auth::link_google_user(&mut tx, &email, &claims.name, &claims.sub)
                    .await?;
            tx.commit().await?;
            user
        }
    };
    if !user.is_active {
        return Err(AppError::Unauthorized);
    }
    let tokens = tokens::issue_pair(state, &user).await?;
    Ok((user, tokens))
}
