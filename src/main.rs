use std::sync::Arc;

use storytime_backend::config::Config;
use storytime_backend::mail::Mailer;
use storytime_backend::{AppState, app, db};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "storytime_backend=info,tower_http=info".into()),
        )
        .init();

    let config = Config::from_env()?;
    let pool = db::pool(&config.database_url, config.pool_size)?;
    db::migrate(&pool).await?;

    let state = AppState {
        db: pool,
        mailer: Mailer::new(&config)?,
        config: Arc::new(config),
    };
    if state.config.run_worker {
        storytime_backend::worker::spawn(state.clone());
    }
    let listener = TcpListener::bind(state.config.bind_addr).await?;
    tracing::info!(addr = %state.config.bind_addr, "StoryTime backend listening");

    axum::serve(listener, app(state))
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}
