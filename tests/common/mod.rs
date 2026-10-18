//! Test harness: every test gets its own freshly migrated database, dropped at the end.
//! Needs DATABASE_URL (from the environment or .env) for a role with CREATEDB.

#![allow(dead_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use diesel_async::{AsyncConnection, AsyncPgConnection, SimpleAsyncConnection};
use http_body_util::BodyExt;
use serde_json::Value;
use storytime_backend::config::{Config, StripeConfig};
use storytime_backend::mail::Mailer;
use storytime_backend::{AppState, app, db};
use tower::ServiceExt;

/// The webhook signing secret every test app is configured with.
pub const WEBHOOK_SECRET: &str = "whsec_test_harness";

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    admin_url: String,
    db_name: String,
}

impl TestApp {
    pub async fn new() -> Self {
        Self::new_with(|_| {}).await
    }

    /// Like `new`, with a chance to adjust the config first (e.g. turn rate limiting on).
    pub async fn new_with(adjust: impl FnOnce(&mut Config)) -> Self {
        dotenvy::dotenv().ok();
        let admin_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for tests");
        let db_name = format!("st_test_{}", uuid::Uuid::now_v7().simple());
        let mut admin = AsyncPgConnection::establish(&admin_url).await.unwrap();
        admin
            .batch_execute(&format!("CREATE DATABASE {db_name}"))
            .await
            .unwrap();

        let (base, _) = admin_url.rsplit_once('/').unwrap();
        let mut config = Config {
            database_url: format!("{base}/{db_name}"),
            pool_size: 4,
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            public_origin: "http://localhost:5173".into(),
            cookie_secure: false,
            smtp: None,
            mail_from: "StoryTime <test@storytime.local>".into(),
            round_secs: 24 * 3600,
            run_worker: false,
            rate_limit: false,
            trust_proxy: false,
            statement_timeout_ms: 5000,
            slow_query_ms: 100,
            stripe: Some(StripeConfig {
                secret_key: "sk_test_harness".into(),
                webhook_secret: WEBHOOK_SECRET.into(),
                // Nothing listens here; tests that call the Stripe API start a fake one.
                api_base: "http://127.0.0.1:9".into(),
                currency: "usd".into(),
                packs: storytime_backend::config::parse_packs("handful:500:499,stack:1200:999")
                    .unwrap(),
            }),
        };
        adjust(&mut config);
        db::migrate(&config.database_url).await.unwrap();
        let pool = db::pool(&config.database_url, config.pool_settings()).unwrap();
        let state = AppState::new(pool, Mailer::new(&config).unwrap(), config);
        Self {
            router: app(state.clone()),
            state,
            admin_url,
            db_name,
        }
    }

    /// Drops the test database. Call at the end of each test.
    pub async fn cleanup(self) {
        drop(self.router);
        self.state.db.close();
        drop(self.state);
        let mut admin = AsyncPgConnection::establish(&self.admin_url).await.unwrap();
        let drop_sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.db_name);
        // An autovacuum worker (owned by the superuser) can still be attached to a fresh
        // database; the test role isn't allowed to terminate it, so wait for it to finish.
        for attempt in 1..=20 {
            match admin.batch_execute(&drop_sql).await {
                Ok(()) => return,
                Err(err) if attempt < 20 => {
                    let _ = err;
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
                Err(err) => eprintln!("could not drop test database {}: {err}", self.db_name),
            }
        }
    }

    pub async fn sql(&self, statements: &str) {
        let mut conn = self.state.db.get().await.unwrap();
        conn.batch_execute(statements).await.unwrap();
    }

    pub async fn call(&self, req: TestRequest) -> TestResponse {
        send(self.router.clone(), req).await
    }

    /// Registers a user with a confirmed email (role "user") and returns the session cookie.
    pub async fn confirmed(&self, username: &str) -> String {
        let cookie = self.register(username).await;
        self.sql(&format!(
            "UPDATE users SET role = 2 WHERE username = '{username}'"
        ))
        .await;
        cookie
    }
}

/// Sends one request through the router. A free function so tests can run it on spawned tasks.
pub async fn send(router: Router, req: TestRequest) -> TestResponse {
    let mut builder = Request::builder().method(req.method).uri(req.uri);
    for (k, v) in req.headers {
        builder = builder.header(k, v);
    }
    let body = match req.json {
        Some(json) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let res = router.oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    TestResponse {
        status,
        headers,
        json,
    }
}

impl TestApp {
    /// Registers a user and returns the session cookie (`st_session=...`).
    pub async fn register(&self, username: &str) -> String {
        let res = self
            .call(TestRequest::post("/auth/register").json(serde_json::json!({
                "username": username,
                "email": format!("{username}@example.com"),
                "password": "correct horse battery",
            })))
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
        res.session_cookie()
            .expect("register sets a session cookie")
    }
}

#[derive(Clone)]
pub struct TestRequest {
    method: Method,
    uri: String,
    headers: Vec<(String, String)>,
    json: Option<Value>,
}

impl TestRequest {
    pub fn get(uri: &str) -> Self {
        Self {
            method: Method::GET,
            uri: uri.into(),
            headers: vec![],
            json: None,
        }
    }
    pub fn post(uri: &str) -> Self {
        Self {
            method: Method::POST,
            uri: uri.into(),
            headers: vec![],
            json: None,
        }
    }
    pub fn put(uri: &str) -> Self {
        Self {
            method: Method::PUT,
            uri: uri.into(),
            headers: vec![],
            json: None,
        }
    }
    pub fn patch(uri: &str) -> Self {
        Self {
            method: Method::PATCH,
            uri: uri.into(),
            headers: vec![],
            json: None,
        }
    }
    pub fn delete(uri: &str) -> Self {
        Self {
            method: Method::DELETE,
            uri: uri.into(),
            headers: vec![],
            json: None,
        }
    }
    pub fn json(mut self, json: Value) -> Self {
        self.json = Some(json);
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn cookie(self, cookie: &str) -> Self {
        self.header("cookie", cookie)
    }
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub json: Value,
}

impl TestResponse {
    pub fn set_cookie(&self) -> Option<String> {
        self.headers
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().to_owned())
    }

    /// `st_session=<token>` from Set-Cookie, ready to send back in a Cookie header.
    pub fn session_cookie(&self) -> Option<String> {
        self.set_cookie()
            .and_then(|c| c.split(';').next().map(str::to_owned))
            .filter(|c| c.starts_with("st_session=") && c.len() > "st_session=".len())
    }
}
