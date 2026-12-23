//! The only file that talks to Safaricom. Hidden behind a trait so tests use a fake.
use crate::{
    config::{MpesaConfig, MpesaEnv},
    models::mpesa::{MpesaKind, as_code},
};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chrono::{FixedOffset, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

#[derive(Debug, Clone)]
pub struct StkPushRequest {
    pub kind: MpesaKind,
    pub shortcode: String,
    pub till_number: Option<String>,
    pub amount_shillings: i64,
    pub payer_phone: String,
    pub account_ref: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct StkPushAccepted {
    pub merchant_request_id: String,
    pub checkout_request_id: String,
}

#[derive(Debug, Clone)]
pub struct StkQueryRequest {
    pub shortcode: String,
    pub checkout_request_id: String,
}

#[derive(Debug, Clone)]
pub enum QueryResult {
    Processing,
    Finished { code: i32, desc: String },
}

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    /// Safaricom refused the request (bad number, bad payload).
    #[error("M-Pesa rejected the request: {0}")]
    Rejected(String),
    /// Network, timeout, 5xx, or bad credentials: we don't know the outcome.
    #[error("M-Pesa unavailable: {0}")]
    Unavailable(String),
}

#[async_trait]
pub trait MpesaGateway: Send + Sync {
    async fn stk_push(&self, req: StkPushRequest) -> Result<StkPushAccepted, GatewayError>;
    async fn stk_query(&self, req: StkQueryRequest) -> Result<QueryResult, GatewayError>;
}

// ---------- pure helpers (unit-tested) ----------

fn timestamp() -> String {
    let eat = FixedOffset::east_opt(3 * 3600).expect("valid offset");
    Utc::now()
        .with_timezone(&eat)
        .format("%Y%m%d%H%M%S")
        .to_string()
}

fn password(shortcode: &str, passkey: &str, ts: &str) -> String {
    B64.encode(format!("{shortcode}{passkey}{ts}"))
}

pub fn build_push_body(
    passkey: &str,
    callback_url: &str,
    ts: &str,
    r: &StkPushRequest,
) -> Result<Value, GatewayError> {
    let bad = |what: &str| GatewayError::Rejected(format!("invalid {what}"));
    let shortcode: u64 = r.shortcode.parse().map_err(|_| bad("shortcode"))?;
    let phone: u64 = r.payer_phone.parse().map_err(|_| bad("phone"))?;
    let (tx_type, party_b) = match r.kind {
        MpesaKind::Paybill => ("CustomerPayBillOnline", shortcode),
        MpesaKind::Till => {
            let till = r.till_number.as_deref().ok_or_else(|| bad("till number"))?;
            (
                "CustomerBuyGoodsOnline",
                till.parse().map_err(|_| bad("till number"))?,
            )
        }
    };
    Ok(json!({
        "BusinessShortCode": shortcode,
        "Password": password(&r.shortcode, passkey, ts),
        "Timestamp": ts,
        "TransactionType": tx_type,
        "Amount": r.amount_shillings,
        "PartyA": phone,
        "PartyB": party_b,
        "PhoneNumber": phone,
        "CallBackURL": callback_url,
        "AccountReference": r.account_ref,
        "TransactionDesc": r.description,
    }))
}

pub fn parse_push_response(status: u16, text: &str) -> Result<StkPushAccepted, GatewayError> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| GatewayError::Unavailable(format!("unreadable response (HTTP {status})")))?;
    if (200..300).contains(&status) && v["ResponseCode"].as_str() == Some("0") {
        return match (
            v["MerchantRequestID"].as_str(),
            v["CheckoutRequestID"].as_str(),
        ) {
            (Some(m), Some(c)) => Ok(StkPushAccepted {
                merchant_request_id: m.into(),
                checkout_request_id: c.into(),
            }),
            _ => Err(GatewayError::Unavailable(
                "accepted but no request ids returned".into(),
            )),
        };
    }
    let msg = v["errorMessage"]
        .as_str()
        .or(v["ResponseDescription"].as_str())
        .unwrap_or("request refused")
        .to_string();
    if status >= 500 {
        Err(GatewayError::Unavailable(msg))
    } else {
        Err(GatewayError::Rejected(msg))
    }
}

