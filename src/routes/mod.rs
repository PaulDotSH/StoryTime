pub mod auth;
pub mod me;
pub mod shop;

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Router, routing::get};
use diesel_async::SimpleAsyncConnection;

use crate::AppState;
use crate::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .nest("/auth", auth::router())
        .route("/me", get(me::get_me))
        .route("/shop/badges", get(shop::list_badges))
}

/// Liveness + database reachability.
async fn health(State(state): State<AppState>) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    conn.batch_execute("SELECT 1").await?;
    Ok(StatusCode::NO_CONTENT)
}
