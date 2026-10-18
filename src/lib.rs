pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod mail;
pub mod notifications;
pub mod places;
pub mod routes;
pub mod stories;
pub mod worker;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, Method, StatusCode, header};
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::ServeDir;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;
use crate::db::DbPool;
use crate::mail::Mailer;

#[derive(Clone)]
pub struct AppState {
    pub db: DbPool,
    pub mailer: Mailer,
    pub config: Arc<Config>,
}

/// The full HTTP app. Separate from `main` so integration tests can drive it directly.
pub fn app(state: AppState) -> Router {
    let origin = HeaderValue::from_str(&state.config.public_origin)
        .expect("PUBLIC_ORIGIN must be a valid header value");
    let cors = CorsLayer::new()
        .allow_origin(origin)
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT]);

    routes::router()
        .nest_service("/assets", ServeDir::new("assets"))
        .layer(RequestBodyLimitLayer::new(64 * 1024))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(10),
        ))
        .layer(CompressionLayer::new())
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
