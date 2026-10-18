mod common;

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use common::{TestApp, TestRequest, WEBHOOK_SECRET, send};
use diesel::sql_types::BigInt;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};
use storytime_backend::stripe;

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

async fn user_id(app: &TestApp, username: &str) -> i64 {
    count(
        app,
        &format!("SELECT id AS n FROM users WHERE username = '{username}'"),
    )
    .await
}

async fn balance(app: &TestApp, username: &str) -> i64 {
    count(
        app,
        &format!("SELECT plot_points::bigint AS n FROM users WHERE username = '{username}'"),
    )
    .await
}

/// A webhook delivery signed the way Stripe signs it.
fn delivery(event: &Value) -> TestRequest {
    let now = chrono::Utc::now().timestamp();
    let header = stripe::sign(event.to_string().as_bytes(), WEBHOOK_SECRET, now);
    TestRequest::post("/stripe/webhook")
        .header("stripe-signature", &header)
        .json(event.clone())
}

fn completed(session: &str, user: i64, points: i32, amount: i32, payment_status: &str) -> Value {
    json!({
        "id": format!("evt_{session}"),
        "object": "event",
        "type": "checkout.session.completed",
        "data": { "object": {
            "id": session,
            "object": "checkout.session",
            "payment_status": payment_status,
            "client_reference_id": user.to_string(),
            "payment_intent": format!("pi_{session}"),
            "amount_total": amount,
            "currency": "usd",
            "metadata": { "pack": "handful", "points": points.to_string() },
        }},
    })
}

