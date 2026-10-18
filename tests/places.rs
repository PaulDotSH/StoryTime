mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::json;
use storytime_backend::places::{EDIT_PLACE, MANAGE_TAGS};

fn new_place(slug: &str) -> TestRequest {
    TestRequest::post("/places").json(json!({
        "slug": slug, "description": "Ghost stories told by lighthouse keepers.", "rules": "Be kind."
    }))
}

#[tokio::test(flavor = "multi_thread")]
async fn browse_and_create_places() {
    let app = TestApp::new().await;

    let list = app.call(TestRequest::get("/places")).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json.as_array().unwrap().len(), 5);

    let fantasy = app.call(TestRequest::get("/places/fantasy")).await;
    assert_eq!(fantasy.status, StatusCode::OK);
    assert_eq!(fantasy.json["owner"], "storytime");
    assert_eq!(fantasy.json["my_perms"], 0);
    assert_eq!(fantasy.json["open_stories"], 0);
    assert_eq!(
        app.call(TestRequest::get("/places/nope")).await.status,
        StatusCode::NOT_FOUND
    );

    // Unconfirmed accounts can't create; confirmed ones need karma.
    let unconfirmed = app.register("newbie").await;
    let res = app.call(new_place("keepers").cookie(&unconfirmed)).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);

    let writer = app.confirmed("writer").await;
    let res = app.call(new_place("keepers").cookie(&writer)).await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    assert!(res.json["error"].as_str().unwrap().contains("karma"));

    app.sql("UPDATE users SET karma = 10000 WHERE username = 'writer'")
        .await;
    let res = app.call(new_place("keepers").cookie(&writer)).await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    assert_eq!(res.json["slug"], "keepers");
    assert_eq!(
        app.call(new_place("Keepers").cookie(&writer)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(new_place("no spaces").cookie(&writer))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let mine = app
        .call(TestRequest::get("/places/keepers").cookie(&writer))
        .await;
    assert_eq!(mine.json["owner"], "writer");
    assert_eq!(mine.json["my_perms"], storytime_backend::places::ALL);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn permissions_edit_and_tags() {
    let app = TestApp::new().await;
    let owner = app.confirmed("owner").await;
    let editor = app.confirmed("editor").await;
    let tagger = app.confirmed("tagger").await;
    let stranger = app.confirmed("stranger").await;
    let admin = app.confirmed("admin").await;
    app.sql(
        "UPDATE users SET karma = 10000 WHERE username = 'owner';
         UPDATE users SET role = 3 WHERE username = 'admin';",
    )
    .await;
    assert_eq!(
        app.call(new_place("keepers").cookie(&owner)).await.status,
        StatusCode::CREATED
    );
    app.sql(&format!(
        "INSERT INTO place_moderators (place_id, user_id, perms)
         SELECT p.id, u.id, CASE u.username WHEN 'editor' THEN {EDIT_PLACE} ELSE {MANAGE_TAGS} END
         FROM places p, users u WHERE p.slug = 'keepers' AND u.username IN ('editor', 'tagger');"
    ))
    .await;

    let edit =
        |desc: &str| TestRequest::patch("/places/keepers").json(json!({ "description": desc }));
    assert_eq!(
        app.call(edit("x").cookie(&stranger)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(edit("x").cookie(&tagger)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(edit("By the owner").cookie(&owner)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(edit("By a moderator").cookie(&editor))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(edit("By an admin").cookie(&admin)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(
            TestRequest::patch("/places/keepers")
                .json(json!({}))
                .cookie(&owner)
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    let res = app
        .call(
            TestRequest::patch("/places/keepers")
                .json(json!({ "require_approval": true }))
                .cookie(&owner),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    let place = app.call(TestRequest::get("/places/keepers")).await;
    assert_eq!(place.json["description"], "By an admin");
    assert_eq!(place.json["require_approval"], true);
    assert_eq!(place.json["moderators"], json!(["editor", "tagger"]));

    // Tags: owner and tag moderators only; unique per place, case-insensitively.
    let tag = |name: &str| TestRequest::post("/places/keepers/tags").json(json!({ "name": name }));
    let res = app.call(tag("Slow burn").cookie(&owner)).await;
    assert_eq!(res.status, StatusCode::CREATED);
    let tag_id = res.json["id"].as_i64().unwrap();
    assert_eq!(
        app.call(tag("slow BURN").cookie(&tagger)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(tag("folklore").cookie(&tagger)).await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        app.call(tag("nope").cookie(&editor)).await.status,
        StatusCode::FORBIDDEN
    );
    // The same name is fine in another place.
    assert_eq!(
        app.call(
            TestRequest::post("/places/fantasy/tags")
                .json(json!({ "name": "slow burn" }))
                .cookie(&admin)
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let place = app.call(TestRequest::get("/places/keepers")).await;
    assert_eq!(place.json["tags"].as_array().unwrap().len(), 2);

    // A tag can only be deleted through its own place.
    let res = app
        .call(TestRequest::delete(&format!("/places/fantasy/tags/{tag_id}")).cookie(&admin))
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let res = app
        .call(TestRequest::delete(&format!("/places/keepers/tags/{tag_id}")).cookie(&tagger))
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transfer_ownership() {
    let app = TestApp::new().await;
    let owner = app.confirmed("owner").await;
    let heir = app.confirmed("heir").await;
    app.register("unconfirmed_user").await;
    app.sql("UPDATE users SET karma = 10000 WHERE username = 'owner'")
        .await;
    assert_eq!(
        app.call(new_place("keepers").cookie(&owner)).await.status,
        StatusCode::CREATED
    );
    // The heir is already a moderator; that row becomes redundant after the transfer.
    app.sql(&format!(
        "INSERT INTO place_moderators (place_id, user_id, perms)
         SELECT p.id, u.id, {MANAGE_TAGS} FROM places p, users u WHERE p.slug = 'keepers' AND u.username = 'heir';"
    ))
    .await;

    let to =
        |who: &str| TestRequest::post("/places/keepers/transfer").json(json!({ "new_owner": who }));
    assert_eq!(
        app.call(to("heir").cookie(&heir)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(to("ghost").cookie(&owner)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(to("unconfirmed_user").cookie(&owner)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(to("HEIR").cookie(&owner)).await.status,
        StatusCode::NO_CONTENT
    );

    let place = app
        .call(TestRequest::get("/places/keepers").cookie(&heir))
        .await;
    assert_eq!(place.json["owner"], "heir");
    assert_eq!(place.json["moderators"], json!([]));
    assert_eq!(place.json["my_perms"], storytime_backend::places::ALL);
    let res = app
        .call(
            TestRequest::patch("/places/keepers")
                .json(json!({ "rules": "New rules" }))
                .cookie(&owner),
        )
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);

    // The new owner is notified.
    let inbox = app
        .call(TestRequest::get("/notifications").cookie(&heir))
        .await;
    assert_eq!(inbox.json["items"][0]["kind"], "place_transferred");
    assert_eq!(
        inbox.json["items"][0]["data"],
        json!({ "place": "keepers", "from": "owner" })
    );

    app.cleanup().await;
}
