//! Profiles, account settings, password reset and badge awards.

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use diesel::sql_types::BigInt;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};
use storytime_backend::{auth, worker};

#[derive(diesel::QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

async fn count(app: &TestApp, sql: &str) -> i64 {
    let mut conn = app.state.db.get().await.unwrap();
    diesel::sql_query(sql)
        .get_result::<Count>(&mut conn)
        .await
        .unwrap()
        .n
}

async fn new_story(app: &TestApp, cookie: &str, place: &str, title: &str) -> String {
    let res = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": place, "title": title, "body": format!("{title} begins.") }))
                .cookie(cookie),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    res.json["id"].as_str().unwrap().to_owned()
}

async fn opening(app: &TestApp, id: &str, cookie: &str) -> String {
    let s = app
        .call(TestRequest::get(&format!("/stories/{id}")).cookie(cookie))
        .await;
    s.json["canon"][0]["id"].as_str().unwrap().to_owned()
}

fn titles(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap().to_owned())
        .collect()
}

async fn login(app: &TestApp, login: &str, password: &str) -> (StatusCode, Option<String>) {
    let res = app
        .call(
            TestRequest::post("/auth/login").json(json!({ "login": login, "password": password })),
        )
        .await;
    (res.status, res.session_cookie())
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_lists() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;

    let first = new_story(&app, &ann, "fantasy", "First").await;
    let second = new_story(&app, &ann, "scifi", "Second").await;
    let third = new_story(&app, &ann, "horror", "Third").await;
    // Ben continues "Second" and wins; "First" and "Third" end up abandoned (empty rounds).
    let second_opening = opening(&app, &second, &ann).await;
    app.call(
        TestRequest::post(&format!("/stories/{second}/continue"))
            .json(json!({ "body": "Ben's part", "expected_tip": second_opening }))
            .cookie(&ben),
    )
    .await;
    app.sql("UPDATE stories SET next_canon_at = now() - interval '1 second' WHERE status = 0")
        .await;
    let mut conn = app.state.db.get().await.unwrap();
    worker::close_due_rounds(&mut conn, 3600).await.unwrap();
    drop(conn);

    // A pending story in an approval place is only listed for its author.
    app.sql("UPDATE places SET require_approval = true WHERE slug = 'mystery'")
        .await;
    new_story(&app, &ann, "mystery", "Pending").await;

    let profile = app.call(TestRequest::get("/users/ANN")).await;
    assert_eq!(profile.json["stories"], 3);
    assert_eq!(profile.json["canon_parts"], 3);
    assert_eq!(
        app.call(TestRequest::get("/users/ben")).await.json["canon_parts"],
        1
    );
    assert_eq!(
        app.call(TestRequest::get("/users/ghost")).await.status,
        StatusCode::NOT_FOUND
    );

    let public = app.call(TestRequest::get("/users/ann/stories")).await;
    assert_eq!(titles(&public.json), ["Third", "Second", "First"]);
    assert_eq!(public.json["items"][0]["status"], "abandoned");
    let own = app
        .call(TestRequest::get("/users/ann/stories").cookie(&ann))
        .await;
    assert_eq!(titles(&own.json), ["Pending", "Third", "Second", "First"]);
    let p1 = app
        .call(TestRequest::get("/users/ann/stories?limit=2"))
        .await;
    let next = p1.json["next"].as_str().unwrap();
    let p2 = app
        .call(TestRequest::get(&format!(
            "/users/ann/stories?limit=2&cursor={next}"
        )))
        .await;
    assert_eq!(titles(&p2.json), ["First"]);

    // Parts and comments, newest first, hiding removed stories and deleted comments.
    let parts = app.call(TestRequest::get("/users/ben/snippets")).await;
    let item = &parts.json["items"][0];
    assert_eq!(item["story_title"], "Second");
    assert_eq!(item["part"], 2);
    assert_eq!(item["is_canon"], true);
    assert_eq!(item["excerpt"], "Ben's part");

    let first_opening = opening(&app, &first, &ann).await;
    let third_opening = opening(&app, &third, &ann).await;
    let comment = |snippet: &str, body: &str| {
        TestRequest::post(&format!("/snippets/{snippet}/comments")).json(json!({ "body": body }))
    };
    app.call(comment(&first_opening, "On First").cookie(&ben))
        .await;
    let gone = app
        .call(comment(&third_opening, "On Third").cookie(&ben))
        .await;
    let gone_id = gone.json["id"].as_str().unwrap().to_owned();
    app.call(comment(&second_opening, "On Second").cookie(&ben))
        .await;
    app.call(TestRequest::delete(&format!("/comments/{gone_id}")).cookie(&ben))
        .await;
    app.sql(&format!(
        "UPDATE stories SET status = 3 WHERE id = '{first}'"
    ))
    .await;
    let comments = app.call(TestRequest::get("/users/ben/comments")).await;
    let bodies: Vec<&str> = comments.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["On Second"]);
    assert_eq!(
        app.call(TestRequest::get("/users/ann/stories")).await.json["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn account_settings() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let root = app.confirmed("root").await;
    app.confirmed("taken").await;
    app.sql("UPDATE users SET role = 3 WHERE username = 'root'")
        .await;

    // Ledger: newest first, paginated.
    app.call(
        TestRequest::post("/admin/users/ann/plot-points")
            .json(json!({ "delta": 600, "note": "welcome gift" }))
            .cookie(&root),
    )
    .await;
    app.call(TestRequest::post("/shop/badges/2/buy").cookie(&ann))
        .await;
    let ledger = app.call(TestRequest::get("/me/ledger").cookie(&ann)).await;
    let items = ledger.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["reason"], "badge");
    assert_eq!(items[0]["delta"], -500);
    assert_eq!(items[0]["ref"], "badge:2");
    assert_eq!(items[1]["reason"], "admin");
    let p1 = app
        .call(TestRequest::get("/me/ledger?limit=1").cookie(&ann))
        .await;
    let before = p1.json["next"].as_i64().unwrap();
    let p2 = app
        .call(TestRequest::get(&format!("/me/ledger?limit=1&before={before}")).cookie(&ann))
        .await;
    assert_eq!(p2.json["items"][0]["reason"], "admin");
    assert_eq!(p2.json["next"], json!(null));

    // Password change: other sessions end, this one stays.
    let (_, other) = login(&app, "ann", "correct horse battery").await;
    let other = other.unwrap();
    let change = |current: &str, new: &str| {
        TestRequest::post("/me/password").json(json!({ "current": current, "new": new }))
    };
    assert_eq!(
        app.call(change("wrong password", "new password 1").cookie(&ann))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(change("correct horse battery", "short").cookie(&ann))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(change("correct horse battery", "new password 1").cookie(&ann))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&other))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&ann)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        login(&app, "ann", "correct horse battery").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(login(&app, "ann", "new password 1").await.0, StatusCode::OK);

    // Email change: needs the password, must be unique, and requires re-confirming.
    let email = |address: &str, password: &str| {
        TestRequest::put("/me/email").json(json!({ "email": address, "password": password }))
    };
    assert_eq!(
        app.call(email("new@example.com", "nope nope").cookie(&ann))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(email("TAKEN@example.com", "new password 1").cookie(&ann))
            .await
            .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(email("bad", "new password 1").cookie(&ann))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(email("new@example.com", "new password 1").cookie(&ann))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let me = app.call(TestRequest::get("/me").cookie(&ann)).await;
    assert_eq!(me.json["email"], "new@example.com");
    assert_eq!(me.json["role"], "unconfirmed");
    assert_eq!(
        count(&app, "SELECT count(*) AS n FROM email_tokens t JOIN users u ON u.id = t.user_id WHERE u.username = 'ann' AND t.purpose = 0").await,
        1
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn password_reset() {
    let app = TestApp::new().await;
    let cookie = app.register("forgetful").await;
    let forgot = |address: &str| {
        TestRequest::post("/auth/password/forgot").json(json!({ "email": address }))
    };
    let tokens = "SELECT count(*) AS n FROM email_tokens WHERE purpose = 1";

    assert_eq!(
        app.call(forgot("nobody@example.com")).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(count(&app, tokens).await, 0);
    assert_eq!(
        app.call(forgot("FORGETFUL@example.com")).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(count(&app, tokens).await, 1);
    // A second request within a minute doesn't send another email.
    let created =
        "SELECT extract(epoch FROM created_at)::bigint AS n FROM email_tokens WHERE purpose = 1";
    let before = count(&app, created).await;
    app.call(forgot("forgetful@example.com")).await;
    assert_eq!(count(&app, tokens).await, 1);
    assert_eq!(count(&app, created).await, before);

    // Swap in a token we know (the real one is only in the email).
    let (token, hash) = auth::new_token();
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    app.sql(&format!(
        "UPDATE email_tokens SET token_hash = '\\x{hex}' WHERE purpose = 1"
    ))
    .await;
    let reset = |password: &str| {
        TestRequest::post("/auth/password/reset")
            .json(json!({ "token": token, "password": password }))
    };
    assert_eq!(
        app.call(reset("short")).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(reset("a brand new password")).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(reset("another new password")).await.status,
        StatusCode::BAD_REQUEST
    );

    // Every session ended; the new password works; the link confirmed the email.
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&cookie))
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login(&app, "forgetful", "correct horse battery").await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, fresh) = login(&app, "forgetful", "a brand new password").await;
    assert_eq!(status, StatusCode::OK);
    let me = app
        .call(TestRequest::get("/me").cookie(&fresh.unwrap()))
        .await;
    assert_eq!(me.json["role"], "user");

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn admin_badge_awards() {
    let app = TestApp::new().await;
    let root = app.confirmed("root").await;
    let winner = app.confirmed("winner").await;
    app.sql("UPDATE users SET role = 3 WHERE username = 'root'")
        .await;

    let award = TestRequest::put("/admin/users/winner/badges/3");
    assert_eq!(
        app.call(award.clone().cookie(&winner)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(award.clone().cookie(&root)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(award.cookie(&root)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(TestRequest::put("/admin/users/winner/badges/99").cookie(&root))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let profile = app.call(TestRequest::get("/users/winner")).await;
    assert_eq!(profile.json["badges"].as_array().unwrap().len(), 1);
    assert_eq!(profile.json["badges"][0]["name"], "Diamond");
    let inbox = app
        .call(TestRequest::get("/notifications").cookie(&winner))
        .await;
    assert_eq!(
        inbox.json["items"].as_array().unwrap().len(),
        1,
        "awarding twice notifies once"
    );
    assert_eq!(inbox.json["items"][0]["data"]["awarded"], true);

    let revoke = TestRequest::delete("/admin/users/winner/badges/3");
    assert_eq!(
        app.call(revoke.clone().cookie(&root)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(revoke.cookie(&root)).await.status,
        StatusCode::NOT_FOUND
    );

    app.cleanup().await;
}
