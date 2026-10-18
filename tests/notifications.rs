mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn inbox_pagination_and_read_state() {
    let app = TestApp::new().await;
    let reader = app.confirmed("reader").await;
    let other = app.confirmed("other").await;
    app.sql(
        "INSERT INTO notifications (user_id, kind, data)
         SELECT u.id, 0, jsonb_build_object('n', g) FROM users u, generate_series(1, 35) g
         WHERE u.username = 'reader';
         INSERT INTO notifications (user_id, kind) SELECT id, 1 FROM users WHERE username = 'other';",
    )
    .await;

    assert_eq!(
        app.call(TestRequest::get("/notifications")).await.status,
        StatusCode::UNAUTHORIZED
    );

    let count = app
        .call(TestRequest::get("/notifications/unread-count").cookie(&reader))
        .await;
    assert_eq!(count.json["count"], 35);

    // Newest first, 30 per page, then the remaining 5.
    let page1 = app
        .call(TestRequest::get("/notifications").cookie(&reader))
        .await;
    let items = page1.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 30);
    assert_eq!(items[0]["data"]["n"], 35);
    assert_eq!(items[0]["kind"], "comment_reply");
    let next = page1.json["next"].as_i64().unwrap();
    let page2 = app
        .call(TestRequest::get(&format!("/notifications?before={next}")).cookie(&reader))
        .await;
    assert_eq!(page2.json["items"].as_array().unwrap().len(), 5);
    assert_eq!(page2.json["next"], json!(null));

    // Mark two read, then one unread again.
    let ids: Vec<i64> = items[..2]
        .iter()
        .map(|n| n["id"].as_i64().unwrap())
        .collect();
    let res = app
        .call(
            TestRequest::post("/notifications/read")
                .json(json!({ "ids": ids }))
                .cookie(&reader),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    app.call(
        TestRequest::post("/notifications/read")
            .json(json!({ "ids": [ids[0]], "read": false }))
            .cookie(&reader),
    )
    .await;
    let count = app
        .call(TestRequest::get("/notifications/unread-count").cookie(&reader))
        .await;
    assert_eq!(count.json["count"], 34);

    // Someone else's ids are untouched, and "all" only covers your own inbox.
    let res = app
        .call(
            TestRequest::post("/notifications/read")
                .json(json!({ "ids": [ids[0]] }))
                .cookie(&other),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    app.call(
        TestRequest::post("/notifications/read")
            .json(json!({ "all": true }))
            .cookie(&other),
    )
    .await;
    let count = app
        .call(TestRequest::get("/notifications/unread-count").cookie(&reader))
        .await;
    assert_eq!(count.json["count"], 34);
    let count = app
        .call(TestRequest::get("/notifications/unread-count").cookie(&other))
        .await;
    assert_eq!(count.json["count"], 0);

    let res = app
        .call(
            TestRequest::post("/notifications/read")
                .json(json!({}))
                .cookie(&reader),
        )
        .await;
    assert_eq!(res.status, StatusCode::BAD_REQUEST);

    app.cleanup().await;
}
