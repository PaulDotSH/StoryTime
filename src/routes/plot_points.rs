//! Buying PlotPoints with Stripe Checkout.
//!
//! The browser is sent to a Stripe-hosted Checkout page; the points are credited only by the
//! signed `checkout.session.completed` webhook, never by the return redirect. Stripe retries
//! webhooks, so crediting is idempotent: the purchase ledger row is keyed by the Checkout
//! Session id (unique index `pp_ledger_purchase_ref`) and the balance only moves when that
//! row was actually inserted.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{
    Json, Router,
    routing::{get, post},
};
use chrono::Utc;
use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::Bool;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::AppState;
use crate::auth::{AuthUser, Role};
use crate::config::{Pack, StripeConfig};
use crate::db::schema::{pp_ledger, stripe_purchases, users};
use crate::error::{AppError, AppResult};
use crate::notifications::{self, Kind};
use crate::stripe;

/// `pp_ledger.reason` values.
const REASON_PURCHASE: i16 = 0;
const REASON_REFUND: i16 = 3;

/// Nested under `/shop/plot-points`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/packs", get(packs))
        .route("/checkout", post(checkout))
        .route("/sessions/{id}", get(session_status))
}

/// Nested under `/stripe`. Point the Stripe webhook endpoint (or `stripe listen`) here.
pub fn webhook_router() -> Router<AppState> {
    Router::new().route("/webhook", post(webhook))
}

fn stripe_config(state: &AppState) -> AppResult<&StripeConfig> {
    state.config.stripe.as_ref().ok_or_else(|| {
        AppError::Conflict("Buying PlotPoints isn't available on this server.".into())
    })
}

#[derive(Serialize)]
pub struct Packs {
    enabled: bool,
    currency: String,
    packs: Vec<Pack>,
}

async fn packs(State(state): State<AppState>) -> Json<Packs> {
    Json(match &state.config.stripe {
        Some(s) => Packs {
            enabled: true,
            currency: s.currency.clone(),
            packs: s.packs.clone(),
        },
        None => Packs {
            enabled: false,
            currency: "usd".into(),
            packs: vec![],
        },
    })
}

#[derive(Deserialize)]
pub struct CheckoutBody {
    pack: String,
}

#[derive(Serialize)]
pub struct CheckoutUrl {
    url: String,
}

/// Creates a Checkout Session for one pack and returns the Stripe-hosted page to send the
/// browser to. The user id rides along as `client_reference_id`, the points as metadata.
async fn checkout(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CheckoutBody>,
) -> AppResult<Json<CheckoutUrl>> {
    user.require_writer()?;
    let config = stripe_config(&state)?;
    let pack = config
        .pack(&body.pack)
        .ok_or_else(|| AppError::Validation("Pick one of the PlotPoint packs.".into()))?;
    let origin = &state.config.public_origin;
    let params = [
        ("mode", "payment".to_owned()),
        ("client_reference_id", user.id.to_string()),
        ("line_items[0][quantity]", "1".to_owned()),
        (
            "line_items[0][price_data][currency]",
            config.currency.clone(),
        ),
        (
            "line_items[0][price_data][unit_amount]",
            pack.price.to_string(),
        ),
        (
            "line_items[0][price_data][product_data][name]",
            format!("{} PlotPoints", pack.points),
        ),
        ("metadata[pack]", pack.id.clone()),
        ("metadata[points]", pack.points.to_string()),
        (
            "success_url",
            format!("{origin}/shop/plot-points/success?session_id={{CHECKOUT_SESSION_ID}}"),
        ),
        ("cancel_url", format!("{origin}/shop/plot-points/cancel")),
    ];
    let session = stripe::create_checkout_session(config, &params).await?;
    tracing::info!(user = user.id, pack = %pack.id, session = %session.id, "checkout started");
    Ok(Json(CheckoutUrl { url: session.url }))
}

#[derive(Serialize)]
pub struct SessionStatus {
    /// False until the webhook has landed; the success page polls this.
    credited: bool,
    points: Option<i32>,
    plot_points: i32,
}

