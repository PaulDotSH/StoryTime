pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod mail;
pub mod notifications;
pub mod places;
pub mod ratelimit;
pub mod routes;
pub mod stories;
pub mod stripe;
pub mod worker;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, Method, StatusCode, header};
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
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
    pub sessions: auth::SessionCache,
}

impl AppState {
    pub fn new(db: DbPool, mailer: Mailer, config: Config) -> Self {
        Self {
            db,
            mailer,
            config: Arc::new(config),
            sessions: auth::SessionCache::new(),
        }
    }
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

    let mut router = routes::router(&state.config).nest_service("/assets", ServeDir::new("assets"));
    if state.config.rate_limit {
        // A generous per-client ceiling for everything: 100 requests at once, 10/s sustained.
        let key = ratelimit::ClientIp {
            trust_proxy: state.config.trust_proxy,
        };
        let global = ratelimit::limit(key, Duration::from_millis(100), 100);
        router = router.layer(ratelimit::layer(&global));
        ratelimit::spawn_cleanup(vec![global]);
    }

    router
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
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
