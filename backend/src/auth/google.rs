use crate::error::{AppError, AppResult};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

const CERTS_URL: &str = "https://www.googleapis.com/oauth2/v3/certs";

#[derive(Debug, Deserialize)]
pub struct GoogleClaims {
    pub sub: String,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub name: Option<String>,
}

pub struct GoogleKeys {
    http: reqwest::Client,
    cache: RwLock<Option<(Instant, JwkSet)>>,
}

impl Default for GoogleKeys {
    fn default() -> Self {
        Self::new()
    }
}

impl GoogleKeys {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::new(),
            cache: RwLock::new(None),
        }
    }

    async fn key_for(&self, kid: &str) -> AppResult<DecodingKey> {
        // Fast path: fresh cache hit.
        if let Some((fetched_at, set)) = &*self.cache.read().await 
            && fetched_at.elapsed() < Duration::from_secs(3600) 
                && let Some(jwk) = set.find(kid) {
                    return DecodingKey::from_jwk(jwk).map_err(|e| AppError::Internal(e.into()));
                }
            
        
        // Slow path: (re)fetch Google's keys.
        let set: JwkSet = self
            .http
            .get(CERTS_URL)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| AppError::Internal(e.into()))?
            .json()
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
        let key = set.find(kid).ok_or(AppError::Unauthorized)?;
        let decoding = DecodingKey::from_jwk(key).map_err(|e| AppError::Internal(e.into()))?;
        *self.cache.write().await = Some((Instant::now(), set));
        Ok(decoding)
    }

    pub async fn verify(&self, id_token: &str, client_id: &str) -> AppResult<GoogleClaims> {
        let header = decode_header(id_token).map_err(|_| AppError::Unauthorized)?;
        let kid = header.kid.ok_or(AppError::Unauthorized)?;
        let key = self.key_for(&kid).await?;

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[client_id]);
        validation.set_issuer(&["https://accounts.google.com", "accounts.google.com"]);

        decode::<GoogleClaims>(id_token, &key, &validation)
            .map(|d| d.claims)
            .map_err(|_| AppError::Unauthorized)
    }
}