async fn session_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    user: AuthUser,
) -> AppResult<Json<SessionStatus>> {
    let mut conn = state.db.get().await?;
    let points = pp_ledger::table
        .filter(pp_ledger::ref_.eq(&id))
        .filter(sql::<Bool>("pp_ledger.reason = 0"))
        .filter(pp_ledger::user_id.eq(user.id))
        .select(pp_ledger::delta)
        .first::<i32>(&mut conn)
        .await
        .optional()?;
    let plot_points = users::table
        .find(user.id)
        .select(users::plot_points)
        .first(&mut conn)
        .await?;
    Ok(Json(SessionStatus {
        credited: points.is_some(),
        points,
        plot_points,
    }))
}

// ------------------------------------------------------------------ webhook

#[derive(Deserialize)]
struct Event {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    data: EventData,
}

#[derive(Deserialize)]
struct EventData {
    object: serde_json::Value,
}

#[derive(Deserialize)]
struct Session {
    id: String,
    payment_status: String,
    client_reference_id: Option<String>,
    payment_intent: Option<String>,
    amount_total: Option<i64>,
    #[serde(default)]
    metadata: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Charge {
    id: String,
    payment_intent: Option<String>,
    amount: i64,
    amount_refunded: i64,
}

/// Answers 2xx for every verified event, including ones it ignores, so Stripe stops
/// retrying them. Errors (database down) answer 5xx and Stripe retries later.
async fn webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<StatusCode> {
    let config = state.config.stripe.as_ref().ok_or(AppError::NotFound)?;
    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::BadRequest("Missing Stripe-Signature.".into()))?;
    if let Err(err) = stripe::verify_signature(
        &body,
        signature,
        &config.webhook_secret,
        Utc::now().timestamp(),
    ) {
        tracing::warn!(%err, "rejected Stripe webhook");
        return Err(AppError::BadRequest("Invalid signature.".into()));
    }
    let event: Event = serde_json::from_slice(&body)
        .map_err(|_| AppError::BadRequest("Not a Stripe event.".into()))?;

    let mut conn = state.db.get().await?;
    match event.kind.as_str() {
        // Card payments are paid on completion; delayed methods (bank debits) complete
        // unpaid and send `async_payment_succeeded` once the money arrives.
        "checkout.session.completed" | "checkout.session.async_payment_succeeded" => {
            let session: Session = parse_object(&event)?;
            if session.payment_status == "paid" {
                credit(&mut conn, &event.id, session).await?;
            }
        }
        "charge.refunded" => {
            let charge: Charge = parse_object(&event)?;
            refund(&mut conn, &event.id, charge).await?;
        }
        other => tracing::debug!(event = %event.id, kind = other, "ignored Stripe event"),
    }
    Ok(StatusCode::OK)
}

fn parse_object<T: for<'de> Deserialize<'de>>(event: &Event) -> AppResult<T> {
    serde_json::from_value(event.data.object.clone())
        .map_err(|e| AppError::BadRequest(format!("Unexpected {} payload: {e}", event.kind)))
}

async fn credit(conn: &mut AsyncPgConnection, event_id: &str, session: Session) -> AppResult<()> {
    let user_id = session
        .client_reference_id
        .as_deref()
        .and_then(|v| v.parse::<i64>().ok());
    let points = session
        .metadata
        .get("points")
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|p| *p > 0);
    let amount = session
        .amount_total
        .and_then(|a| i32::try_from(a).ok())
        .filter(|a| *a > 0);
    let (Some(user_id), Some(points), Some(amount)) = (user_id, points, amount) else {
        // Not a session this backend created (e.g. a Payment Link on the same account).
        tracing::warn!(event = event_id, session = %session.id, "paid session without StoryTime metadata");
        return Ok(());
    };

    let credited = conn
        .transaction(async |conn| {
            let inserted = diesel::insert_into(pp_ledger::table)
                .values((
                    pp_ledger::user_id.eq(user_id),
                    pp_ledger::delta.eq(points),
                    pp_ledger::reason.eq(REASON_PURCHASE),
                    pp_ledger::ref_.eq(&session.id),
                ))
                .on_conflict_do_nothing()
                .execute(conn)
                .await?;
            if inserted == 0 {
                return Ok::<_, AppError>(false);
            }
            diesel::update(users::table.find(user_id))
                .set(users::plot_points.eq(users::plot_points + points))
                .execute(conn)
                .await?;
            diesel::insert_into(stripe_purchases::table)
                .values((
                    stripe_purchases::session_id.eq(&session.id),
                    stripe_purchases::payment_intent.eq(&session.payment_intent),
                    stripe_purchases::user_id.eq(user_id),
                    stripe_purchases::points.eq(points),
                    stripe_purchases::amount.eq(amount),
                ))
                .execute(conn)
                .await?;
            notifications::notify(
                conn,
                user_id,
                Kind::PlotPointsBought,
                json!({ "points": points }),
            )
            .await?;
            Ok(true)
        })
        .await?;
    if credited {
        tracing::info!(event = event_id, session = %session.id, user = user_id, points, "credited PlotPoints");
    } else {
        tracing::info!(event = event_id, session = %session.id, "duplicate delivery, already credited");
    }
    Ok(())
}

