#![allow(dead_code)]
use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use backend::{
    auth::{google::GoogleKeys, jwt},
    config::Config,
    models::users::UserRole,
    state::AppState,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;
use uuid::Uuid;

pub const SECRET: &str = "test-secret-test-secret-test-secret-123";

pub fn state(pool: PgPool) -> AppState {
    let config = Config {
        database_url: String::new(),
        port: 0,
        jwt_secret: SECRET.into(),
        google_client_id: String::new(),
        access_ttl_secs: 900,
        cors_origins: vec![],
    };
    AppState {
        db: pool,
        config: Arc::new(config),
        google: Arc::new(GoogleKeys::new()),
    }
}

pub fn app(pool: PgPool) -> Router {
    backend::routes::router(state(pool))
}

/// Inserts a user directly (no argon2 cost) and returns a valid access token.
pub async fn user_token(pool: &PgPool, role: UserRole) -> String {
    let id: Uuid =
        sqlx::query_scalar("INSERT INTO users (email, role) VALUES ($1, $2) RETURNING id")
            .bind(format!("{}@test.local", Uuid::new_v4()))
            .bind(role)
            .fetch_one(pool)
            .await
            .unwrap();
    jwt::issue_access(SECRET, id, role, 900).unwrap()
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
