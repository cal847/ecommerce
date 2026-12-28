use backend::{auth, config, routes, services, state};

use sqlx::postgres::PgPoolOptions;
// use tower_http::{compression::CompressionLayer, trace::TraceLayer};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().expect("Failed to load .env file");
    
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

    let mpesa = services::mpesa_client::DarajaClient::new(cfg.mpesa.clone());

    let state = state::AppState {
        db,
        config: std::sync::Arc::new(cfg),
        google: std::sync::Arc::new(auth::google::GoogleKeys::new()),
        mpesa: std::sync::Arc::new(mpesa),
    };

    backend::jobs::spawn_cart_cleanup(state.db.clone());
    backend::jobs::spawn_order_expiry(state.db.clone());
    backend::jobs::spawn_payment_reconciliation(state.db.clone(), state.mpesa.clone());
    backend::jobs::spawn_auth_token_cleanup(state.db.clone());

    let app = routes::app(state);

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
