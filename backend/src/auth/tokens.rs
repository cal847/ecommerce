use crate::{auth::jwt, error::AppResult, models::users::User, state::AppState};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Serialize)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
}

pub fn hash_refresh(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

pub async fn issue_pair(state: &AppState, user: &User) -> AppResult<TokenPair> {
    let access = jwt::issue_access(
        &state.config.jwt_secret,
        user.id,
        user.role,
        state.config.access_ttl_secs,
    )?;

    let raw = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, token_hash, expires_at)
         VALUES ($1, $2, now() + interval '30 days')",
    )
    .bind(user.id)
    .bind(hash_refresh(&raw))
    .execute(&state.db)
    .await?;

    Ok(TokenPair {
        access_token: access,
        refresh_token: raw,
        expires_in: state.config.access_ttl_secs,
    })
}
