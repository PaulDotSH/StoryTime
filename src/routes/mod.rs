pub mod account;
pub mod admin;
pub mod auth;
pub mod comments;
pub mod feed;
pub mod me;
pub mod moderation;
pub mod notifications;
pub mod places;
pub mod plot_points;
pub mod shop;
pub mod snippets;
pub mod stories;
pub mod users;

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Router, routing::get};
use diesel_async::SimpleAsyncConnection;

use crate::AppState;
use crate::error::AppResult;

pub fn router(config: &crate::config::Config) -> Router<AppState> {
    let mut auth_routes = auth::router();
    if config.rate_limit {
        // Sign-in, sign-up and email endpoints: 10 at once, then one every 6 seconds per client.
        let key = crate::ratelimit::ClientIp {
            trust_proxy: config.trust_proxy,
        };
        let strict = crate::ratelimit::limit(key, std::time::Duration::from_secs(6), 10);
        auth_routes = auth_routes.layer(crate::ratelimit::layer(&strict));
        crate::ratelimit::spawn_cleanup(vec![strict]);
    }
    Router::new()
        .route("/health", get(health))
        .nest("/auth", auth_routes)
        .nest("/me", me::router())
        .route("/feed", get(feed::global))
        .nest("/places", places::router())
        .nest("/stories", stories::router())
        .nest("/snippets", snippets::router())
        .nest("/comments", comments::router())
        .nest("/admin", admin::router())
        .nest("/notifications", notifications::router())
        .nest("/users", users::router())
        .nest(
            "/shop",
            shop::router().nest("/plot-points", plot_points::router()),
        )
        .nest("/stripe", plot_points::webhook_router())
}

/// Liveness + database reachability.
async fn health(State(state): State<AppState>) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    conn.batch_execute("SELECT 1").await?;
    Ok(StatusCode::NO_CONTENT)
}
