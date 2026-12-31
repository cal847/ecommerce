use crate::{
    auth::{
        email, password,
        tokens::{self, TokenPair},
    },
    error::{AppError, AppResult},
    models::users::{CreateUserRequest, LoginRequest, User},
    normalize_phone_no, repositories,
    repositories::auth::{Rotation, SessionInfo},
    state::AppState,
};
use uuid::Uuid;

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_unique_violation())
}

fn validate_password(password: &str) -> AppResult<()> {
    if password.len() < 8 {
        return Err(AppError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    Ok(())
}

fn token_hash(raw: &str) -> String {
    tokens::hash_refresh(raw)
}

pub async fn register(
    state: &AppState,
    req: CreateUserRequest,
    user_agent: Option<&str>,
) -> AppResult<(User, TokenPair)> {
    let phone = normalize_phone_no::normalize(&req.phone)
        .ok_or_else(|| AppError::Validation("invalid phone number".into()))?;
    let email_address = req
        .email
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty());
    if let Some(e) = &email_address
        && !e.contains('@')
    {
        return Err(AppError::Validation("invalid email".into()));
    }
    validate_password(&req.password)?;
    let full_name = req.full_name.trim().to_string();
    if full_name.is_empty() {
        return Err(AppError::Validation("full_name is required".into()));
    }

    let hash = password::hash(req.password).await?;
    let user =
        repositories::auth::register_user(&state.db, &phone, &email_address, &hash, &full_name)
            .await
            .map_err(|e| {
                if is_unique_violation(&e) {
                    AppError::Conflict("an account with that phone or email already exists".into())
                } else {
                    e.into()
                }
            })?;

    if let Some(address) = user.email.as_deref() {
        let raw = tokens::new_secret();
        repositories::auth::create_email_verification_token(&state.db, user.id, &token_hash(&raw))
            .await?;
        if let Err(error) = email::send_link(
            &state.config.email,
            address,
            "Verify your email",
            "Use this link to verify your email address.",
            &format!(
                "{}/verify-email?token={raw}",
                state.config.email.app_base_url
            ),
        )
        .await
        {
            tracing::error!(error = ?error, "email verification delivery failed");
        }
    }

    let pair = tokens::issue_pair(state, &user, user_agent).await?;
    Ok((user, pair))
}

pub async fn login(
    state: &AppState,
    req: LoginRequest,
    user_agent: Option<&str>,
) -> AppResult<(User, TokenPair)> {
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
    let pair = tokens::issue_pair(state, &user, user_agent).await?;
    Ok((user, pair))
}

pub async fn refresh(state: &AppState, raw_token: &str) -> AppResult<TokenPair> {
    let new_refresh = tokens::new_secret();
    let rotation = repositories::auth::rotate_refresh_token(
        &state.db,
        &token_hash(raw_token),
        &token_hash(&new_refresh),
    )
    .await?;
    let (user_id, session_id, role) = match rotation {
        Rotation::Rotated {
            user_id,
            session_id,
            role,
        } => (user_id, session_id, role),
        Rotation::Reused => {
            tracing::warn!("refresh token reuse detected; session family revoked");
            return Err(AppError::Unauthorized);
        }
        Rotation::Invalid => return Err(AppError::Unauthorized),
    };
    let access = crate::auth::jwt::issue_access(
        &state.config.jwt_secret,
        user_id,
        session_id,
        role,
        state.config.access_ttl_secs,
    )?;
    Ok(TokenPair {
        access_token: access,
        refresh_token: new_refresh,
        expires_in: state.config.access_ttl_secs,
    })
}

pub async fn logout(state: &AppState, raw_token: &str) -> AppResult<()> {
    repositories::auth::revoke_refresh_token(&state.db, &token_hash(raw_token)).await
}

pub async fn me(state: &AppState, user_id: Uuid) -> AppResult<User> {
    repositories::auth::find_user(&state.db, user_id)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found"))
}

pub async fn google_login(
    state: &AppState,
    id_token: &str,
    user_agent: Option<&str>,
) -> AppResult<(User, TokenPair)> {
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
            let address = claims
                .email
                .as_ref()
                .map(|email| email.trim().to_lowercase())
                .ok_or_else(|| AppError::Validation("Google account has no email".into()))?;
            let mut tx = state.db.begin().await?;
            let user =
                repositories::auth::link_google_user(&mut tx, &address, &claims.name, &claims.sub)
                    .await?;
            tx.commit().await?;
            user
        }
    };
    if !user.is_active {
        return Err(AppError::Unauthorized);
    }
    let pair = tokens::issue_pair(state, &user, user_agent).await?;
    Ok((user, pair))
}

