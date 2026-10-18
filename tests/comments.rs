mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::{Value, json};
use storytime_backend::places::REMOVE_CONTENT;

fn comment(snippet: &str, body: &str, parent: Option<&str>) -> TestRequest {
    TestRequest::post(&format!("/snippets/{snippet}/comments"))
        .json(json!({ "body": body, "parent_id": parent }))
}

async fn post(app: &TestApp, req: TestRequest) -> String {
    let res = app.call(req).await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    res.json["id"].as_str().unwrap().to_owned()
}

async fn inbox(app: &TestApp, cookie: &str) -> Vec<Value> {
    let res = app
        .call(TestRequest::get("/notifications").cookie(cookie))
        .await;
    res.json["items"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_votes_notifications_and_moderation() {
    let app = TestApp::new().await;
    let [ann, ben, cat, dan, modr] = [
        app.confirmed("ann").await,
        app.confirmed("ben").await,
        app.confirmed("cat").await,
        app.confirmed("dan").await,
        app.confirmed("modr").await,
    ];
    let lurker = app.register("lurker").await;
    app.sql(&format!(
        "INSERT INTO place_moderators (place_id, user_id, perms)
         SELECT p.id, u.id, {REMOVE_CONTENT} FROM places p, users u
         WHERE p.slug = 'fantasy' AND u.username = 'modr';"
    ))
    .await;

    let res = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": "fantasy", "title": "Salt", "body": "The river noticed." }))
                .cookie(&ann),
        )
        .await;
    let story_id = res.json["id"].as_str().unwrap().to_owned();
    let story = app
        .call(TestRequest::get(&format!("/stories/{story_id}")))
        .await;
    let opening = story.json["canon"][0]["id"].as_str().unwrap().to_owned();
    let list = |query: &str| TestRequest::get(&format!("/snippets/{opening}/comments{query}"));

    assert_eq!(app.call(list("")).await.json["items"], json!([]));
    assert_eq!(
        app.call(comment(&opening, "Hi", None).cookie(&lurker))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(comment(&opening, "", None).cookie(&ben))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // A top-level comment notifies the part's author; your own comment doesn't notify you.
    let ben_c = post(
        &app,
        comment(&opening, "Love the river spirit.", None).cookie(&ben),
    )
    .await;
    let ann_c = post(
        &app,
        comment(&opening, "Thanks for reading!", None).cookie(&ann),
    )
    .await;
    let n = inbox(&app, &ann).await;
    assert_eq!(n.len(), 1);
    assert_eq!(n[0]["kind"], "snippet_comment");
    assert_eq!(n[0]["data"]["by"], "ben");
    assert_eq!(n[0]["data"]["excerpt"], "Love the river spirit.");
    assert_eq!(n[0]["data"]["story"], story_id.as_str());

    // A reply notifies the parent's author. Replies must stay on the same part.
    let cat_r = post(
        &app,
        comment(&opening, "Agreed!", Some(&ben_c)).cookie(&cat),
    )
    .await;
    let n = inbox(&app, &ben).await;
    assert_eq!(n[0]["kind"], "comment_reply");
    assert_eq!(n[0]["data"]["comment"], cat_r.as_str());
    let story2 = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": "fantasy", "title": "Other", "body": "Elsewhere." }))
                .cookie(&ann),
        )
        .await;
    let other = app
        .call(TestRequest::get(&format!(
            "/stories/{}",
            story2.json["id"].as_str().unwrap()
        )))
        .await;
    let other_opening = other.json["canon"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        app.call(comment(&other_opening, "Wrong thread", Some(&ben_c)).cookie(&cat))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Votes: change of mind, no self-votes; karma follows.
    let vote = |id: &str, v: i32| {
        TestRequest::put(&format!("/comments/{id}/vote")).json(json!({ "value": v }))
    };
    assert_eq!(
        app.call(vote(&ben_c, 1).cookie(&ann)).await.json["score"],
        1
    );
    assert_eq!(
        app.call(vote(&ben_c, 1).cookie(&dan)).await.json["score"],
        2
    );
    assert_eq!(
        app.call(vote(&ben_c, -1).cookie(&dan)).await.json["score"],
        0
    );
    assert_eq!(
        app.call(vote(&ben_c, 1).cookie(&dan)).await.json["score"],
        2
    );
    assert_eq!(
        app.call(vote(&ben_c, 1).cookie(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    let res = app
        .call(TestRequest::delete(&format!("/comments/{ann_c}/vote")).cookie(&dan))
        .await;
    assert_eq!(res.json, json!({ "score": 0, "my_vote": null }));
    assert_eq!(
        app.call(TestRequest::get("/users/ben")).await.json["karma"],
        2
    );

    // Listing: best first, reply counts, the viewer's votes, cursor pagination.
    let page = app.call(list("").cookie(&dan)).await;
    let items = page.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["author"], "ben");
    assert_eq!(items[0]["replies"], 1);
    assert_eq!(items[0]["my_vote"], 1);
    assert_eq!(items[1]["replies"], 0);
    let p1 = app.call(list("?limit=1")).await;
    let next = p1.json["next"].as_str().unwrap();
    let p2 = app.call(list(&format!("?limit=1&cursor={next}"))).await;
    assert_eq!(p2.json["items"][0]["author"], "ann");
    assert_eq!(p2.json["next"], json!(null));
    let replies = app.call(list(&format!("?parent={ben_c}"))).await;
    assert_eq!(replies.json["items"][0]["body"], "Agreed!");

    // Editing: authors only.
    let edit = |id: &str| {
        TestRequest::patch(&format!("/comments/{id}")).json(json!({ "body": "Edited." }))
    };
    assert_eq!(
        app.call(edit(&cat_r).cookie(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(edit(&cat_r).cookie(&cat)).await.status,
        StatusCode::NO_CONTENT
    );
    let replies = app.call(list(&format!("?parent={ben_c}"))).await;
    assert_eq!(replies.json["items"][0]["body"], "Edited.");
    assert!(replies.json["items"][0]["edited_at"].is_string());

    // Deleting: author or a moderator with remove-content; the comment stays as a placeholder.
    let del = |id: &str| TestRequest::delete(&format!("/comments/{id}"));
    assert_eq!(
        app.call(del(&ben_c).cookie(&dan)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(del(&ben_c).cookie(&modr)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(del(&ann_c).cookie(&ann)).await.status,
        StatusCode::NO_CONTENT
    );
    let page = app.call(list("")).await;
    let gone = &page.json["items"][0];
    assert_eq!(gone["deleted"], true);
    assert_eq!(gone["author"], json!(null));
    assert_eq!(gone["body"], json!(null));
    assert_eq!(gone["replies"], 1);
    assert_eq!(
        app.call(comment(&opening, "Reply", Some(&ben_c)).cookie(&cat))
            .await
            .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(vote(&ben_c, -1).cookie(&cat)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(edit(&ben_c).cookie(&ben)).await.status,
        StatusCode::CONFLICT
    );

    // Counters on the part, the story view and the feed card (deleted comments still count).
    let story = app
        .call(TestRequest::get(&format!("/stories/{story_id}")))
        .await;
    assert_eq!(story.json["comments"], 3);
    assert_eq!(story.json["canon"][0]["comments"], 3);
    let feed = app
        .call(TestRequest::get("/places/fantasy/stories?sort=new"))
        .await;
    let card = feed.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["title"] == "Salt")
        .unwrap()
        .clone();
    assert_eq!(card["comments"], 3);

    // Removed stories take their threads with them.
    app.sql(&format!(
        "UPDATE stories SET status = 3 WHERE id = '{story_id}'"
    ))
    .await;
    assert_eq!(app.call(list("")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        app.call(comment(&opening, "Hello?", None).cookie(&dan))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    app.cleanup().await;
}
