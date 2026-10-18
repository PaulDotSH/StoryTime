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
    db::migrate(&config.database_url).await?;
    let pool = db::pool(&config.database_url, config.pool_settings())?;

    // `storytime-backend make-admin <username>`: bootstrap the first site admin.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("make-admin") {
        let username = args
            .get(2)
            .ok_or("usage: storytime-backend make-admin <username>")?;
        return make_admin(&pool, username).await;
    }

    let state = AppState::new(pool, Mailer::new(&config)?, config);
    if state.config.run_worker {
        storytime_backend::worker::spawn(state.clone());
    }
    let listener = TcpListener::bind(state.config.bind_addr).await?;
    tracing::info!(addr = %state.config.bind_addr, "StoryTime backend listening");

    axum::serve(
        listener,
        app(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        tokio::signal::ctrl_c().await.ok();
        tracing::info!("shutting down");
    })
    .await?;
    Ok(())
}

async fn make_admin(
    pool: &db::DbPool,
    username: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use storytime_backend::auth::Role;
    use storytime_backend::db::{lower, schema::users};

    let mut conn = pool.get().await?;
    let updated = diesel::update(users::table.filter(lower(users::username).eq(lower(username))))
        .set(users::role.eq(Role::Admin))
        .execute(&mut conn)
        .await?;
    if updated == 0 {
        return Err(format!("no user named {username:?}").into());
    }
    println!("{username} is now a site admin");
    Ok(())
}