fn refunded(session: &str, amount: i64, amount_refunded: i64) -> Value {
    json!({
        "id": format!("evt_refund_{session}_{amount_refunded}"),
        "object": "event",
        "type": "charge.refunded",
        "data": { "object": {
            "id": format!("ch_{session}"),
            "object": "charge",
            "payment_intent": format!("pi_{session}"),
            "amount": amount,
            "amount_refunded": amount_refunded,
        }},
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn webhook_rejects_bad_signatures() {
    let app = TestApp::new().await;
    app.confirmed("payer").await;
    let event = completed("cs_sig", user_id(&app, "payer").await, 500, 499, "paid");
    let body = event.to_string();
    let now = chrono::Utc::now().timestamp();

    let unsigned = TestRequest::post("/stripe/webhook").json(event.clone());
    let wrong_secret = TestRequest::post("/stripe/webhook")
        .header(
            "stripe-signature",
            &stripe::sign(body.as_bytes(), "whsec_someone_else", now),
        )
        .json(event.clone());
    let stale = TestRequest::post("/stripe/webhook")
        .header(
            "stripe-signature",
            &stripe::sign(body.as_bytes(), WEBHOOK_SECRET, now - 301),
        )
        .json(event.clone());
    let mut tampered = event.clone();
    tampered["data"]["object"]["metadata"]["points"] = json!("999999");
    let tampered = TestRequest::post("/stripe/webhook")
        .header(
            "stripe-signature",
            &stripe::sign(body.as_bytes(), WEBHOOK_SECRET, now),
        )
        .json(tampered);
    for req in [unsigned, wrong_secret, stale, tampered] {
        assert_eq!(app.call(req).await.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(balance(&app, "payer").await, 0);
    assert_eq!(count(&app, "SELECT count(*) AS n FROM pp_ledger").await, 0);

    let ok = app.call(delivery(&event)).await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.json);
    assert_eq!(balance(&app, "payer").await, 500);

    app.cleanup().await;
}

/// Stripe delivers at least once. Redeliveries, including concurrent ones, credit once.
#[tokio::test(flavor = "multi_thread")]
async fn double_delivery_credits_once() {
    let app = TestApp::new().await;
    let cookie = app.confirmed("payer").await;
    let id = user_id(&app, "payer").await;

    // Not paid yet (a delayed payment method): nothing happens.
    let unpaid = completed("cs_twice", id, 500, 499, "unpaid");
    assert_eq!(app.call(delivery(&unpaid)).await.status, StatusCode::OK);
    assert_eq!(balance(&app, "payer").await, 0);
    let status = app
        .call(TestRequest::get("/shop/plot-points/sessions/cs_twice").cookie(&cookie))
        .await;
    assert_eq!(status.json["credited"], false);

    let event = completed("cs_twice", id, 500, 499, "paid");
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..6 {
        let router = app.router.clone();
        let req = delivery(&event);
        tasks.spawn(async move { send(router, req).await.status });
    }
    while let Some(status) = tasks.join_next().await {
        assert_eq!(status.unwrap(), StatusCode::OK);
    }
    assert_eq!(app.call(delivery(&event)).await.status, StatusCode::OK);

    assert_eq!(balance(&app, "payer").await, 500);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) AS n FROM pp_ledger WHERE ref = 'cs_twice'"
        )
        .await,
        1
    );
    assert_eq!(
        count(&app, "SELECT count(*) AS n FROM stripe_purchases").await,
        1
    );
    let status = app
        .call(TestRequest::get("/shop/plot-points/sessions/cs_twice").cookie(&cookie))
        .await;
    assert_eq!(
        status.json,
        json!({ "credited": true, "points": 500, "plot_points": 500 })
    );
    let history = app
        .call(TestRequest::get("/me/ledger").cookie(&cookie))
        .await;
    assert_eq!(history.json["items"][0]["reason"], "purchase");
    let inbox = app
        .call(TestRequest::get("/notifications").cookie(&cookie))
        .await;
    assert_eq!(inbox.json["items"][0]["kind"], "plot_points_bought");
    assert_eq!(inbox.json["items"].as_array().unwrap().len(), 1);

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refunds_debit_or_flag() {
    let app = TestApp::new().await;
    app.confirmed("payer").await;
    let spender = app.confirmed("spender").await;
    let admin = app.confirmed("boss").await;
    app.sql("UPDATE users SET role = 3 WHERE username = 'boss'")
        .await;
    let payer = user_id(&app, "payer").await;

    // Partial refund, then the rest: 1200 points for 999 cents, 500 cents back = 600 points.
    app.call(delivery(&completed("cs_part", payer, 1200, 999, "paid")))
        .await;
    assert_eq!(balance(&app, "payer").await, 1200);
    let partial = refunded("cs_part", 999, 500);
    assert_eq!(app.call(delivery(&partial)).await.status, StatusCode::OK);
    assert_eq!(app.call(delivery(&partial)).await.status, StatusCode::OK);
    assert_eq!(balance(&app, "payer").await, 600);
    app.call(delivery(&refunded("cs_part", 999, 999))).await;
    app.call(delivery(&refunded("cs_part", 999, 999))).await;
    assert_eq!(balance(&app, "payer").await, 0);
    assert_eq!(
        count(
            &app,
            "SELECT count(*) AS n FROM pp_ledger WHERE reason = 3 AND ref = 'cs_part'"
        )
        .await,
        2
    );

    // Already spent on a badge: the balance can't cover the refund, so it's flagged.
    let spender_id = user_id(&app, "spender").await;
    app.call(delivery(&completed(
        "cs_spent", spender_id, 500, 499, "paid",
    )))
    .await;
    let buy = app
        .call(TestRequest::post("/shop/badges/2/buy").cookie(&spender))
        .await;
    assert_eq!(buy.status, StatusCode::OK, "{:?}", buy.json);
    let full = refunded("cs_spent", 499, 499);
    assert_eq!(app.call(delivery(&full)).await.status, StatusCode::OK);
    assert_eq!(app.call(delivery(&full)).await.status, StatusCode::OK);
    assert_eq!(balance(&app, "spender").await, 0);
    assert_eq!(
        count(
            &app,
            "SELECT flagged_points::bigint AS n FROM stripe_purchases WHERE session_id = 'cs_spent'"
        )
        .await,
        500
    );
    let inbox = app
        .call(TestRequest::get("/notifications").cookie(&admin))
        .await;
    let items = inbox.json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "flagged once despite the redelivery");
    assert_eq!(items[0]["kind"], "refund_flagged");
    assert_eq!(items[0]["data"]["username"], "spender");
    assert_eq!(items[0]["data"]["points"], 500);

    // Every balance still equals the sum of its ledger.
    assert_eq!(
        count(
            &app,
            "SELECT count(*) AS n FROM users u
             WHERE u.plot_points <> (SELECT coalesce(sum(delta), 0) FROM pp_ledger WHERE user_id = u.id)"
        )
        .await,
        0
    );
    // A refund for a payment this backend never saw is acknowledged and ignored.
    assert_eq!(
        app.call(delivery(&refunded("cs_unknown", 499, 499)))
            .await
            .status,
        StatusCode::OK
    );

    app.cleanup().await;
}

/// A stand-in for `POST /v1/checkout/sessions` that records what it was sent.
async fn fake_stripe() -> (String, Arc<Mutex<Vec<(HeaderMap, String)>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let router = axum::Router::new().route(
        "/v1/checkout/sessions",
        axum::routing::post(move |headers: HeaderMap, body: String| async move {
            record.lock().unwrap().push((headers, body));
            axum::Json(json!({
                "id": "cs_test_fake",
                "object": "checkout.session",
                "url": "https://checkout.stripe.com/c/pay/cs_test_fake",
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (format!("http://{addr}"), seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn checkout_creates_a_session_for_the_user() {
    let (base, seen) = fake_stripe().await;
    let app = TestApp::new_with(|c| c.stripe.as_mut().unwrap().api_base = base).await;
    let unconfirmed = app.register("lurker").await;
    let buyer = app.confirmed("buyer").await;
    let checkout =
        |pack: &str| TestRequest::post("/shop/plot-points/checkout").json(json!({ "pack": pack }));

    let packs = app.call(TestRequest::get("/shop/plot-points/packs")).await;
    assert_eq!(packs.json["enabled"], true);
    assert_eq!(
        packs.json["packs"][1],
        json!({ "id": "stack", "points": 1200, "price": 999 })
    );

    assert_eq!(
        app.call(checkout("stack")).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.call(checkout("stack").cookie(&unconfirmed))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(checkout("bottomless").cookie(&buyer)).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(seen.lock().unwrap().is_empty());

    let res = app.call(checkout("stack").cookie(&buyer)).await;
    assert_eq!(res.status, StatusCode::OK, "{:?}", res.json);
    assert_eq!(
        res.json["url"],
        "https://checkout.stripe.com/c/pay/cs_test_fake"
    );

    let (headers, body) = seen.lock().unwrap().pop().unwrap();
    assert_eq!(headers["authorization"], "Bearer sk_test_harness");
    let form: Vec<(String, String)> = form_urlencoded(&body);
    let get = |k: &str| {
        form.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("{k} missing from {body}"))
    };
    let id = user_id(&app, "buyer").await.to_string();
    assert_eq!(get("mode"), "payment");
    assert_eq!(get("client_reference_id"), id);
    assert_eq!(get("metadata[points]"), "1200");
    assert_eq!(get("line_items[0][price_data][unit_amount]"), "999");
    assert_eq!(
        get("success_url"),
        "http://localhost:5173/shop/plot-points/success?session_id={CHECKOUT_SESSION_ID}"
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_stripe_keys_purchases_are_off() {
    let app = TestApp::new_with(|c| c.stripe = None).await;
    let buyer = app.confirmed("buyer").await;
    let packs = app.call(TestRequest::get("/shop/plot-points/packs")).await;
    assert_eq!(
        packs.json,
        json!({ "enabled": false, "currency": "usd", "packs": [] })
    );
    assert_eq!(
        app.call(
            TestRequest::post("/shop/plot-points/checkout")
                .json(json!({ "pack": "stack" }))
                .cookie(&buyer)
        )
        .await
        .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.call(TestRequest::post("/stripe/webhook").json(json!({})))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    app.cleanup().await;
}

fn form_urlencoded(body: &str) -> Vec<(String, String)> {
    let decode = |s: &str| {
        let s = s.replace('+', " ");
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    };
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}
