mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::json;
use storytime_backend::auth;

#[tokio::test(flavor = "multi_thread")]
async fn health_and_shop() {
    let app = TestApp::new().await;

    let res = app.call(TestRequest::get("/health")).await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);

    let res = app.call(TestRequest::get("/shop/badges")).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json.as_array().unwrap().len(), 8);
    assert_eq!(res.json[2]["name"], "Diamond");
    assert_eq!(res.json[2]["price"], 5000);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn spoofed_identity_headers_are_ignored() {
    let app = TestApp::new().await;

    // The old middleware trusted `id`/`role` headers whenever the Cookie header lacked TOKEN=.
    for cookie in ["foo=bar", "st_session=", "st_session=not-a-real-token"] {
        let res = app
            .call(
                TestRequest::get("/me")
                    .cookie(cookie)
                    .header("id", "storytime")
                    .header("role", "3"),
            )
            .await;
        assert_eq!(res.status, StatusCode::UNAUTHORIZED, "cookie {cookie:?}");
    }
    let res = app
        .call(TestRequest::get("/me").header("id", "storytime"))
        .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn register_confirm_login_logout() {
    let app = TestApp::new().await;

    // Register: secure cookie flags, unconfirmed account.
    let res = app
        .call(TestRequest::post("/auth/register").json(json!({
            "username": "Marisol", "email": "Marisol@Example.com", "password": "correct horse battery"
        })))
        .await;
    assert_eq!(res.status, StatusCode::CREATED);
    let set_cookie = res.set_cookie().unwrap();
    assert!(set_cookie.contains("HttpOnly"), "{set_cookie}");
    assert!(set_cookie.contains("SameSite=Lax"), "{set_cookie}");
    assert!(set_cookie.contains("Path=/"), "{set_cookie}");
    let cookie = res.session_cookie().unwrap();
    assert_eq!(res.json["role"], "unconfirmed");
    let user_id = res.json["id"].as_i64().unwrap();

    let me = app.call(TestRequest::get("/me").cookie(&cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["username"], "Marisol");

    // Resend right after registering is rate limited.
    let res = app
        .call(TestRequest::post("/auth/resend").cookie(&cookie))
        .await;
    assert_eq!(res.status, StatusCode::TOO_MANY_REQUESTS);

    // Confirm with a known token (the real one only exists in the email).
    let (token, hash) = auth::new_token();
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    app.sql(&format!(
        "DELETE FROM email_tokens WHERE user_id = {user_id};
         INSERT INTO email_tokens (token_hash, user_id, purpose, expires_at)
         VALUES ('\\x{hex}', {user_id}, 0, now() + interval '1 hour');"
    ))
    .await;
    let res = app
        .call(TestRequest::post("/auth/confirm").json(json!({ "token": token })))
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    let me = app.call(TestRequest::get("/me").cookie(&cookie)).await;
    assert_eq!(me.json["role"], "user");

    // Tokens are single use; resend is refused once confirmed.
    let res = app
        .call(TestRequest::post("/auth/confirm").json(json!({ "token": token })))
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);
    let res = app
        .call(TestRequest::post("/auth/resend").cookie(&cookie))
        .await;
    assert_eq!(res.status, StatusCode::CONFLICT);

    // Wrong password and unknown user get the same answer.
    let wrong = app
        .call(
            TestRequest::post("/auth/login")
                .json(json!({ "login": "marisol", "password": "nope nope nope" })),
        )
        .await;
    let unknown = app
        .call(
            TestRequest::post("/auth/login")
                .json(json!({ "login": "nobody", "password": "nope nope nope" })),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    assert_eq!(wrong.json, unknown.json);

    // The system account can't be logged into.
    let res = app
        .call(
            TestRequest::post("/auth/login").json(json!({ "login": "storytime", "password": "!" })),
        )
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);

    // Login works case-insensitively by username or email, and sessions are independent.
    let by_name = app
        .call(
            TestRequest::post("/auth/login")
                .json(json!({ "login": "MARISOL", "password": "correct horse battery" })),
        )
        .await;
    assert_eq!(by_name.status, StatusCode::OK);
    let second = by_name.session_cookie().unwrap();
    let by_email = app
        .call(
            TestRequest::post("/auth/login").json(
                json!({ "login": "marisol@example.com", "password": "correct horse battery" }),
            ),
        )
        .await;
    assert_eq!(by_email.status, StatusCode::OK);

    // Logout ends only that session.
    let res = app
        .call(TestRequest::post("/auth/logout").cookie(&second))
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    assert!(res.set_cookie().unwrap().contains("Max-Age=0"));
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&second))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&cookie))
            .await
            .status,
        StatusCode::OK
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn registration_validation_and_conflicts() {
    let app = TestApp::new().await;
    app.register("quill_and_ash").await;

    let cases = [
        (
            json!({ "username": "QUILL_AND_ASH", "email": "other@example.com", "password": "long enough pw" }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "username": "someone", "email": "QUILL_AND_ASH@example.com", "password": "long enough pw" }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "username": "ab", "email": "a@example.com", "password": "long enough pw" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "username": "bad name", "email": "a@example.com", "password": "long enough pw" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "username": "okname", "email": "not-an-email", "password": "long enough pw" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({ "username": "okname", "email": "a@example.com", "password": "short" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ];
    for (body, expected) in cases {
        let res = app
            .call(TestRequest::post("/auth/register").json(body.clone()))
            .await;
        assert_eq!(res.status, expected, "{body} -> {:?}", res.json);
        assert!(res.json["error"].is_string());
    }

    app.cleanup().await;
}
