use crate::{auth::jwt, error::AppError, models::users::UserRole, repositories, state::AppState};
use axum::{
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts},
};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub session_id: Uuid,
    pub role: UserRole,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(AppError::Unauthorized)?;
        let claims = jwt::decode_access(&state.config.jwt_secret, token)?;
        if !repositories::auth::is_session_active(&state.db, claims.sub, claims.sid).await? {
            return Err(AppError::Unauthorized);
        }
        Ok(AuthUser {
            id: claims.sub,
            session_id: claims.sid,
            role: claims.role,
        })
    }
}

/// For guest checkout: logged in -> Some, no token -> None.
/// A present-but-invalid token is rejected, not silently treated as a guest.
pub struct MaybeAuth(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeAuth {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if parts.headers.get(AUTHORIZATION).is_none() {
            return Ok(MaybeAuth(None));
        }
        Ok(MaybeAuth(Some(
            AuthUser::from_request_parts(parts, state).await?,
        )))
    }
}

async fn require_role(
    parts: &mut Parts,
    state: &AppState,
    wanted: UserRole,
) -> Result<AuthUser, AppError> {
    let user = AuthUser::from_request_parts(parts, state).await?;
    // Don't trust the token for privileged access; the DB is the source of truth.
    let row = repositories::auth::require_role(&state.db, user.id).await?;
    match row {
        Some((role, true)) if role == wanted => Ok(AuthUser { role, ..user }),
        _ => {
            tracing::warn!(user_id = %user.id, wanted = ?wanted, "role check failed");
            Err(AppError::Forbidden)
        }
    }
}

pub struct AdminUser(pub AuthUser);
pub struct RiderUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        require_role(parts, state, UserRole::Admin)
            .await
            .map(AdminUser)
    }
}

impl FromRequestParts<AppState> for RiderUser {
    type Rejection = AppError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        require_role(parts, state, UserRole::Rider)
            .await
            .map(RiderUser)
    }
}
