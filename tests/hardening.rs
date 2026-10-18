//! Rate limits, the session cache, timeouts and response headers.

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use diesel_async::SimpleAsyncConnection;
use serde_json::json;

fn login_from(ip: &str) -> TestRequest {
    TestRequest::post("/auth/login")
        .json(json!({ "login": "nobody", "password": "wrong password" }))
        .header("x-forwarded-for", ip)
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_endpoints_are_rate_limited_per_client() {
    let app = TestApp::new_with(|c| {
        c.rate_limit = true;
        c.trust_proxy = true;
    })
    .await;

    // 10 attempts are allowed at once, then the client has to wait.
    for i in 0..10 {
        let res = app.call(login_from("203.0.113.7")).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "attempt {i}");
    }
    let limited = app.call(login_from("203.0.113.7")).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers.contains_key("retry-after"));
    assert!(
        limited.json["error"]
            .as_str()
            .unwrap()
            .contains("Try again")
    );

    // Another client has its own bucket; ordinary reads use the generous global limit.
    assert_eq!(
        app.call(login_from("198.51.100.20")).await.status,
        StatusCode::BAD_REQUEST
    );
    let feed = app
        .call(TestRequest::get("/feed").header("x-forwarded-for", "203.0.113.7"))
        .await;
    assert_eq!(feed.status, StatusCode::OK);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cached_sessions_are_invalidated_when_it_matters() {
    let app = TestApp::new().await;
    let root = app.confirmed("root").await;
    let dan = app.confirmed("dan").await;
    app.sql("UPDATE users SET role = 3 WHERE username = 'root'")
        .await;

    // Warm the cache for dan, then ban him: the very next write is refused.
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&dan)).await.status,
        StatusCode::OK
    );
    app.call(
        TestRequest::put("/admin/users/dan/ban")
            .json(json!({}))
            .cookie(&root),
    )
    .await;
    let story = TestRequest::post("/stories")
        .json(json!({ "place": "fantasy", "title": "T", "body": "B" }))
        .cookie(&dan);
    assert_eq!(app.call(story.clone()).await.status, StatusCode::FORBIDDEN);
    app.call(TestRequest::delete("/admin/users/dan/ban").cookie(&root))
        .await;
    assert_eq!(app.call(story).await.status, StatusCode::CREATED);

    // A promotion shows up immediately too.
    app.call(
        TestRequest::put("/admin/users/dan/role")
            .json(json!({ "role": "admin" }))
            .cookie(&root),
    )
    .await;
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&dan)).await.json["role"],
        "admin"
    );

    // Logging out ends a cached session at once.
    app.call(TestRequest::post("/auth/logout").cookie(&dan))
        .await;
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&dan)).await.status,
        StatusCode::UNAUTHORIZED
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn runaway_statements_are_cut_off() {
    let app = TestApp::new_with(|c| c.statement_timeout_ms = 300).await;
    let mut conn = app.state.db.get().await.unwrap();
    let err = conn.batch_execute("SELECT pg_sleep(2)").await.unwrap_err();
    assert!(err.to_string().contains("statement timeout"), "{err}");
    drop(conn);
    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn security_headers() {
    let app = TestApp::new().await;
    let res = app.call(TestRequest::get("/health")).await;
    assert_eq!(res.headers["x-content-type-options"], "nosniff");
    assert_eq!(res.headers["referrer-policy"], "no-referrer");
    app.cleanup().await;
}
