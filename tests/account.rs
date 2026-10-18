//! GDPR: personal-data export and account deletion.

mod common;

use axum::http::{StatusCode, header};
use common::{TestApp, TestRequest};
use diesel::sql_types::BigInt;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};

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

async fn created(app: &TestApp, req: TestRequest) -> String {
    let res = app.call(req).await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    res.json["id"].as_str().unwrap().to_owned()
}

async fn ok(app: &TestApp, req: TestRequest) -> Value {
    let res = app.call(req).await;
    assert!(res.status.is_success(), "{} {:?}", res.status, res.json);
    res.json
}

fn new_story(title: &str) -> TestRequest {
    TestRequest::post("/stories")
        .json(json!({ "place": "fantasy", "title": title, "body": format!("{title} begins.") }))
}

fn comment(snippet: &str, body: &str, parent: Option<&str>) -> TestRequest {
    TestRequest::post(&format!("/snippets/{snippet}/comments"))
        .json(json!({ "body": body, "parent_id": parent }))
}

fn snippet_vote(snippet: &str) -> TestRequest {
    TestRequest::put(&format!("/snippets/{snippet}/vote")).json(json!({ "value": 1 }))
}

fn comment_vote(comment: &str) -> TestRequest {
    TestRequest::put(&format!("/comments/{comment}/vote")).json(json!({ "value": 1 }))
}

async fn story(app: &TestApp, id: &str) -> Value {
    ok(app, TestRequest::get(&format!("/stories/{id}"))).await
}

async fn karma(app: &TestApp, username: &str) -> i64 {
    count(
        app,
        &format!("SELECT karma::bigint AS n FROM users WHERE username = '{username}'"),
    )
    .await
}

