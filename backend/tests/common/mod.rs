#![allow(dead_code)]
use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use backend::{
    auth::{google::GoogleKeys, jwt},
    config::{Config, EmailConfig, MpesaConfig, MpesaEnv},
    models::users::UserRole,
    services::mpesa_client::{
        GatewayError, MpesaGateway, QueryResult, StkPushAccepted, StkPushRequest, StkQueryRequest,
    },
    state::AppState,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;
use uuid::Uuid;

pub const SECRET: &str = "test-secret-test-secret-test-secret-123";
pub const CALLBACK_SECRET: &str = "test-callback-secret-test-callback-1234";

pub async fn user_with_token(pool: &PgPool, role: UserRole) -> (Uuid, String) {
    let id: Uuid =
        sqlx::query_scalar("INSERT INTO users (email, role) VALUES ($1, $2) RETURNING id")
            .bind(format!("{}@test.local", Uuid::new_v4()))
            .bind(role)
            .fetch_one(pool)
            .await
            .unwrap();
    let session_id = Uuid::new_v4();
    sqlx::query("INSERT INTO auth_sessions (id, user_id) VALUES ($1, $2)")
        .bind(session_id)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    (
        id,
        jwt::issue_access(SECRET, id, session_id, role, 900).unwrap(),
    )
}

pub async fn user_token(pool: &PgPool, role: UserRole) -> String {
    user_with_token(pool, role).await.1
}

pub fn mpesa_cfg() -> MpesaConfig {
    MpesaConfig {
        env: MpesaEnv::Sandbox,
        consumer_key: "k".into(),
        consumer_secret: "s".into(),
        passkey: "p".into(),
        callback_base_url: "https://example.test".into(),
        callback_secret: CALLBACK_SECRET.into(),
    }
}

/// Stands in for Safaricom. Records pushes, can simulate an outage, and scripts STK query answers.
#[derive(Default)]
pub struct FakeMpesa {
    pub pushes: Mutex<Vec<StkPushRequest>>,
    pub fail_next_push: AtomicBool,
    pub query_result: Mutex<Option<QueryResult>>, // None = still processing
    counter: AtomicU32,
}

#[async_trait]
impl MpesaGateway for FakeMpesa {
    async fn stk_push(&self, req: StkPushRequest) -> Result<StkPushAccepted, GatewayError> {
        if self.fail_next_push.swap(false, Ordering::SeqCst) {
            return Err(GatewayError::Unavailable("simulated outage".into()));
        }
        self.pushes.lock().unwrap().push(req);
        let n = self.counter.fetch_add(1, Ordering::SeqCst);
        Ok(StkPushAccepted {
            merchant_request_id: format!("m-{n}"),
            checkout_request_id: format!("ws_CO_{n}"),
        })
    }
    async fn stk_query(&self, _req: StkQueryRequest) -> Result<QueryResult, GatewayError> {
        Ok(self
            .query_result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(QueryResult::Processing))
    }
}

pub fn state_with(pool: PgPool, gateway: Arc<dyn MpesaGateway>) -> AppState {
    let config = Config {
        database_url: String::new(),
        port: 0,
        jwt_secret: SECRET.into(),
        google_client_id: String::new(),
        access_ttl_secs: 900,
        cors_origins: vec![],
        mpesa: mpesa_cfg(),
        email: EmailConfig {
            api_key: "test".into(),
            api_url: "http://127.0.0.1:1".into(),
            sender_email: "test@example.test".into(),
            sender_name: "Test".into(),
            app_base_url: "http://localhost:5173".into(),
        },
    };
    AppState {
        db: pool,
        config: Arc::new(config),
        google: Arc::new(GoogleKeys::new()),
        mpesa: gateway,
    }
}

pub fn state(pool: PgPool) -> AppState {
    state_with(pool, Arc::new(FakeMpesa::default()))
}

pub fn app(pool: PgPool) -> Router {
    backend::routes::router(state(pool))
}

pub fn app_with(pool: PgPool, gateway: Arc<dyn MpesaGateway>) -> Router {
    backend::routes::router(state_with(pool, gateway))
}

pub async fn send_full(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    extra: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    for (k, v) in extra {
        req = req.header(*k, *v);
    }
    let body = match body {
        Some(b) => {
            req = req.header("content-type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };

    let mut request = req.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 3000))));
    let res = app.clone().oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        eprintln!("non-JSON body: {}", String::from_utf8_lossy(&bytes));
        Value::Null
    });
    (status, parsed)
}

pub async fn send_with(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    cart_token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let extra: Vec<(&str, &str)> = cart_token
        .map(|c| ("x-cart-token", c))
        .into_iter()
        .collect();
    send_full(app, method, uri, token, &extra, body).await
}

pub async fn make_product(
    app: &Router,
    token: &str,
    name: &str,
    price_cents: i64,
    stock: i32,
    sku: &str,
) -> Value {
    let (s, body) = send(app, "POST", "/admin/products", Some(token), Some(json!({
        "name": name,
        "variants": [{ "sku": sku, "name": "default", "price_cents": price_cents, "stock_on_hand": stock }],
    }))).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    body
}

pub fn uuid_at(v: &Value) -> Uuid {
    v.as_str().unwrap().parse().unwrap()
}

pub async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send_with(app, method, uri, token, None, body).await
}
