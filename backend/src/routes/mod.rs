use crate::state::AppState;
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

mod admin_analytics;
mod admin_catalogue;
mod admin_deliveries;
mod admin_orders;
mod admin_payments;
mod admin_users;
mod auth;
mod cart;
mod catalogue;
mod health;
mod mpesa;
mod orders;
mod payments;
mod rider;
mod settings;

// async fn admin_ping(_admin: AdminUser) -> &'static str {
//     "hello admin"
// }

/// Everything except /auth. Shared by tests and production.
fn core(state: &AppState) -> Router {
    let admin = admin_users::router()
        .merge(admin_catalogue::router())
        .merge(admin_deliveries::router())
        .merge(settings::admin_router())
        .merge(admin_orders::router())
        .merge(admin_payments::router())
        .merge(admin_analytics::router());

    Router::new()
        .route("/health", get(health::health))
        .route("/products", get(catalogue::list_products))
        .route("/products/{slug}", get(catalogue::get_product))
        .route("/categories", get(catalogue::list_categories))
        .nest("/rider", rider::router())
        .nest("/admin", admin)
        .route("/settings", get(settings::get_public))
        .merge(mpesa::router())
        .with_state(state.clone())
}

/// Routes only, no middleware. Tests use this.
pub fn router(state: AppState) -> Router {
    let auth = auth::router().with_state(state.clone());
    let cart = cart::router().with_state(state.clone());
    let orders = orders::router()
        .merge(payments::router())
        .with_state(state.clone());
    core(&state)
        .nest("/auth", auth)
        .nest("/cart", cart)
        .merge(orders)
}

/// Production app: routes plus rate limits, CORS, tracing, timeouts, headers.
pub fn app(state: AppState) -> Router {
    let config = state.config.clone();

    // Strict limiter for /auth only: burst of 5, then one request per 6 seconds, per IP.
    let auth_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_second(6)
            .burst_size(5)
            .finish()
            .expect("valid governor config"),
    );
    let limiter = auth_conf.limiter().clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            limiter.retain_recent();
        }
    });

    let auth = auth::router()
        .with_state(state.clone())
        .layer(GovernorLayer::new(auth_conf))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let cart_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_second(1)
            .burst_size(30)
            .finish()
            .expect("valid governor config"),
    );
    let limiter = cart_conf.limiter().clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            limiter.retain_recent();
        }
    });

    let cart = cart::router()
        .with_state(state.clone())
        .layer(GovernorLayer::new(cart_conf))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    let orders_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_second(3)
            .burst_size(10)
            .finish()
            .expect("valid governor config"),
    );
    let limiter = orders_conf.limiter().clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            limiter.retain_recent();
        }
    });
    let orders = orders::router()
        .merge(payments::router())
        .with_state(state.clone())
        .layer(GovernorLayer::new(orders_conf))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));

    with_middleware(
        core(&state)
            .nest("/auth", auth)
            .nest("/cart", cart)
            .merge(orders),
        &config,
    )
}

/// Everything that is not business logic: rate limits, CORS, tracing, timeouts, headers.
/// `main.rs` calls this; tests don't.
fn with_middleware(router: Router, config: &crate::config::Config) -> Router {
    let request_id = HeaderName::from_static("x-request-id");

    let global_conf = Arc::new(
        GovernorConfigBuilder::default()
            .per_millisecond(100)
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
            config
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

    router.layer(GovernorLayer::new(global_conf)).layer(
        ServiceBuilder::new()
            .layer(SetRequestIdLayer::new(request_id.clone(), MakeRequestUuid))
            .layer(
                TraceLayer::new_for_http().make_span_with(|req: &Request<_>| {
                    let id = req
                        .headers()
                        .get("x-request-id")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("-");
                    let path = req.uri().path();
                    let path = if path.starts_with("/payments/callback/") {
                        "/payments/callback/***"
                    } else {
                        path
                    };
                    tracing::info_span!("http",
                        method = %req.method(), path = %path, request_id = %id)
                }),
            )
            .layer(PropagateRequestIdLayer::new(request_id))
            .layer(cors)
            .layer(TimeoutLayer::with_status_code(
                StatusCode::REQUEST_TIMEOUT,
                Duration::from_secs(15),
            ))
            .layer(RequestBodyLimitLayer::new(1024 * 1024))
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
}
