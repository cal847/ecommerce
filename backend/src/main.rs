 use backend::{
    audit,
    auth,
    config,
    error,
    models,
    normalize_phone_no,
    pagination,
    routes,
    state
};

use sqlx::postgres::PgPoolOptions;
use tower_http::{compression::CompressionLayer, trace::TraceLayer};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();

    // Logging
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "backend=info,audit=info,tower_http=info".into());
    let fmt = tracing_subscriber::fmt().with_env_filter(filter);
    if std::env::var("LOG_FORMAT").as_deref() == Ok("json") {
        fmt.json().init(); // production: one JSON object per line, easy to ship to a log service
    } else {
        fmt.init();
    }

    let cfg = config::Config::from_env()?;
    let port = cfg.port;

    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&cfg.database_url)
        .await?;
    sqlx::migrate!().run(&db).await?;

    let state = state::AppState {
        db,
        config: std::sync::Arc::new(cfg),
        google: std::sync::Arc::new(auth::google::GoogleKeys::new()),
    };

    let app = routes::router(state)
        .layer(TraceLayer::new_for_http())
        .layer(CompressionLayer::new());

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
