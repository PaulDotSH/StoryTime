//! Per-client rate limits (token buckets via `governor`).
//!
//! Behind the SvelteKit proxy every request arrives from 127.0.0.1, so the client is identified
//! by `X-Forwarded-For` when `TRUST_PROXY` is on. The proxy *overwrites* that header with the
//! real peer address, so it can't be spoofed through it. Only enable `TRUST_PROXY` when the
//! backend is reachable exclusively through such a proxy.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderValue, Request, Response, StatusCode, header};
use axum::response::IntoResponse;
use governor::middleware::NoOpMiddleware;
use serde_json::json;
use tower_governor::GovernorError;
use tower_governor::GovernorLayer;
use tower_governor::governor::{GovernorConfig, GovernorConfigBuilder};
use tower_governor::key_extractor::KeyExtractor;

#[derive(Clone, Copy, Debug)]
pub struct ClientIp {
    pub trust_proxy: bool,
}

impl KeyExtractor for ClientIp {
    type Key = IpAddr;

    fn extract<T>(&self, req: &Request<T>) -> Result<IpAddr, GovernorError> {
        if self.trust_proxy
            && let Some(ip) = req
                .headers()
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .and_then(|v| v.trim().parse().ok())
        {
            return Ok(ip);
        }
        req.extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip())
            .ok_or(GovernorError::UnableToExtractKey)
    }
}

pub type Limit = Arc<GovernorConfig<ClientIp, NoOpMiddleware>>;

/// `burst` requests at once, then one more every `every`.
pub fn limit(key: ClientIp, every: Duration, burst: u32) -> Limit {
    Arc::new(
        GovernorConfigBuilder::default()
            .key_extractor(key)
            .period(every)
            .burst_size(burst)
            .finish()
            .expect("valid rate limit settings"),
    )
}

pub fn layer(limit: &Limit) -> GovernorLayer<ClientIp, NoOpMiddleware, Body> {
    GovernorLayer::new(limit.clone()).error_handler(|err| match err {
        GovernorError::TooManyRequests { wait_time, .. } => {
            let mut res = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": format!("You're going a bit fast. Try again in {wait_time} seconds.") })),
            )
                .into_response();
            if let Ok(v) = HeaderValue::from_str(&wait_time.to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, v);
            }
            res
        }
        other => {
            tracing::error!(error = %other, "rate limiter could not identify the client");
            Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::from("{\"error\":\"Something went wrong on our side.\"}"))
                .unwrap()
        }
    })
}

/// Drops idle buckets so memory doesn't grow with every IP ever seen.
pub fn spawn_cleanup(limits: Vec<Limit>) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            for l in &limits {
                l.limiter().retain_recent();
            }
        }
    });
}