pub async fn request_email_verification(state: &AppState, email_address: &str) -> AppResult<()> {
    let address = email_address.trim().to_lowercase();
    if let Some(user) = repositories::auth::find_by_email(&state.db, &address).await?
        && user.is_active
        && user.email_verified_at.is_none()
    {
        let raw = tokens::new_secret();
        repositories::auth::create_email_verification_token(&state.db, user.id, &token_hash(&raw))
            .await?;
        if let Err(error) = email::send_link(
            &state.config.email,
            &address,
            "Verify your email",
            "Use this link to verify your email address.",
            &format!(
                "{}/verify-email?token={raw}",
                state.config.email.app_base_url
            ),
        )
        .await
        {
            tracing::error!(error = ?error, "email verification delivery failed");
        }
    }
    Ok(())
}

pub async fn verify_email(state: &AppState, raw_token: &str) -> AppResult<()> {
    if repositories::auth::verify_email(&state.db, &token_hash(raw_token)).await? {
        Ok(())
    } else {
        Err(AppError::Unauthorized)
    }
}

pub async fn request_password_reset(state: &AppState, email_address: &str) -> AppResult<()> {
    let address = email_address.trim().to_lowercase();
    if let Some(user) = repositories::auth::find_by_email(&state.db, &address).await?
        && user.email_verified_at.is_some()
        && user.is_active
    {
        let raw = tokens::new_secret();
        repositories::auth::create_password_reset_token(&state.db, user.id, &token_hash(&raw))
            .await?;
        if let Err(error) = email::send_link(
            &state.config.email,
            &address,
            "Reset your password",
            "Use this link to reset your password.",
            &format!(
                "{}/reset-password?token={raw}",
                state.config.email.app_base_url
            ),
        )
        .await
        {
            tracing::error!(error = ?error, "password reset email delivery failed");
        }
    }
    Ok(())
}

pub async fn reset_password(
    state: &AppState,
    raw_token: &str,
    new_password: String,
) -> AppResult<()> {
    validate_password(&new_password)?;
    let hash = password::hash(new_password).await?;
    if repositories::auth::reset_password(&state.db, &token_hash(raw_token), &hash).await? {
        Ok(())
    } else {
        Err(AppError::Unauthorized)
    }
}

pub async fn change_password(
    state: &AppState,
    user_id: Uuid,
    current_password: String,
    new_password: String,
    user_agent: Option<&str>,
) -> AppResult<TokenPair> {
    validate_password(&new_password)?;
    let user = repositories::auth::find_active_user(&state.db, user_id)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let current_hash = user.password_hash.clone().ok_or(AppError::Unauthorized)?;
    if !password::verify(current_password, current_hash.clone()).await? {
        return Err(AppError::Unauthorized);
    }
    let new_hash = password::hash(new_password).await?;
    let mut tx = state.db.begin().await?;
    let updated = sqlx::query(
        "UPDATE users SET password_hash = $2, updated_at = now()
         WHERE id = $1 AND password_hash = $3 AND is_active",
    )
    .bind(user_id)
    .bind(new_hash)
    .bind(current_hash)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::Unauthorized);
    }
    repositories::auth::revoke_all_sessions(&mut tx, user_id).await?;
    tx.commit().await?;
    let updated = repositories::auth::find_active_user(&state.db, user_id)
        .await?
        .ok_or(AppError::Unauthorized)?;
    tokens::issue_pair(state, &updated, user_agent).await
}

pub async fn sessions(state: &AppState, user_id: Uuid) -> AppResult<Vec<SessionInfo>> {
    repositories::auth::list_sessions(&state.db, user_id).await
}

pub async fn revoke_session(state: &AppState, user_id: Uuid, session_id: Uuid) -> AppResult<()> {
    if repositories::auth::revoke_session(&state.db, user_id, session_id).await? {
        Ok(())
    } else {
        Err(AppError::NotFound("Session"))
    }
}

pub async fn revoke_other_sessions(
    state: &AppState,
    user_id: Uuid,
    current_session_id: Uuid,
) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "UPDATE auth_sessions SET revoked_at = now()
         WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .bind(current_session_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE user_id = $1 AND session_id <> $2 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .bind(current_session_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
