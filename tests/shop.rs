mod common;

use axum::http::StatusCode;
use common::{TestApp, TestRequest, send};
use diesel::sql_types::BigInt;
use diesel_async::RunQueryDsl;
use serde_json::json;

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

#[tokio::test(flavor = "multi_thread")]
async fn buy_badge_and_show_on_profile() {
    let app = TestApp::new().await;
    let unconfirmed = app.register("lurker").await;
    let buyer = app.confirmed("Buyer").await;

    let buy = |id: i32| TestRequest::post(&format!("/shop/badges/{id}/buy"));
    assert_eq!(app.call(buy(2)).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        app.call(buy(2).cookie(&unconfirmed)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(buy(99).cookie(&buyer)).await.status,
        StatusCode::NOT_FOUND
    );

    let broke = app.call(buy(2).cookie(&buyer)).await;
    assert_eq!(broke.status, StatusCode::CONFLICT);
    assert_eq!(
        broke.json["error"],
        "Caffeine Connoisseur costs 500 PlotPoints. You have 0."
    );

    app.sql("UPDATE users SET plot_points = 600 WHERE username = 'Buyer'")
        .await;
    let res = app.call(buy(2).cookie(&buyer)).await;
    assert_eq!(res.status, StatusCode::OK, "{:?}", res.json);
    assert_eq!(res.json, json!({ "plot_points": 100 }));
    assert_eq!(
        app.call(buy(2).cookie(&buyer)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        count(
            &app,
            "SELECT count(*) AS n FROM pp_ledger WHERE delta = -500"
        )
        .await,
        1
    );

    let profile = app.call(TestRequest::get("/users/buyer")).await;
    assert_eq!(profile.status, StatusCode::OK);
    assert_eq!(profile.json["username"], "Buyer");
    assert_eq!(profile.json["badges"][0]["name"], "Caffeine Connoisseur");
    assert_eq!(profile.json["is_admin"], false);
    assert_eq!(
        app.call(TestRequest::get("/users/nobody")).await.status,
        StatusCode::NOT_FOUND
    );
    let system = app.call(TestRequest::get("/users/storytime")).await;
    assert_eq!(system.json["owned_places"].as_array().unwrap().len(), 5);

    let inbox = app
        .call(TestRequest::get("/notifications").cookie(&buyer))
        .await;
    assert_eq!(inbox.json["items"][0]["kind"], "badge_earned");

    app.cleanup().await;
}

/// 600 PP buys exactly one badge from the shop, whatever order concurrent requests land in:
/// the cheapest (221) leaves 379, less than every other price.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_purchases_never_overdraw() {
    let app = TestApp::new().await;
    let buyer = app.confirmed("racer").await;
    app.sql("UPDATE users SET plot_points = 600 WHERE username = 'racer'")
        .await;

    let mut tasks = tokio::task::JoinSet::new();
    for round in 0..3 {
        for id in [1, 2, 4, 5, 6, 7, 8] {
            let router = app.router.clone();
            let req = TestRequest::post(&format!("/shop/badges/{id}/buy")).cookie(&buyer);
            tasks.spawn(async move { (round, send(router, req).await.status) });
        }
    }
    let mut ok = 0;
    while let Some(res) = tasks.join_next().await {
        let (_, status) = res.unwrap();
        match status {
            StatusCode::OK => ok += 1,
            StatusCode::CONFLICT => {}
            other => panic!("unexpected status {other}"),
        }
    }

    assert_eq!(ok, 1);
    assert_eq!(
        count(&app, "SELECT count(*) AS n FROM user_badges").await,
        1
    );
    assert_eq!(count(&app, "SELECT count(*) AS n FROM pp_ledger").await, 1);
    // Balance + spent always equals the 600 granted.
    assert_eq!(
        count(
            &app,
            "SELECT (u.plot_points - coalesce(sum(l.delta), 0))::bigint AS n
             FROM users u LEFT JOIN pp_ledger l ON l.user_id = u.id
             WHERE u.username = 'racer' GROUP BY u.plot_points",
        )
        .await,
        600
    );

    app.cleanup().await;
}
