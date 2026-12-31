mod common;
use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use sqlx::PgPool;
use std::net::SocketAddr;
use tower::ServiceExt;

#[sqlx::test]
async fn auth_is_rate_limited_per_ip(pool: PgPool) {
    let app = backend::routes::app(common::state(pool));
    let addr: SocketAddr = "203.0.113.7:4000".parse().unwrap();

    let mut statuses = vec![];
    for _ in 0..7 {
        let mut req = Request::post("/auth/login")
            .header("content-type", "application/json")
            // "abc" is not a valid phone or email, so login fails fast with 401 (no argon2 work).
            .body(Body::from(
                r#"{"identifier":"nobody@example.com","password":"whatever12"}"#,
            ))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        statuses.push(app.clone().oneshot(req).await.unwrap().status());
    }

    assert!(
        statuses[..5]
            .iter()
            .all(|s| *s == StatusCode::UNPROCESSABLE_ENTITY),
        "{statuses:?}"
    );
    assert_eq!(statuses[5], StatusCode::TOO_MANY_REQUESTS, "{statuses:?}");

    // A different IP has its own bucket.
    let mut req = Request::post("/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"identifier":"abc","password":"whatever12"}"#,
        ))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "203.0.113.8:4000".parse::<SocketAddr>().unwrap(),
    ));
    assert_eq!(
        app.oneshot(req).await.unwrap().status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}
