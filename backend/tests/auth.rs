mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use backend::{
    auth::{jwt, password, tokens},
    config::Config,
    repositories::auth,
    state::AppState,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
};
use tower::ServiceExt;
use uuid::Uuid;

async fn user_session(pool: &PgPool) -> (Uuid, Uuid, String, String) {
    let email = format!("{}@test.local", Uuid::new_v4());
    let password_hash = password::hash("old-password-123".into()).await.unwrap();
    let user_id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, email_verified_at, password_hash, full_name)
         VALUES ($1, now(), $2, 'Auth test') RETURNING id",
    )
    .bind(email)
    .bind(password_hash)
    .fetch_one(pool)
    .await
    .unwrap();

    let session_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO auth_sessions (id, user_id, user_agent) VALUES ($1, $2, 'test-agent')",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
    let refresh_token = tokens::new_secret();
    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, session_id, token_hash, expires_at)
         VALUES ($1, $2, $3, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(session_id)
    .bind(tokens::hash_refresh(&refresh_token))
    .execute(pool)
    .await
    .unwrap();

    let access = jwt::issue_access(
        common::SECRET,
        user_id,
        session_id,
        backend::models::users::UserRole::Customer,
        900,
    )
    .unwrap();
    (user_id, session_id, access, refresh_token)
}

fn with_mailer(state: AppState, api_url: String) -> AppState {
    let mut config: Config = (*state.config).clone();
    config.email.api_url = api_url;
    AppState {
        config: Arc::new(config),
        ..state
    }
}

async fn mock_brevo() -> (String, oneshot::Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, receiver) = oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0; 2048];
        let (header_end, content_length) = loop {
            let count = stream.read(&mut chunk).await.unwrap();
            assert_ne!(count, 0, "client closed before sending the email request");
            request.extend_from_slice(&chunk[..count]);
            if let Some(position) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..position]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if request.len() >= position + 4 + length {
                    break (position, length);
                }
            }
        };
        let body = &request[header_end + 4..header_end + 4 + content_length];
        sender.send(serde_json::from_slice(body).unwrap()).unwrap();
        stream
            .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .await
            .unwrap();
    });
    (format!("http://{address}/v3/smtp/email"), receiver)
}

#[sqlx::test]
async fn password_reset_is_single_use_and_revokes_existing_sessions(pool: PgPool) {
    let (user_id, _, access, refresh) = user_session(&pool).await;
    let (api_url, email_rx) = mock_brevo().await;
    let app = backend::routes::router(with_mailer(common::state(pool.clone()), api_url));
    let email_address: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/password/forgot",
        None,
        Some(json!({ "email": email_address.clone() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");

    let email = email_rx.await.unwrap();
    assert_eq!(email["subject"], "Reset your password");
    let html = email["htmlContent"].as_str().unwrap();
    let reset_token = html
        .split("token=")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/password/reset",
        None,
        Some(json!({ "token": reset_token, "new_password": "new-password-123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");

    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/password/reset",
        None,
        Some(json!({ "token": reset_token, "new_password": "another-password-123" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = common::send(&app, "GET", "/auth/me", Some(&access), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/refresh",
        None,
        Some(json!({ "refresh_token": refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/login",
        None,
        Some(json!({
            "phone_or_email": email_address,
            "password": "new-password-123"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
}

#[sqlx::test]
async fn reusing_a_rotated_refresh_token_revokes_its_session_family(pool: PgPool) {
    let (_, _, access, old_refresh) = user_session(&pool).await;
    let app = common::app(pool);
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/refresh",
        None,
        Some(json!({ "refresh_token": old_refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let replacement = response["refresh_token"].as_str().unwrap();

    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/refresh",
        None,
        Some(json!({ "refresh_token": old_refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/refresh",
        None,
        Some(json!({ "refresh_token": replacement })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = common::send(&app, "GET", "/auth/me", Some(&access), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn changing_password_revokes_old_credentials_and_keeps_a_new_session(pool: PgPool) {
    let (_, _, old_access, old_refresh) = user_session(&pool).await;
    let app = common::app(pool);
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/password/change",
        Some(&old_access),
        Some(json!({
            "current_password": "old-password-123",
            "new_password": "changed-password-123"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let new_access = response["access_token"].as_str().unwrap();

    let (status, _) = common::send(&app, "GET", "/auth/me", Some(&old_access), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = common::send(&app, "GET", "/auth/me", Some(new_access), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/refresh",
        None,
        Some(json!({ "refresh_token": old_refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn session_listing_and_revocation_invalidate_access_tokens(pool: PgPool) {
    let (_, session_id, access, _) = user_session(&pool).await;
    let app = common::app(pool);
    let (status, response) = common::send(&app, "GET", "/auth/sessions", Some(&access), None).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response[0]["id"], session_id.to_string());
    assert_eq!(response[0]["current"], true);
    let (status, response) = common::send(
        &app,
        "DELETE",
        &format!("/auth/sessions/{session_id}"),
        Some(&access),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (status, _) = common::send(&app, "GET", "/auth/me", Some(&access), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn phone_only_accounts_cannot_send_recovery_links_to_arbitrary_emails(pool: PgPool) {
    sqlx::query("INSERT INTO users (phone, password_hash) VALUES ($1, 'hash')")
        .bind(format!("2547{:08}", Uuid::new_v4().as_u128() % 100_000_000))
        .execute(&pool)
        .await
        .unwrap();
    let app = common::app(pool);
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/password/forgot",
        None,
        Some(json!({ "email": "not-linked@example.test" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
}

#[sqlx::test]
async fn registration_sends_a_verification_link_that_is_single_use(pool: PgPool) {
    let (api_url, email_rx) = mock_brevo().await;
    let app = backend::routes::router(with_mailer(common::state(pool.clone()), api_url));
    let email_address = format!("{}@test.local", Uuid::new_v4());
    let phone = format!("2547{:08}", Uuid::new_v4().as_u128() % 100_000_000);
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/register",
        None,
        Some(json!({
            "full_name": "Auth Test",
            "phone": phone,
            "email": email_address,
            "password": "long-enough-password"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");

    let email = email_rx.await.unwrap();
    assert_eq!(email["subject"], "Verify your email");
    let html = email["htmlContent"].as_str().unwrap();
    let verification_token = html
        .split("token=")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let (status, response) = common::send(
        &app,
        "POST",
        "/auth/email/verify",
        None,
        Some(json!({ "token": verification_token })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (status, _) = common::send(
        &app,
        "POST",
        "/auth/email/verify",
        None,
        Some(json!({ "token": verification_token })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let verified: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT email_verified_at FROM users WHERE email = $1")
            .bind(email_address)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(verified.is_some());
}

#[sqlx::test]
async fn cleanup_removes_old_expired_refresh_tokens(pool: PgPool) {
    let user_id: Uuid = sqlx::query_scalar("INSERT INTO users (email) VALUES ($1) RETURNING id")
        .bind(format!("{}@test.local", Uuid::new_v4()))
        .fetch_one(&pool)
        .await
        .unwrap();
    let session_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO auth_sessions (id, user_id, revoked_at)
         VALUES ($1, $2, now() - interval '100 days')",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO refresh_tokens (user_id, session_id, token_hash, expires_at, revoked_at)
         VALUES ($1, $2, $3, now() - interval '91 days', now() - interval '100 days')",
    )
    .bind(user_id)
    .bind(session_id)
    .bind(tokens::hash_refresh("old-token"))
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(auth::cleanup_auth_tokens(&pool).await.unwrap(), 1);
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM refresh_tokens WHERE session_id = $1")
            .bind(session_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, 0);
}
