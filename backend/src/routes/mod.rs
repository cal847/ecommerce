use crate::{auth::extractor::AdminUser, state::AppState};
use axum::{
    Router,
    http::{HeaderName, HeaderValue, Method, Request, StatusCode, header},
    routing::get,
};
use std::{sync::Arc, time::Duration};
use tower::ServiceBuilder;
use tower_governor::{GovernorLayer, governor::GovernorConfigBuilder};
use tower_http::{
    cors::CorsLayer,
    limit::RequestBodyLimitLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

mod admin_catalogue;
mod auth;
mod health;
// mod admin_deliveries;
mod admin_users;
mod catalogue;
mod rider;

async fn admin_ping(_admin: AdminUser) -> &'static str {
    "hello admin"
}

pub fn router(state: AppState) -> Router {
    let admin = admin_users::router().merge(admin_catalogue::router());
    // .merge(admin_deliveries::router())
    let request_id = HeaderName::from_static("x-request-id");

    // Strict limiter for /auth: burst of 5, then one request per 6 seconds, per IP.
    let auth_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_second(6)
            .burst_size(5)
            .finish()
            .expect("valid governor config"),
    );
    // Without this the limiter's memory grows forever.
    let limiter = auth_conf.limiter().clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            limiter.retain_recent();
        }
    });

    // Generous limiter for everything else.
    let global_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_millisecond(100) // ~10 req/s sustained
            .burst_size(40)
            .finish()
            .expect("valid governor config"),
    );
    let limiter = global_conf.limiter().clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            limiter.retain_recent();
        }
    });

    let cors = CorsLayer::new()
        .allow_origin(
            state
                .config
                .cors_origins
                .iter()
                .map(|o| o.parse::<HeaderValue>().expect("valid CORS origin"))
                .collect::<Vec<_>>(),
        )
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("x-cart-token"),
            HeaderName::from_static("idempotency-key"),
        ]);

    Router::new()
        .route("/health", get(health::health))
        .route("/products", get(catalogue::list_products))
        .route("/products/{slug}", get(catalogue::get_product))
        .route("/categories", get(catalogue::list_categories))
        .nest("/rider", rider::router())
        // .route("/admin/ping", get(admin_ping))
        .nest(
            "/auth",
            auth::router().layer(GovernorLayer::new(auth_conf)).layer(
                SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                ),
            ),
        )
        .layer(GovernorLayer::new(global_conf))
        .layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::new(request_id.clone(), MakeRequestUuid))
                .layer(
                    TraceLayer::new_for_http().make_span_with(|req: &Request<_>| {
                        let id = req
                            .headers()
                            .get("x-request-id")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("-");
                        // path() only: query strings can carry tokens.
                        tracing::info_span!("http",
                            method = %req.method(), path = %req.uri().path(), request_id = %id)
                    }),
                )
                .layer(PropagateRequestIdLayer::new(request_id))
                .layer(cors)
                .layer(TimeoutLayer::with_status_code(
                    StatusCode::REQUEST_TIMEOUT,
                    Duration::from_secs(15),
                ))
                .layer(RequestBodyLimitLayer::new(1024 * 1024)) // 1 MB; image upload gets its own limit later
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::X_FRAME_OPTIONS,
                    HeaderValue::from_static("DENY"),
                ))
                .layer(SetResponseHeaderLayer::overriding(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                )),
        )
        .with_state(state)
}
