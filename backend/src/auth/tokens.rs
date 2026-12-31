use crate::{auth::jwt, error::AppResult, models::users::User, repositories, state::AppState};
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

pub fn new_secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub async fn issue_pair(
    state: &AppState,
    user: &User,
    user_agent: Option<&str>,
) -> AppResult<TokenPair> {
    let session_id = Uuid::new_v4();
    let access = jwt::issue_access(
        &state.config.jwt_secret,
        user.id,
        session_id,
        user.role,
        state.config.access_ttl_secs,
    )?;

    let raw = new_secret();

    repositories::auth::create_session(
        &state.db,
        user.id,
        session_id,
        user_agent,
        &hash_refresh(&raw),
    )
    .await?;

    Ok(TokenPair {
        access_token: access,
        refresh_token: raw,
        expires_in: state.config.access_ttl_secs,
    })
}
