//! Running a place: moderators, bans, the approval queue, removals and site admin tools.

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::{Value, json};
use storytime_backend::places::{APPROVE_POSTS, BAN_USERS, MANAGE_TAGS, REMOVE_CONTENT};
use storytime_backend::worker;

async fn new_story(app: &TestApp, cookie: &str, place: &str, title: &str) -> (StatusCode, Value) {
    let res = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": place, "title": title, "body": "Once upon a time." }))
                .cookie(cookie),
        )
        .await;
    (res.status, res.json)
}

async fn story(app: &TestApp, id: &str, cookie: Option<&str>) -> (StatusCode, Value) {
    let mut req = TestRequest::get(&format!("/stories/{id}"));
    if let Some(c) = cookie {
        req = req.cookie(c);
    }
    let res = app.call(req).await;
    (res.status, res.json)
}

fn tip(story: &Value) -> String {
    story["canon"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn cont(id: &str, tip: &str, body: &str) -> TestRequest {
    TestRequest::post(&format!("/stories/{id}/continue"))
        .json(json!({ "body": body, "expected_tip": tip }))
}

async fn kinds(app: &TestApp, cookie: &str) -> Vec<Value> {
    app.call(TestRequest::get("/notifications").cookie(cookie))
        .await
        .json["items"]
        .as_array()
        .unwrap()
        .clone()
}

async fn close_rounds(app: &TestApp) {
    app.sql("UPDATE stories SET next_canon_at = now() - interval '1 second' WHERE status = 0")
        .await;
    let mut conn = app.state.db.get().await.unwrap();
    worker::close_due_rounds(&mut conn, 3600).await.unwrap();
}

/// `owner` gets a place called `keepers`.
async fn keepers(app: &TestApp, owner: &str) {
    app.sql("UPDATE users SET karma = 10000 WHERE username = 'owner'")
        .await;
    let res = app
        .call(
            TestRequest::post("/places")
                .json(
                    json!({ "slug": "keepers", "description": "Lighthouse stories.", "rules": "" }),
                )
                .cookie(owner),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED);
}

#[tokio::test(flavor = "multi_thread")]
async fn moderators_and_bans() {
    let app = TestApp::new().await;
    let [owner, ben, cat, _dan] = [
        app.confirmed("owner").await,
        app.confirmed("ben").await,
        app.confirmed("cat").await,
        app.confirmed("dan").await,
    ];
    app.register("newbie").await;
    keepers(&app, &owner).await;

    let set_mod = |who: &str, perms: i32| {
        TestRequest::put(&format!("/places/keepers/moderators/{who}"))
            .json(json!({ "perms": perms }))
    };
    assert_eq!(
        app.call(set_mod("ben", BAN_USERS).cookie(&cat))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(set_mod("ben", 0).cookie(&owner)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(set_mod("ben", 1 << 20).cookie(&owner))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(set_mod("owner", BAN_USERS).cookie(&owner))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(set_mod("newbie", BAN_USERS).cookie(&owner))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(set_mod("ben", MANAGE_TAGS).cookie(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    // Upsert: changing permissions keeps one row.
    assert_eq!(
        app.call(set_mod("ben", MANAGE_TAGS | BAN_USERS).cookie(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(set_mod("dan", MANAGE_TAGS).cookie(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let mods = app
        .call(TestRequest::get("/places/keepers/moderators"))
        .await;
    assert_eq!(
        mods.json,
        json!([{ "username": "ben", "perms": MANAGE_TAGS | BAN_USERS }, { "username": "dan", "perms": MANAGE_TAGS }])
    );
    assert_eq!(kinds(&app, &ben).await[0]["kind"], "moderator_added");

    // Bans block writing, voting and commenting in this place only.
    let ban = |who: &str, body: Value| {
        TestRequest::put(&format!("/places/keepers/bans/{who}")).json(body)
    };
    let (_, fantasy_story) = new_story(&app, &owner, "fantasy", "Fantasy").await;
    let (_, keepers_story) = new_story(&app, &owner, "keepers", "Keepers").await;
    let ks = story(&app, keepers_story["id"].as_str().unwrap(), None)
        .await
        .1;
    assert_eq!(
        app.call(ban("cat", json!({ "reason": "spam" })).cookie(&cat))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(ban("cat", json!({ "reason": "spam" })).cookie(&ben))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        new_story(&app, &cat, "keepers", "Nope").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        new_story(&app, &cat, "fantasy", "Fine").await.0,
        StatusCode::CREATED
    );
    let ks_id = keepers_story["id"].as_str().unwrap();
    assert_eq!(
        app.call(cont(ks_id, &tip(&ks), "x").cookie(&cat))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let vote =
        TestRequest::put(&format!("/snippets/{}/vote", tip(&ks))).json(json!({ "value": 1 }));
    assert_eq!(
        app.call(vote.clone().cookie(&cat)).await.status,
        StatusCode::FORBIDDEN
    );
    let comment = TestRequest::post(&format!("/snippets/{}/comments", tip(&ks)))
        .json(json!({ "body": "hi" }));
    assert_eq!(
        app.call(comment.clone().cookie(&cat)).await.status,
        StatusCode::FORBIDDEN
    );
    let fs = story(&app, fantasy_story["id"].as_str().unwrap(), None)
        .await
        .1;
    let fvote =
        TestRequest::put(&format!("/snippets/{}/vote", tip(&fs))).json(json!({ "value": 1 }));
    assert_eq!(app.call(fvote.cookie(&cat)).await.status, StatusCode::OK);
    assert!(
        kinds(&app, &cat)
            .await
            .iter()
            .any(|n| n["kind"] == "place_banned" && n["data"]["reason"] == "spam")
    );

    // Who can be banned by whom.
    assert_eq!(
        app.call(ban("owner", json!({})).cookie(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(ban("ben", json!({})).cookie(&ben)).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(ban("dan", json!({})).cookie(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(ban("dan", json!({ "until": "2000-01-01T00:00:00Z" })).cookie(&owner))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(ban("dan", json!({ "until": "2999-01-01T00:00:00Z" })).cookie(&owner))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let mods = app
        .call(TestRequest::get("/places/keepers/moderators"))
        .await;
    assert_eq!(
        mods.json.as_array().unwrap().len(),
        1,
        "banning a moderator removes the role"
    );

    let bans = app
        .call(TestRequest::get("/places/keepers/bans").cookie(&ben))
        .await;
    assert_eq!(bans.json[0]["username"], "cat");
    assert_eq!(bans.json[0]["until"], json!(null));
    assert_eq!(bans.json[1]["until"], "2999-01-01T00:00:00Z");
    assert_eq!(
        app.call(TestRequest::get("/places/keepers/bans").cookie(&cat))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Lifting a ban.
    let unban = TestRequest::delete("/places/keepers/bans/cat");
    assert_eq!(
        app.call(unban.clone().cookie(&ben)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(unban.cookie(&ben)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.call(comment.cookie(&cat)).await.status,
        StatusCode::CREATED
    );

    // Moderators can step down; others can't remove them.
    let remove = TestRequest::delete("/places/keepers/moderators/ben");
    assert_eq!(
        app.call(remove.clone().cookie(&cat)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(remove.clone().cookie(&ben)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(remove.cookie(&owner)).await.status,
        StatusCode::NOT_FOUND
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approval_queue() {
    let app = TestApp::new().await;
    let [owner, ann, ben, cat, dan, eve] = [
        app.confirmed("owner").await,
        app.confirmed("ann").await,
        app.confirmed("ben").await,
        app.confirmed("cat").await,
        app.confirmed("dan").await,
        app.confirmed("eve").await,
    ];
    keepers(&app, &owner).await;
    app.call(
        TestRequest::patch("/places/keepers")
            .json(json!({ "require_approval": true }))
            .cookie(&owner),
    )
    .await;
    app.call(
        TestRequest::put("/places/keepers/moderators/ben")
            .json(json!({ "perms": APPROVE_POSTS }))
            .cookie(&owner),
    )
    .await;

    // A new story waits for approval: hidden from everyone but its author and approvers.
    let (status, created) = new_story(&app, &ann, "keepers", "Fog").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["pending"], true);
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(story(&app, &id, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(story(&app, &id, Some(&cat)).await.0, StatusCode::NOT_FOUND);
    let (status, s) = story(&app, &id, Some(&ann)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s["status"], "pending");
    assert_eq!(story(&app, &id, Some(&ben)).await.0, StatusCode::OK);
    let feed = app
        .call(TestRequest::get("/places/keepers/stories?sort=new"))
        .await;
    assert_eq!(feed.json["items"], json!([]));
    assert_eq!(
        app.call(cont(&id, &tip(&s), "Early").cookie(&cat))
            .await
            .status,
        StatusCode::CONFLICT
    );

    let queue = app
        .call(TestRequest::get("/places/keepers/queue").cookie(&ben))
        .await;
    assert_eq!(queue.json[0]["kind"], "story");
    assert_eq!(queue.json[0]["author"], "ann");
    assert_eq!(
        app.call(TestRequest::get("/places/keepers/queue").cookie(&cat))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Approving starts the first round now.
    let opening = queue.json[0]["snippet_id"].as_str().unwrap().to_owned();
    let approve = |s: &str| TestRequest::post(&format!("/snippets/{s}/approve"));
    assert_eq!(
        app.call(approve(&opening).cookie(&cat)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(approve(&opening).cookie(&ben)).await.status,
        StatusCode::NO_CONTENT
    );
    let s = story(&app, &id, None).await.1;
    assert_eq!(s["status"], "open");
    assert!(s["next_canon_at"].is_string());
    assert_eq!(kinds(&app, &ann).await[0]["kind"], "post_approved");
    assert_eq!(
        app.call(TestRequest::get("/places/keepers/queue").cookie(&ben))
            .await
            .json,
        json!([])
    );
    let feed = app
        .call(TestRequest::get("/places/keepers/stories?sort=new"))
        .await;
    assert_eq!(feed.json["items"].as_array().unwrap().len(), 1);

    // Continuations wait too; only approved ones compete.
    let candidates = || TestRequest::get(&format!("/stories/{id}/candidates"));
    let res = app
        .call(cont(&id, &tip(&s), "Cat's part").cookie(&cat))
        .await;
    assert_eq!(res.json["pending"], true);
    let cat1 = res.json["id"].as_str().unwrap().to_owned();
    assert_eq!(app.call(candidates()).await.json["items"], json!([]));
    assert_eq!(
        app.call(approve(&cat1).cookie(&ben)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(candidates()).await.json["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let res = app
        .call(cont(&id, &tip(&s), "Dan's part").cookie(&dan))
        .await;
    let dan1 = res.json["id"].as_str().unwrap().to_owned();
    let res = app
        .call(
            TestRequest::post(&format!("/snippets/{dan1}/reject"))
                .json(json!({ "reason": "Off topic" }))
                .cookie(&ben),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    let n = kinds(&app, &dan).await;
    assert_eq!(n[0]["kind"], "post_rejected");
    assert_eq!(n[0]["data"]["reason"], "Off topic");
    assert_eq!(
        app.call(candidates()).await.json["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Approved too late: the round closed, so it's retired instead.
    let res = app
        .call(cont(&id, &tip(&s), "Eve's part").cookie(&eve))
        .await;
    let eve1 = res.json["id"].as_str().unwrap().to_owned();
    close_rounds(&app).await;
    assert_eq!(
        app.call(approve(&eve1).cookie(&ben)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(TestRequest::get("/places/keepers/queue").cookie(&ben))
            .await
            .json,
        json!([])
    );
    assert_eq!(tip(&story(&app, &id, None).await.1), cat1);

    // Rejecting an opening removes the story.
    let (_, created) = new_story(&app, &ann, "keepers", "Rejected").await;
    let rejected = created["id"].as_str().unwrap().to_owned();
    let opening = tip(&story(&app, &rejected, Some(&ann)).await.1);
    app.call(TestRequest::post(&format!("/snippets/{opening}/reject")).cookie(&ben))
        .await;
    assert_eq!(
        story(&app, &rejected, Some(&ann)).await.0,
        StatusCode::NOT_FOUND
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_parts_and_stories() {
    let app = TestApp::new().await;
    let [ann, ben, cat, dan, eve, modr] = [
        app.confirmed("ann").await,
        app.confirmed("ben").await,
        app.confirmed("cat").await,
        app.confirmed("dan").await,
        app.confirmed("eve").await,
        app.confirmed("modr").await,
    ];
    app.sql(&format!(
        "INSERT INTO place_moderators (place_id, user_id, perms)
         SELECT p.id, u.id, {REMOVE_CONTENT} FROM places p, users u WHERE p.slug = 'fantasy' AND u.username = 'modr';"
    ))
    .await;
    let (_, created) = new_story(&app, &ann, "fantasy", "Removable").await;
    let id = created["id"].as_str().unwrap().to_owned();
    let s = story(&app, &id, None).await.1;
    let opening = tip(&s);
    let ben1 = app
        .call(cont(&id, &opening, "Ben's canon part").cookie(&ben))
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_owned();
    close_rounds(&app).await;
    let cat2 = app
        .call(cont(&id, &ben1, "Cat's part").cookie(&cat))
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let eve2 = app
        .call(cont(&id, &ben1, "Eve's part").cookie(&eve))
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let del = |snippet: &str| TestRequest::delete(&format!("/snippets/{snippet}"));
    // Authors withdraw their own candidates; others need the permission.
    assert_eq!(
        app.call(del(&cat2).cookie(&cat)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(del(&ben1).cookie(&dan)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(del(&ben1).cookie(&ben)).await.status,
        StatusCode::CONFLICT
    );

    // A moderator redacts a canon part; the story keeps its shape.
    let res = app
        .call(TestRequest::delete(&format!("/snippets/{ben1}?reason=spam")).cookie(&modr))
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);
    let s = story(&app, &id, None).await.1;
    assert_eq!(s["canon"].as_array().unwrap().len(), 2);
    assert_eq!(s["canon"][1]["removed"], true);
    assert_eq!(s["canon"][1]["body"], "[removed by a moderator]");
    assert_eq!(s["canon"][0]["removed"], false);
    let n = kinds(&app, &ben).await;
    assert_eq!(n[0]["kind"], "content_removed");
    assert_eq!(n[0]["data"]["reason"], "spam");
    let vote = TestRequest::put(&format!("/snippets/{ben1}/vote")).json(json!({ "value": 1 }));
    assert_eq!(
        app.call(vote.cookie(&dan)).await.status,
        StatusCode::NOT_FOUND
    );

    // ...removes a candidate from the round.
    assert_eq!(
        app.call(del(&eve2).cookie(&modr)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(story(&app, &id, None).await.1["candidates"], 0);

    // Stories: the author only while it's just the opening; moderators any time.
    let del_story = |sid: &str| TestRequest::delete(&format!("/stories/{sid}"));
    assert_eq!(
        app.call(del_story(&id).cookie(&ann)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(del_story(&id).cookie(&dan)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(del(&opening).cookie(&modr)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(story(&app, &id, None).await.0, StatusCode::NOT_FOUND);
    assert!(
        kinds(&app, &ann)
            .await
            .iter()
            .any(|n| n["kind"] == "content_removed")
    );

    let (_, fresh) = new_story(&app, &ann, "fantasy", "Second thoughts").await;
    let fresh = fresh["id"].as_str().unwrap();
    assert_eq!(
        app.call(del_story(fresh).cookie(&ann)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(story(&app, fresh, None).await.0, StatusCode::NOT_FOUND);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn site_admin_tools() {
    let app = TestApp::new().await;
    let root = app.confirmed("root").await;
    let dan = app.confirmed("dan").await;
    let cat = app.confirmed("cat").await;
    app.sql("UPDATE users SET role = 3 WHERE username = 'root'")
        .await;

    let ban = TestRequest::put("/admin/users/dan/ban").json(json!({}));
    assert_eq!(
        app.call(ban.clone().cookie(&cat)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(ban.cookie(&root)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        new_story(&app, &dan, "fantasy", "Banned").await.0,
        StatusCode::FORBIDDEN
    );
    // Banned accounts can still sign in and read.
    assert_eq!(
        app.call(TestRequest::get("/me").cookie(&dan)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        app.call(TestRequest::delete("/admin/users/dan/ban").cookie(&root))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        new_story(&app, &dan, "fantasy", "Back").await.0,
        StatusCode::CREATED
    );

    let role = |who: &str, r: &str| {
        TestRequest::put(&format!("/admin/users/{who}/role")).json(json!({ "role": r }))
    };
    assert_eq!(
        app.call(role("root", "user").cookie(&root)).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(role("cat", "admin").cookie(&root)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(
            TestRequest::put("/admin/users/cat/ban")
                .json(json!({}))
                .cookie(&root)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    // Admins hold every permission in every place.
    let res = app
        .call(
            TestRequest::patch("/places/fantasy")
                .json(json!({ "description": "Edited by an admin" }))
                .cookie(&cat),
        )
        .await;
    assert_eq!(res.status, StatusCode::NO_CONTENT);

    let pp = |delta: i32| {
        TestRequest::post("/admin/users/dan/plot-points")
            .json(json!({ "delta": delta, "note": "contest prize" }))
    };
    assert_eq!(
        app.call(pp(600).cookie(&root)).await.json,
        json!({ "plot_points": 600 })
    );
    assert_eq!(
        app.call(pp(-700).cookie(&root)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(pp(0).cookie(&root)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let buy = app
        .call(TestRequest::post("/shop/badges/2/buy").cookie(&dan))
        .await;
    assert_eq!(buy.json, json!({ "plot_points": 100 }));

    app.cleanup().await;
}
