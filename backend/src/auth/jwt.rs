use crate::{
    error::{AppError, AppResult},
    models::users::UserRole,
};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Serialize, Deserialize, Debug)]
pub struct Claims {
    pub sub: Uuid,
    pub sid: Uuid,
    pub role: UserRole,
    pub iat: i64,
    pub exp: i64,
}

pub fn issue_access(
    secret: &str,
    user_id: Uuid,
    session_id: Uuid,
    role: UserRole,
    ttl_secs: i64,
) -> AppResult<String> {
    let now = chrono::Utc::now().timestamp();
    let claims = Claims {
        sub: user_id,
        sid: session_id,
        role,
        iat: now,
        exp: now + ttl_secs,
    };
    let key =
        EncodingKey::from_secret(secret.as_bytes()).map_err(|e| AppError::Internal(e.into()))?;
    encode(&Header::default(), &claims, &key).map_err(|e| AppError::Internal(e.into()))
}

pub fn decode_access(secret: &str, token: &str) -> AppResult<Claims> {
    let key = DecodingKey::from_secret(secret.as_bytes()).map_err(|_| AppError::Unauthorized)?;
    decode::<Claims>(token, &key, &Validation::default())
        .map(|d| d.claims)
        .map_err(|_| AppError::Unauthorized)
}