pub fn parse_query_response(status: u16, text: &str) -> Result<QueryResult, GatewayError> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| GatewayError::Unavailable(format!("unreadable response (HTTP {status})")))?;
    if (200..300).contains(&status)
        && let Some(code) = v.get("ResultCode").and_then(as_code)
    {
        let desc = v["ResultDesc"].as_str().unwrap_or("").to_string();
        return Ok(QueryResult::Finished { code, desc });
    }

    // Daraja answers "still being processed" with an error body, not a result.
    let msg = v["errorMessage"]
        .as_str()
        .unwrap_or("no result")
        .to_string();
    if msg.to_lowercase().contains("being processed") {
        Ok(QueryResult::Processing)
    } else {
        Err(GatewayError::Unavailable(msg))
    }
}

// ---------- the real client ----------

pub struct DarajaClient {
    http: reqwest::Client,
    cfg: MpesaConfig,
    token: RwLock<Option<(String, Instant)>>,
}

fn unavailable(e: reqwest::Error) -> GatewayError {
    GatewayError::Unavailable(e.without_url().to_string())
}

impl DarajaClient {
    pub fn new(cfg: MpesaConfig) -> Self {
        // Total timeout stays below the 15s request timeout in the middleware stack.
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .expect("valid reqwest client");
        Self {
            http,
            cfg,
            token: RwLock::new(None),
        }
    }

    fn base(&self) -> &'static str {
        match self.cfg.env {
            MpesaEnv::Sandbox => "https://sandbox.safaricom.co.ke",
            MpesaEnv::Production => "https://api.safaricom.co.ke",
        }
    }

    /// Contains the secret. Never log this.
    fn callback_url(&self) -> String {
        format!(
            "{}/payments/callback/{}",
            self.cfg.callback_base_url.trim_end_matches('/'),
            self.cfg.callback_secret
        )
    }

    async fn access_token(&self) -> Result<String, GatewayError> {
        if let Some((tok, expires)) = &*self.token.read().await
            && Instant::now() < *expires
        {
            return Ok(tok.clone());
        }

        #[derive(Deserialize)]
        struct Token {
            access_token: String,
            expires_in: String,
        }

        let res = self
            .http
            .get(format!(
                "{}/oauth/v1/generate?grant_type=client_credentials",
                self.base()
            ))
            .basic_auth(&self.cfg.consumer_key, Some(&self.cfg.consumer_secret))
            .send()
            .await
            .map_err(unavailable)?;
        if !res.status().is_success() {
            return Err(GatewayError::Unavailable(format!(
                "token request returned HTTP {}",
                res.status().as_u16()
            )));
        }
        let t: Token = res.json().await.map_err(unavailable)?;
        let ttl = t
            .expires_in
            .parse::<u64>()
            .unwrap_or(3000)
            .saturating_sub(60)
            .max(30);
        *self.token.write().await = Some((
            t.access_token.clone(),
            Instant::now() + Duration::from_secs(ttl),
        ));
        Ok(t.access_token)
    }

    async fn post(&self, path: &str, body: &Value) -> Result<(u16, String), GatewayError> {
        for attempt in 0..2 {
            let token = self.access_token().await?;
            let res = self
                .http
                .post(format!("{}{}", self.base(), path))
                .bearer_auth(token)
                .json(body)
                .send()
                .await
                .map_err(unavailable)?;
            let status = res.status().as_u16();
            if status == 401 && attempt == 0 {
                *self.token.write().await = None; // token went stale early: fetch a new one and retry once
                continue;
            }
            return Ok((status, res.text().await.map_err(unavailable)?));
        }
        Err(GatewayError::Unavailable("authentication failed".into()))
    }
}

#[async_trait]
impl MpesaGateway for DarajaClient {
    async fn stk_push(&self, req: StkPushRequest) -> Result<StkPushAccepted, GatewayError> {
        let body = build_push_body(&self.cfg.passkey, &self.callback_url(), &timestamp(), &req)?;
        let (status, text) = self.post("/mpesa/stkpush/v1/processrequest", &body).await?;
        parse_push_response(status, &text)
    }

