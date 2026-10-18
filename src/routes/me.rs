//! The signed-in user's own account: details, PlotPoints history, password and email.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use axum_extra::extract::cookie::CookieJar;
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::{self, AuthUser, Role, SESSION_COOKIE};
use crate::db::models::Me;
use crate::db::schema::{pp_ledger, sessions, users};
use crate::error::{AppError, AppResult, unique_violation};
use crate::routes::account;
use crate::routes::auth::{send_confirmation, validate_email, validate_password};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(get_me).delete(account::delete))
        .route("/export", get(account::export))
        .route("/ledger", get(ledger))
        .route("/password", post(change_password))
        .route("/email", put(change_email))
}

pub async fn get_me(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Me>> {
    Ok(Json(load_me(&state, user.id).await?))
}

pub async fn load_me(state: &AppState, user_id: i64) -> AppResult<Me> {
    let mut conn = state.db.get().await?;
    Ok(users::table
        .find(user_id)
        .select((
            users::id,
            users::username,
            users::email,
            users::role,
            users::karma,
            users::plot_points,
            users::created_at,
        ))
        .first::<Me>(&mut conn)
        .await?)
}

// ------------------------------------------------------------------ ledger

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Purchase,
    Badge,
    Award,
    Refund,
    Admin,
}

impl Reason {
    pub(crate) fn from_db(v: i16) -> Self {
        match v {
            0 => Reason::Purchase,
            1 => Reason::Badge,
            2 => Reason::Award,
            3 => Reason::Refund,
            _ => Reason::Admin,
        }
    }
}

#[derive(Serialize)]
pub struct Entry {
    id: i64,
    delta: i32,
    reason: Reason,
    #[serde(rename = "ref")]
    reference: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct LedgerPage {
    items: Vec<Entry>,
    next: Option<i64>,
}

#[derive(Deserialize)]
pub struct LedgerQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

type EntryRow = (i64, i32, i16, Option<String>, DateTime<Utc>);

/// PlotPoints history, newest first.
async fn ledger(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<LedgerQuery>,
) -> AppResult<Json<LedgerPage>> {
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let mut conn = state.db.get().await?;
    let mut query = pp_ledger::table
        .filter(pp_ledger::user_id.eq(user.id))
        .order(pp_ledger::id.desc())
        .select((
            pp_ledger::id,
            pp_ledger::delta,
            pp_ledger::reason,
            pp_ledger::ref_,
            pp_ledger::created_at,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(before) = q.before {
        query = query.filter(pp_ledger::id.lt(before));
    }
    let mut rows: Vec<EntryRow> = query.load(&mut conn).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| r.0)
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(|(id, delta, reason, reference, created_at)| Entry {
            id,
            delta,
            reason: Reason::from_db(reason),
            reference,
            created_at,
        })
        .collect();
    Ok(Json(LedgerPage { items, next }))
}

// ------------------------------------------------------------------ password & email

pub(crate) async fn check_password(
    state: &AppState,
    user_id: i64,
    password: String,
) -> AppResult<()> {
    let mut conn = state.db.get().await?;
    let stored: String = users::table
        .find(user_id)
        .select(users::pw_hash)
        .first(&mut conn)
        .await?;
    drop(conn);
    if auth::verify_password(password, Some(stored)).await? {
        Ok(())
    } else {
        Err(AppError::BadRequest(
            "Your current password is wrong.".into(),
        ))
    }
}

#[derive(Deserialize)]
pub struct ChangePassword {
    current: String,
    new: String,
}

/// Changes the password and signs out every other session.
async fn change_password(
    State(state): State<AppState>,
    jar: CookieJar,
    user: AuthUser,
    Json(body): Json<ChangePassword>,
) -> AppResult<StatusCode> {
    validate_password(&body.new)?;
    check_password(&state, user.id, body.current).await?;
    let pw_hash = auth::hash_password(body.new).await?;
    let current = jar
        .get(SESSION_COOKIE)
        .map(|c| auth::hash_token(c.value()))
        .unwrap_or_default();

    let mut conn = state.db.get().await?;
    conn.transaction(async |conn| {
        diesel::update(users::table.find(user.id))
            .set(users::pw_hash.eq(&pw_hash))
            .execute(conn)
            .await?;
        diesel::delete(
            sessions::table
                .filter(sessions::user_id.eq(user.id))
                .filter(sessions::token_hash.ne(&current)),
        )
        .execute(conn)
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    state.sessions.forget_user(user.id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct ChangeEmail {
    email: String,
    password: String,
}

/// Changes the email address. Regular accounts must confirm the new address before
/// writing again; a confirmation link is sent to it.
async fn change_email(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ChangeEmail>,
) -> AppResult<StatusCode> {
    let email = validate_email(&body.email)?;
    check_password(&state, user.id, body.password).await?;
    let mut conn = state.db.get().await?;
    let role = if user.role == Role::Admin {
        Role::Admin
    } else {
        Role::Unconfirmed
    };
    let updated = diesel::update(users::table.find(user.id))
        .set((users::email.eq(&email), users::role.eq(role)))
        .execute(&mut conn)
        .await;
    match updated {
        Ok(_) => {}
        Err(err) if unique_violation(&err) == Some("users_email_key") => {
            return Err(AppError::Conflict(
                "An account with this email already exists.".into(),
            ));
        }
        Err(err) => return Err(err.into()),
    }
    drop(conn);
    state.sessions.forget_user(user.id);
    send_confirmation(&state, user.id, &email).await?;
    Ok(StatusCode::NO_CONTENT)
}