/// Takes back the points a refund covers (in proportion, for partial refunds). `amount_refunded`
/// is cumulative, so each delivery only debits what earlier ones haven't. When the user has
/// already spent the points, the balance stays as it is and every admin is notified instead.
async fn refund(conn: &mut AsyncPgConnection, event_id: &str, charge: Charge) -> AppResult<()> {
    let Some(payment_intent) = charge.payment_intent.as_deref() else {
        return Ok(());
    };
    conn.transaction(async |conn| {
        let purchase = stripe_purchases::table
            .filter(stripe_purchases::payment_intent.eq(payment_intent))
            .select((
                stripe_purchases::session_id,
                stripe_purchases::user_id,
                stripe_purchases::points,
                stripe_purchases::refunded_points,
                stripe_purchases::flagged_points,
            ))
            .for_update()
            .first::<(String, i64, i32, i32, i32)>(conn)
            .await
            .optional()?;
        let Some((session_id, user_id, points, refunded, flagged)) = purchase else {
            tracing::warn!(event = event_id, charge = %charge.id, "refund for an unknown payment");
            return Ok(());
        };
        let covered = if charge.amount > 0 {
            (i64::from(points) * charge.amount_refunded.min(charge.amount) / charge.amount) as i32
        } else {
            0
        };
        let owed = covered - refunded - flagged;
        if owed <= 0 {
            return Ok(());
        }

        let debited = diesel::update(
            users::table
                .find(user_id)
                .filter(users::plot_points.ge(owed)),
        )
        .set(users::plot_points.eq(users::plot_points - owed))
        .execute(conn)
        .await?;
        let purchase = stripe_purchases::table.find(&session_id);
        if debited == 1 {
            diesel::insert_into(pp_ledger::table)
                .values((
                    pp_ledger::user_id.eq(user_id),
                    pp_ledger::delta.eq(-owed),
                    pp_ledger::reason.eq(REASON_REFUND),
                    pp_ledger::ref_.eq(&session_id),
                ))
                .execute(conn)
                .await?;
            diesel::update(purchase)
                .set(stripe_purchases::refunded_points.eq(stripe_purchases::refunded_points + owed))
                .execute(conn)
                .await?;
            tracing::info!(event = event_id, session = %session_id, user = user_id, points = owed, "refund debited");
        } else {
            diesel::update(purchase)
                .set(stripe_purchases::flagged_points.eq(stripe_purchases::flagged_points + owed))
                .execute(conn)
                .await?;
            let username: String = users::table
                .find(user_id)
                .select(users::username)
                .first(conn)
                .await?;
            let admins: Vec<i64> = users::table
                .filter(users::role.eq(Role::Admin))
                .select(users::id)
                .load(conn)
                .await?;
            for admin in admins {
                notifications::notify(
                    conn,
                    admin,
                    Kind::RefundFlagged,
                    json!({ "username": username, "points": owed, "session": session_id }),
                )
                .await?;
            }
            tracing::warn!(event = event_id, session = %session_id, user = user_id, points = owed, "refund exceeds balance, flagged for admins");
        }
        Ok::<_, AppError>(())
    })
    .await
}