    async fn stk_query(&self, req: StkQueryRequest) -> Result<QueryResult, GatewayError> {
        let ts = timestamp();
        let body = json!({
            "BusinessShortCode": req.shortcode.parse::<u64>().map_err(|_| GatewayError::Rejected("invalid shortcode".into()))?,
            "Password": password(&req.shortcode, &self.cfg.passkey, &ts),
            "Timestamp": ts,
            "CheckoutRequestID": req.checkout_request_id,
        });
        let (status, text) = self.post("/mpesa/stkpushquery/v1/query", &body).await?;
        parse_query_response(status, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(kind: MpesaKind, till: Option<&str>) -> StkPushRequest {
        StkPushRequest {
            kind,
            shortcode: "174379".into(),
            till_number: till.map(Into::into),
            amount_shillings: 120,
            payer_phone: "254712345678".into(),
            account_ref: "ORD1001".into(),
            description: "Order payment".into(),
        }
    }

    #[test]
    fn paybill_body() {
        let b = build_push_body(
            "pk",
            "https://x/cb",
            "20261221101500",
            &req(MpesaKind::Paybill, None),
        )
        .unwrap();
        assert_eq!(b["TransactionType"], "CustomerPayBillOnline");
        assert_eq!(
            (b["BusinessShortCode"].as_u64(), b["PartyB"].as_u64()),
            (Some(174379), Some(174379))
        );
        assert_eq!(b["Password"], B64.encode("174379pk20261221101500"));
        assert_eq!(
            (b["Amount"].as_i64(), b["PartyA"].as_u64()),
            (Some(120), Some(254712345678))
        );
    }

    #[test]
    fn till_body_pays_the_till_not_the_store_number() {
        let b = build_push_body(
            "pk",
            "https://x/cb",
            "20261221101500",
            &req(MpesaKind::Till, Some("5551234")),
        )
        .unwrap();
        assert_eq!(b["TransactionType"], "CustomerBuyGoodsOnline");
        assert_eq!(
            (b["BusinessShortCode"].as_u64(), b["PartyB"].as_u64()),
            (Some(174379), Some(5551234))
        );
        assert!(build_push_body("pk", "u", "t", &req(MpesaKind::Till, None)).is_err());
    }

    #[test]
    fn push_responses() {
        let ok = r#"{"MerchantRequestID":"m1","CheckoutRequestID":"ws_CO_1","ResponseCode":"0","ResponseDescription":"Success"}"#;
        assert_eq!(
            parse_push_response(200, ok).unwrap().checkout_request_id,
            "ws_CO_1"
        );
        let refused = r#"{"requestId":"r","errorCode":"400.002.02","errorMessage":"Bad Request - Invalid PhoneNumber"}"#;
        assert!(matches!(
            parse_push_response(400, refused),
            Err(GatewayError::Rejected(_))
        ));
        assert!(matches!(
            parse_push_response(500, refused),
            Err(GatewayError::Unavailable(_))
        ));
        assert!(matches!(
            parse_push_response(200, "<html>"),
            Err(GatewayError::Unavailable(_))
        ));
    }

    #[test]
    fn query_responses() {
        let done =
            r#"{"ResponseCode":"0","ResultCode":"1032","ResultDesc":"Request cancelled by user"}"#;
        assert!(matches!(
            parse_query_response(200, done),
            Ok(QueryResult::Finished { code: 1032, .. })
        ));
        let busy =
            r#"{"errorCode":"500.001.1001","errorMessage":"The transaction is being processed"}"#;
        assert!(matches!(
            parse_query_response(500, busy),
            Ok(QueryResult::Processing)
        ));
        let other = r#"{"errorCode":"404.001.03","errorMessage":"Invalid Access Token"}"#;
        assert!(matches!(
            parse_query_response(404, other),
            Err(GatewayError::Unavailable(_))
        ));
    }
}
