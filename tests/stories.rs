//! The core loop: stories, continuations, votes, rounds closing (with a faked clock), feeds.

mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest};
use serde_json::{Value, json};
use storytime_backend::worker::{self, ClosedRound};

async fn new_story(app: &TestApp, cookie: &str, place: &str, title: &str, tags: &[&str]) -> String {
    let res = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": place, "title": title, "body": format!("{title}: once upon a time."), "tags": tags }))
                .cookie(cookie),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    res.json["id"].as_str().unwrap().to_owned()
}

async fn story(app: &TestApp, id: &str) -> Value {
    let res = app.call(TestRequest::get(&format!("/stories/{id}"))).await;
    assert_eq!(res.status, StatusCode::OK, "{:?}", res.json);
    res.json
}

fn tip(story: &Value) -> String {
    story["canon"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn cont(id: &str, tip: &str, body: &str, is_final: bool) -> TestRequest {
    TestRequest::post(&format!("/stories/{id}/continue"))
        .json(json!({ "body": body, "is_final": is_final, "expected_tip": tip }))
}

fn vote(snippet: &str, value: i32) -> TestRequest {
    TestRequest::put(&format!("/snippets/{snippet}/vote")).json(json!({ "value": value }))
}

/// Fakes the clock: every open round is due now, then the worker closes them.
async fn close_rounds(app: &TestApp) -> Vec<ClosedRound> {
    app.sql("UPDATE stories SET next_canon_at = now() - interval '1 second' WHERE status = 0")
        .await;
    let mut conn = app.state.db.get().await.unwrap();
    worker::close_due_rounds(&mut conn, 24 * 3600)
        .await
        .unwrap()
}

async fn kinds(app: &TestApp, cookie: &str) -> Vec<String> {
    let res = app
        .call(TestRequest::get("/notifications").cookie(cookie))
        .await;
    res.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_story_played_to_its_ending() {
    let app = TestApp::new().await;
    let [ann, ben, cat, dan, eve] = [
        app.confirmed("ann").await,
        app.confirmed("ben").await,
        app.confirmed("cat").await,
        app.confirmed("dan").await,
        app.confirmed("eve").await,
    ];
    let lurker = app.register("lurker").await;
    app.sql("INSERT INTO tags (place_id, name) SELECT id, 'Folklore' FROM places WHERE slug = 'fantasy'").await;

    // Creating: validation, unconfirmed accounts, unknown tags.
    let bad = |body: Value| TestRequest::post("/stories").json(body).cookie(&ann);
    assert_eq!(
        app.call(bad(json!({ "place": "fantasy", "title": "", "body": "x" })))
            .await
            .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(bad(
            json!({ "place": "nowhere", "title": "T", "body": "x" })
        ))
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.call(bad(
            json!({ "place": "fantasy", "title": "T", "body": "x", "tags": ["nope"] })
        ))
        .await
        .status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let res = app
        .call(
            TestRequest::post("/stories")
                .json(json!({ "place": "fantasy", "title": "T", "body": "x" }))
                .cookie(&lurker),
        )
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);

    let id = new_story(&app, &ann, "fantasy", "The lighthouse", &["folklore"]).await;
    let s = story(&app, &id).await;
    assert_eq!(s["status"], "open");
    assert_eq!(s["canon"].as_array().unwrap().len(), 1);
    assert_eq!(s["round_part"], 2);
    assert_eq!(s["tags"], json!(["Folklore"]));
    assert_eq!(s["author"], "ann");
    let opening = tip(&s);

    // Round 1: two continuations. Endings aren't allowed this early, so is_final is ignored.
    let res = app
        .call(cont(&id, &opening, "Ben's part.", true).cookie(&ben))
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    assert_eq!(res.json["depth"], 1);
    assert_eq!(res.json["is_final"], false);
    let ben1 = res.json["id"].as_str().unwrap().to_owned();
    assert_eq!(
        app.call(cont(&id, &opening, "Again.", false).cookie(&ben))
            .await
            .status,
        StatusCode::CONFLICT
    );
    let stale = app
        .call(cont(&id, "00000000-0000-7000-8000-000000000000", "Stale.", false).cookie(&cat))
        .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    let res = app
        .call(cont(&id, &opening, "Cat's part.", false).cookie(&cat))
        .await;
    let cat1 = res.json["id"].as_str().unwrap().to_owned();

    // Votes: change of mind, no self-votes, unconfirmed can't vote.
    assert_eq!(app.call(vote(&cat1, 1).cookie(&dan)).await.json["score"], 1);
    assert_eq!(app.call(vote(&ben1, 1).cookie(&eve)).await.json["score"], 1);
    let res = app.call(vote(&ben1, -1).cookie(&eve)).await;
    assert_eq!(res.json, json!({ "score": -1, "my_vote": -1 }));
    assert_eq!(
        app.call(vote(&ben1, 1).cookie(&ben)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(vote(&ben1, 1).cookie(&lurker)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(vote(&ben1, 5).cookie(&dan)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let cands = app
        .call(TestRequest::get(&format!("/stories/{id}/candidates")).cookie(&eve))
        .await;
    let items = cands.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["author"], "cat");
    assert_eq!(items[1]["my_vote"], -1);
    assert_eq!(story(&app, &id).await["candidates"], 2);

    // The opening is editable until the first round closes.
    let edit = |snippet: &str, cookie: &str| {
        TestRequest::patch(&format!("/snippets/{snippet}"))
            .json(json!({ "body": "Edited." }))
            .cookie(cookie)
    };
    assert_eq!(
        app.call(edit(&opening, &ann)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.call(edit(&ben1, &cat)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(edit(&ben1, &ben)).await.status,
        StatusCode::NO_CONTENT
    );

    // Round 1 closes: cat wins.
    let closed = close_rounds(&app).await;
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].status, 0);
    assert_eq!(closed[0].snippet_id.unwrap().to_string(), cat1);
    let s = story(&app, &id).await;
    assert_eq!(tip(&s), cat1);
    assert!(s["canon"][0]["edited_at"].is_string());
    assert_eq!(s["round_part"], 3);
    assert_eq!(s["candidates"], 0);
    assert_eq!(s["score"], 1);
    assert_eq!(kinds(&app, &cat).await, vec!["snippet_canon"]);

    // Canon and closed-round parts are frozen; losing candidates can't be voted on any more.
    assert_eq!(
        app.call(edit(&cat1, &cat)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(edit(&ben1, &ben)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(edit(&opening, &ann)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(vote(&ben1, 1).cookie(&dan)).await.status,
        StatusCode::CONFLICT
    );
    // Canon parts stay votable, and their votes count toward the story score.
    app.call(vote(&cat1, 1).cookie(&eve)).await;
    assert_eq!(story(&app, &id).await["score"], 2);

    // Round 2: ben proposes an ending and wins.
    let res = app
        .call(cont(&id, &cat1, "The end.", true).cookie(&ben))
        .await;
    assert_eq!(res.json["is_final"], true);
    let ben2 = res.json["id"].as_str().unwrap().to_owned();
    let res = app
        .call(cont(&id, &cat1, "Not yet.", false).cookie(&dan))
        .await;
    let dan2 = res.json["id"].as_str().unwrap().to_owned();
    // Withdrawing a candidate removes it from the round.
    assert_eq!(
        app.call(TestRequest::delete(&format!("/snippets/{dan2}")).cookie(&ben))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(TestRequest::delete(&format!("/snippets/{dan2}")).cookie(&dan))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(story(&app, &id).await["candidates"], 1);

    let closed = close_rounds(&app).await;
    assert_eq!(closed[0].status, 1);
    let s = story(&app, &id).await;
    assert_eq!(s["status"], "finished");
    assert_eq!(s["next_canon_at"], json!(null));
    assert_eq!(s["round_part"], json!(null));
    assert_eq!(tip(&s), ben2);
    for who in [&ann, &cat, &ben] {
        assert!(
            kinds(&app, who)
                .await
                .contains(&"story_finished".to_owned())
        );
    }
    assert!(
        !kinds(&app, &dan)
            .await
            .contains(&"story_finished".to_owned())
    );
    assert_eq!(
        app.call(cont(&id, &ben2, "More?", false).cookie(&dan))
            .await
            .status,
        StatusCode::CONFLICT
    );

    // Karma follows votes on everything a user wrote.
    let profile = app.call(TestRequest::get("/users/cat")).await;
    assert_eq!(profile.json["karma"], 2);
    let profile = app.call(TestRequest::get("/users/ben")).await;
    assert_eq!(profile.json["karma"], -1);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_rounds_end_stories() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;

    let short = new_story(&app, &ann, "fantasy", "Nobody came", &[]).await;
    let long = new_story(&app, &ann, "scifi", "Three parts", &[]).await;
    for round in 0..2 {
        let s = story(&app, &long).await;
        let res = app
            .call(cont(&long, &tip(&s), &format!("Part {}", round + 2), false).cookie(&ben))
            .await;
        assert_eq!(res.status, StatusCode::CREATED);
        // Only the long story has a candidate; the short one ends at the first empty round.
        close_rounds(&app).await;
    }
    assert_eq!(story(&app, &short).await["status"], "abandoned");
    assert_eq!(story(&app, &long).await["status"], "open");

    // An empty round after the minimum length finishes the story.
    let closed = close_rounds(&app).await;
    assert_eq!(closed[0].status, 1);
    assert_eq!(closed[0].snippet_id, None);
    assert_eq!(story(&app, &long).await["status"], "finished");

    // Abandoned stories leave the feeds.
    let feed = app.call(TestRequest::get("/feed?sort=new")).await;
    let titles: Vec<&str> = feed.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, vec!["Three parts"]);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn last_part_is_always_an_ending_and_ties_go_to_the_earliest() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;
    let cat = app.confirmed("cat").await;

    let id = new_story(&app, &ann, "fantasy", "Tied", &[]).await;
    let opening = tip(&story(&app, &id).await);
    let first = app
        .call(cont(&id, &opening, "First.", false).cookie(&ben))
        .await;
    app.call(cont(&id, &opening, "Second.", false).cookie(&cat))
        .await;
    let closed = close_rounds(&app).await;
    assert_eq!(
        closed[0].snippet_id.unwrap().to_string(),
        first.json["id"].as_str().unwrap()
    );

    // Jump to the second-to-last part: the next continuation is forced to be the ending.
    app.sql(&format!(
        "UPDATE stories SET canon_depth = 7 WHERE id = '{id}'"
    ))
    .await;
    let s = story(&app, &id).await;
    let res = app
        .call(cont(&id, &tip(&s), "Forced ending.", false).cookie(&cat))
        .await;
    assert_eq!(
        res.json,
        json!({ "id": res.json["id"], "depth": 8, "is_final": true, "pending": false })
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_workers_close_each_round_once() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;
    for i in 0..12 {
        let id = new_story(&app, &ann, "fantasy", &format!("Story {i}"), &[]).await;
        let opening = tip(&story(&app, &id).await);
        app.call(cont(&id, &opening, "Next.", false).cookie(&ben))
            .await;
    }
    app.sql("UPDATE stories SET next_canon_at = now() - interval '1 second'")
        .await;

    let run = || {
        let pool = app.state.db.clone();
        async move {
            let mut conn = pool.get().await.unwrap();
            worker::close_due_rounds(&mut conn, 3600).await.unwrap()
        }
    };
    let (a, b, c) = tokio::join!(run(), run(), run());
    let mut all: Vec<_> = a
        .into_iter()
        .chain(b)
        .chain(c)
        .map(|r| r.story_id)
        .collect();
    assert_eq!(all.len(), 12);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 12);

    let feed = app.call(TestRequest::get("/feed?sort=new&limit=50")).await;
    for card in feed.json["items"].as_array().unwrap() {
        assert_eq!(card["parts"], 2, "{card}");
    }

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn feeds_sort_filter_and_paginate() {
    let app = TestApp::new().await;
    let ann = app.confirmed("ann").await;
    let ben = app.confirmed("ben").await;
    app.sql("INSERT INTO tags (place_id, name) SELECT id, 'folklore' FROM places WHERE slug = 'fantasy'").await;

    let a = new_story(&app, &ann, "fantasy", "Alpha", &[]).await;
    let b = new_story(&app, &ann, "fantasy", "Bravo", &["folklore"]).await;
    let c = new_story(&app, &ann, "fantasy", "Charlie", &[]).await;
    let _d = new_story(&app, &ann, "scifi", "Delta", &[]).await;
    let titles = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["title"].as_str().unwrap().to_owned())
            .collect()
    };

    // New: newest first, globally and per place, with a working cursor.
    let page = app.call(TestRequest::get("/feed?sort=new")).await;
    assert_eq!(titles(&page.json), ["Delta", "Charlie", "Bravo", "Alpha"]);
    let p1 = app
        .call(TestRequest::get("/places/fantasy/stories?sort=new&limit=2"))
        .await;
    assert_eq!(titles(&p1.json), ["Charlie", "Bravo"]);
    let next = p1.json["next"].as_str().unwrap();
    let p2 = app
        .call(TestRequest::get(&format!(
            "/places/fantasy/stories?sort=new&limit=2&cursor={next}"
        )))
        .await;
    assert_eq!(titles(&p2.json), ["Alpha"]);
    assert_eq!(p2.json["next"], json!(null));

    // Cards carry the excerpt, candidate count and tags.
    let bravo_tip = tip(&story(&app, &b).await);
    app.call(cont(&b, &bravo_tip, "A continuation.", false).cookie(&ben))
        .await;
    let tagged = app
        .call(TestRequest::get("/places/fantasy/stories?tag=FOLKLORE"))
        .await;
    assert_eq!(titles(&tagged.json), ["Bravo"]);
    let card = &tagged.json["items"][0];
    assert_eq!(card["excerpt"], "Bravo: once upon a time.");
    assert_eq!(card["candidates"], 1);
    assert_eq!(card["tags"], json!(["folklore"]));
    assert_eq!(card["parts"], 1);
    assert_eq!(card["max_parts"], 9);

    // Top: votes on canon parts; paginate across a score boundary.
    let charlie_opening = tip(&story(&app, &c).await);
    app.call(vote(&charlie_opening, 1).cookie(&ben)).await;
    let top = app
        .call(TestRequest::get("/places/fantasy/stories?sort=top&limit=1"))
        .await;
    assert_eq!(titles(&top.json), ["Charlie"]);
    let next = top.json["next"].as_str().unwrap();
    let top2 = app
        .call(TestRequest::get(&format!(
            "/places/fantasy/stories?sort=top&limit=5&cursor={next}"
        )))
        .await;
    assert_eq!(titles(&top2.json), ["Bravo", "Alpha"]);

    // Hot: the worker folds scores into the hot rank.
    app.sql(&format!(
        "UPDATE snippets SET score = 100 WHERE story_id = '{a}' AND is_canon"
    ))
    .await;
    let mut conn = app.state.db.get().await.unwrap();
    worker::refresh_hot(&mut conn).await.unwrap();
    drop(conn);
    let hot = app
        .call(TestRequest::get("/places/fantasy/stories?sort=hot"))
        .await;
    assert_eq!(titles(&hot.json)[0], "Alpha");
    assert_eq!(hot.json["items"][0]["score"], 100);
    let hot1 = app
        .call(TestRequest::get("/places/fantasy/stories?sort=hot&limit=1"))
        .await;
    let next = hot1.json["next"].as_str().unwrap();
    let hot2 = app
        .call(TestRequest::get(&format!(
            "/places/fantasy/stories?sort=hot&cursor={next}"
        )))
        .await;
    assert_eq!(hot2.json["items"].as_array().unwrap().len(), 2);

    // Closing soon and finished.
    app.sql(&format!(
        "UPDATE stories SET next_canon_at = now() + interval '1 hour' WHERE id = '{c}';
         UPDATE stories SET status = 1, next_canon_at = NULL WHERE id = '{a}';"
    ))
    .await;
    let closing = app
        .call(TestRequest::get(
            "/places/fantasy/stories?sort=closing&limit=1",
        ))
        .await;
    assert_eq!(titles(&closing.json), ["Charlie"]);
    let next = closing.json["next"].as_str().unwrap();
    let closing2 = app
        .call(TestRequest::get(&format!(
            "/places/fantasy/stories?sort=closing&cursor={next}"
        )))
        .await;
    assert_eq!(titles(&closing2.json), ["Bravo"]);
    let done = app.call(TestRequest::get("/feed?sort=finished")).await;
    assert_eq!(titles(&done.json), ["Alpha"]);
    assert_eq!(done.json["items"][0]["status"], "finished");

    // Bad input.
    assert_eq!(
        app.call(TestRequest::get("/feed?sort=top&cursor=garbage"))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(TestRequest::get("/feed?tag=folklore"))
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(TestRequest::get("/places/nowhere/stories"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    // Removed stories disappear.
    app.sql(&format!("UPDATE stories SET status = 3 WHERE id = '{c}'"))
        .await;
    assert_eq!(
        app.call(TestRequest::get(&format!("/stories/{c}")))
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    app.cleanup().await;
}