/// Rows where a denormalized score or karma disagrees with the votes it's derived from.
async fn inconsistencies(app: &TestApp) -> i64 {
    count(
        app,
        "SELECT (
            (SELECT count(*) FROM snippets s WHERE s.score <>
                coalesce((SELECT sum(value) FROM snippet_votes WHERE snippet_id = s.id), 0))
          + (SELECT count(*) FROM comments c WHERE c.score <>
                coalesce((SELECT sum(value) FROM comment_votes WHERE comment_id = c.id), 0))
          + (SELECT count(*) FROM stories st WHERE st.score <>
                coalesce((SELECT sum(score) FROM snippets WHERE story_id = st.id AND is_canon), 0))
          + (SELECT count(*) FROM users u WHERE u.karma <>
                coalesce((SELECT sum(v.value) FROM snippet_votes v JOIN snippets s ON s.id = v.snippet_id
                          WHERE s.author_id = u.id), 0)
              + coalesce((SELECT sum(v.value) FROM comment_votes v JOIN comments c ON c.id = v.comment_id
                          WHERE c.author_id = u.id), 0))
        )::bigint AS n",
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn export_contains_the_users_own_data() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;

    let anon = app.call(TestRequest::get("/me/export")).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);

    let id = created(&app, new_story("Lantern").cookie(&ann)).await;
    let opening = story(&app, &id).await["canon"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ben_comment = created(&app, comment(&opening, "Lovely start.", None).cookie(&ben)).await;
    created(
        &app,
        comment(&opening, "Thank you!", Some(&ben_comment)).cookie(&ann),
    )
    .await;
    ok(&app, comment_vote(&ben_comment).cookie(&ann)).await;
    ok(&app, snippet_vote(&opening).cookie(&ben)).await;
    app.sql(
        "INSERT INTO user_badges (user_id, badge_id) SELECT id, 2 FROM users WHERE username = 'ann';
         INSERT INTO pp_ledger (user_id, delta, reason, ref) SELECT id, 500, 0, 'test' FROM users WHERE username = 'ann';",
    )
    .await;

    let res = app.call(TestRequest::get("/me/export").cookie(&ann)).await;
    assert_eq!(res.status, StatusCode::OK);
    let disposition = res.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(
        disposition.starts_with("attachment; filename=\"storytime-ann-"),
        "{disposition}"
    );
    let x = res.json;
    assert_eq!(x["profile"]["username"], "ann");
    assert_eq!(x["profile"]["email"], "ann@example.com");
    assert_eq!(x["profile"]["karma"], 1);
    assert!(x["profile"].get("pw_hash").is_none());
    assert_eq!(x["stories"].as_array().unwrap().len(), 1);
    assert_eq!(x["stories"][0]["title"], "Lantern");
    assert_eq!(x["parts"].as_array().unwrap().len(), 1);
    assert_eq!(x["parts"][0]["body"], "Lantern begins.");
    assert_eq!(x["parts"][0]["status"], "visible");
    // Only her own comment, not Ben's.
    let comments = x["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["body"], "Thank you!");
    assert_eq!(comments[0]["parent_id"], ben_comment.as_str());
    assert_eq!(
        x["votes"]["comments"],
        json!([{ "comment_id": ben_comment, "value": 1 }])
    );
    assert_eq!(x["votes"]["parts"].as_array().unwrap().len(), 0);
    assert_eq!(x["badges"][0]["name"], "Caffeine Connoisseur");
    assert_eq!(x["plot_points_ledger"][0]["delta"], 500);
    assert_eq!(x["plot_points_ledger"][0]["reason"], "purchase");
    let kinds: Vec<&str> = x["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["snippet_comment"]);

    // Ben's export has Ben's vote, not Ann's.
    let theirs = ok(&app, TestRequest::get("/me/export").cookie(&ben)).await;
    assert_eq!(theirs["profile"]["username"], "ben");
    assert_eq!(theirs["votes"]["parts"][0]["part_id"], opening.as_str());
    assert_eq!(theirs["votes"]["comments"].as_array().unwrap().len(), 0);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deletion_anonymizes_signs_out_and_keeps_the_writing() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;
    let cat = app.confirmed("cat").await;
    // A second Ann session on another device.
    let ann_phone = app
        .call(
            TestRequest::post("/auth/login")
                .json(json!({ "login": "ann", "password": "correct horse battery" })),
        )
        .await
        .session_cookie()
        .unwrap();

    let id = created(&app, new_story("Lantern").cookie(&ann)).await;
    let opening = story(&app, &id).await["canon"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ben_part = created(
        &app,
        TestRequest::post(&format!("/stories/{id}/continue"))
            .json(json!({ "body": "Ben's part.", "is_final": false, "expected_tip": opening }))
            .cookie(&ben),
    )
    .await;
    let ben_comment = created(&app, comment(&opening, "Lovely start.", None).cookie(&ben)).await;
    let ann_reply = created(
        &app,
        comment(&opening, "Thank you!", Some(&ben_comment)).cookie(&ann),
    )
    .await;
    // Ann's votes, which go away with her account.
    ok(&app, snippet_vote(&ben_part).cookie(&ann)).await;
    ok(&app, comment_vote(&ben_comment).cookie(&ann)).await;
    // Votes on Ann's writing, which stay.
    ok(&app, snippet_vote(&opening).cookie(&cat)).await;
    ok(&app, comment_vote(&ann_reply).cookie(&ben)).await;
    app.sql(
        "INSERT INTO places (slug, description, rules, owner_id)
             SELECT 'anns_attic', 'Dusty.', '', id FROM users WHERE username = 'ann';
         INSERT INTO place_moderators (place_id, user_id, perms)
             SELECT p.id, u.id, 1 FROM places p, users u WHERE p.slug = 'fantasy' AND u.username = 'ann';
         INSERT INTO user_badges (user_id, badge_id) SELECT id, 2 FROM users WHERE username = 'ann';",
    )
    .await;
    assert_eq!(karma(&app, "ann").await, 2);
    assert_eq!(karma(&app, "ben").await, 2);
    assert_eq!(story(&app, &id).await["score"], 1);
    let ann_id = ok(&app, TestRequest::get("/me").cookie(&ann)).await["id"]
        .as_i64()
        .unwrap();

    // The password is required.
    let wrong = app
        .call(
            TestRequest::delete("/me")
                .json(json!({ "password": "not my password" }))
                .cookie(&ann),
        )
        .await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        ok(&app, TestRequest::get("/me").cookie(&ann)).await["username"],
        "ann"
    );

    let res = app
        .call(
            TestRequest::delete("/me")
                .json(json!({ "password": "correct horse battery" }))
                .cookie(&ann),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT, "{:?}", res.json);
    assert!(res.set_cookie().unwrap().starts_with("st_session=;"));

    // Signed out everywhere, right away (the session cache was invalidated too).
    for cookie in [&ann, &ann_phone] {
        let me = app.call(TestRequest::get("/me").cookie(cookie)).await;
        assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    }
    for login in ["ann", "ann@example.com", &format!("deleted_{ann_id}")] {
        let res = app
            .call(
                TestRequest::post("/auth/login")
                    .json(json!({ "login": login, "password": "correct horse battery" })),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{login}");
    }

    // The row is anonymized, and the personal rows are gone.
    assert_eq!(
        count(
            &app,
            &format!(
                "SELECT count(*) AS n FROM users WHERE id = {ann_id}
                   AND username = 'deleted_{ann_id}' AND email = 'deleted-{ann_id}@deleted.invalid'
                   AND pw_hash = '!' AND role = 1 AND deleted_at IS NOT NULL"
            ),
        )
        .await,
        1
    );
    for table in [
        "sessions",
        "email_tokens",
        "notifications",
        "snippet_votes",
        "comment_votes",
        "place_moderators",
        "user_badges",
    ] {
        let n = count(
            &app,
            &format!("SELECT count(*) AS n FROM {table} WHERE user_id = {ann_id}"),
        )
        .await;
        assert_eq!(n, 0, "{table}");
    }

    // Her writing stays, credited to [deleted].
    let s = story(&app, &id).await;
    assert_eq!(s["author"], "[deleted]");
    assert_eq!(s["canon"][0]["author"], "[deleted]");
    assert_eq!(s["canon"][0]["body"], "Lantern begins.");
    assert_eq!(s["score"], 1, "Cat's vote on her opening still counts");
    let thread = ok(
        &app,
        TestRequest::get(&format!(
            "/snippets/{opening}/comments?parent={ben_comment}"
        )),
    )
    .await;
    assert_eq!(thread["items"][0]["author"], "[deleted]");
    assert_eq!(thread["items"][0]["body"], "Thank you!");
    let feed = ok(&app, TestRequest::get("/places/fantasy/stories?sort=new")).await;
    assert_eq!(feed["items"][0]["author"], "[deleted]");

    // Her votes are taken back out of Ben's karma and scores; votes on her writing stay.
    assert_eq!(karma(&app, "ben").await, 0);
    assert_eq!(
        count(
            &app,
            &format!("SELECT score::bigint AS n FROM snippets WHERE id = '{ben_part}'")
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &app,
            &format!("SELECT karma::bigint AS n FROM users WHERE id = {ann_id}")
        )
        .await,
        2
    );
    assert_eq!(inconsistencies(&app).await, 0);

    // No public profile; her place went to the system account.
    for name in ["ann".to_owned(), format!("deleted_{ann_id}")] {
        let profile = app.call(TestRequest::get(&format!("/users/{name}"))).await;
        assert_eq!(profile.status, StatusCode::NOT_FOUND, "{name}");
    }
    let attic = ok(&app, TestRequest::get("/places/anns_attic")).await;
    assert_eq!(attic["owner"], "storytime");
    let fantasy = ok(&app, TestRequest::get("/places/fantasy")).await;
    assert_eq!(fantasy["moderators"], json!([]));

    // Ben's reply notification no longer names her.
    let inbox = ok(&app, TestRequest::get("/notifications").cookie(&ben)).await;
    let reply = inbox["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "comment_reply")
        .expect("Ben was notified of the reply");
    assert_eq!(reply["data"]["by"], "[deleted]");

    // The name is free again; the placeholder prefix is reserved.
    app.register("ann").await;
    let reserved = app
        .call(TestRequest::post("/auth/register").json(json!({
            "username": "Deleted_99", "email": "d@example.com", "password": "correct horse battery",
        })))
        .await;
    assert_eq!(reserved.status, StatusCode::UNPROCESSABLE_ENTITY);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleted_accounts_get_no_new_notifications() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;
    let id = created(&app, new_story("Lantern").cookie(&ann)).await;
    let opening = story(&app, &id).await["canon"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &app,
        TestRequest::delete("/me")
            .json(json!({ "password": "correct horse battery" }))
            .cookie(&ann),
    )
    .await;

    // A comment on her opening would normally notify her.
    created(&app, comment(&opening, "Still lovely.", None).cookie(&ben)).await;
    assert_eq!(
        count(
            &app,
            "SELECT count(*) AS n FROM notifications n JOIN users u ON u.id = n.user_id
              WHERE u.deleted_at IS NOT NULL"
        )
        .await,
        0
    );
    app.cleanup().await;
}
