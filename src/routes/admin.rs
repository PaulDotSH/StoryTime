//! Site-wide tools for admins: account bans, roles and PlotPoints adjustments.
//! The first admin is created from the command line: `storytime-backend make-admin <username>`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{post, put};
use axum::{Json, Router};
use chrono::{DateTime, TimeZone, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::{AuthUser, Role};
use crate::db::schema::{badges, pp_ledger, user_badges, users};
use crate::error::{AppError, AppResult};
use crate::notifications::{self, Kind};
use crate::routes::moderation::find_user;

/// `pp_ledger.reason` for manual adjustments.
const REASON_ADMIN: i16 = 4;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/users/{username}/ban", put(ban).delete(unban))
        .route("/users/{username}/role", put(set_role))
        .route("/users/{username}/plot-points", post(adjust_plot_points))
        .route(
            "/users/{username}/badges/{badge_id}",
            put(award_badge).delete(revoke_badge),
        )
}

fn require_admin(user: &AuthUser) -> AppResult<()> {
    if user.role == Role::Admin {
        Ok(())
    } else {
        Err(AppError::Forbidden("Site admins only.".into()))
    }
}

/// A permanent ban is stored as a far-future date (chrono can't represent `'infinity'`).
fn permanent() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(9999, 12, 31, 0, 0, 0).unwrap()
}

#[derive(Deserialize)]
pub struct Ban {
    /// Omit for a permanent ban.
    until: Option<DateTime<Utc>>,
}

/// Site-wide ban: the account can still sign in and read, but can't write, vote or comment.
async fn ban(
    State(state): State<AppState>,
    Path(username): Path<String>,
    user: AuthUser,
    Json(body): Json<Ban>,
) -> AppResult<StatusCode> {
    require_admin(&user)?;
    let until = body.until.unwrap_or_else(permanent);
    if until <= Utc::now() {
        return Err(AppError::Validation(
            "A ban has to end in the future.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    if target.role == Role::Admin {
        return Err(AppError::Forbidden(
            "Demote an admin before banning them.".into(),
        ));
    }
    diesel::update(users::table.find(target.id))
        .set(users::banned_until.eq(until))
        .execute(&mut conn)
        .await?;
    state.sessions.forget_user(target.id);
    Ok(StatusCode::NO_CONTENT)
}

async fn unban(
    State(state): State<AppState>,
    Path(username): Path<String>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    require_admin(&user)?;
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    diesel::update(users::table.find(target.id))
        .set(users::banned_until.eq(None::<DateTime<Utc>>))
        .execute(&mut conn)
        .await?;
    state.sessions.forget_user(target.id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewRole {
    User,
    Admin,
}

#[derive(Deserialize)]
pub struct SetRole {
    role: NewRole,
}

/// Promote to admin or demote to user. Setting "user" on an unconfirmed account also
/// confirms it by hand. Admins can't change their own role.
async fn set_role(
    State(state): State<AppState>,
    Path(username): Path<String>,
    user: AuthUser,
    Json(body): Json<SetRole>,
) -> AppResult<StatusCode> {
    require_admin(&user)?;
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    if target.id == user.id {
        return Err(AppError::BadRequest(
            "You can't change your own role.".into(),
        ));
    }
    let role = match body.role {
        NewRole::User => Role::User,
        NewRole::Admin => Role::Admin,
    };
    diesel::update(users::table.find(target.id))
        .set(users::role.eq(role))
        .execute(&mut conn)
        .await?;
    state.sessions.forget_user(target.id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Adjust {
    delta: i32,
    /// Why: kept in the ledger.
    note: String,
}

#[derive(Serialize)]
pub struct Balance {
    plot_points: i32,
}

/// Grants (positive) or takes back (negative) PlotPoints, recorded in the ledger.
async fn adjust_plot_points(
    State(state): State<AppState>,
    Path(username): Path<String>,
    user: AuthUser,
    Json(body): Json<Adjust>,
) -> AppResult<Json<Balance>> {
    require_admin(&user)?;
    if body.delta == 0 || body.note.trim().is_empty() {
        return Err(AppError::Validation(
            "Give a non-zero amount and a note.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    let balance = conn
        .transaction(async |conn| {
            let balance = diesel::update(
                users::table
                    .find(target.id)
                    .filter((users::plot_points + body.delta).ge(0)),
            )
            .set(users::plot_points.eq(users::plot_points + body.delta))
            .returning(users::plot_points)
            .get_result::<i32>(conn)
            .await
            .optional()?
            .ok_or_else(|| AppError::Conflict("That would leave a negative balance.".into()))?;
            diesel::insert_into(pp_ledger::table)
                .values((
                    pp_ledger::user_id.eq(target.id),
                    pp_ledger::delta.eq(body.delta),
                    pp_ledger::reason.eq(REASON_ADMIN),
                    pp_ledger::ref_.eq(format!("admin:{}: {}", user.username, body.note.trim())),
                ))
                .execute(conn)
                .await?;
            Ok::<_, AppError>(balance)
        })
        .await?;
    Ok(Json(Balance {
        plot_points: balance,
    }))
}

/// Awards a badge (any badge, including ones not sold in the shop). Idempotent.
async fn award_badge(
    State(state): State<AppState>,
    Path((username, badge_id)): Path<(String, i16)>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    require_admin(&user)?;
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    let name: String = badges::table
        .find(badge_id)
        .select(badges::name)
        .first(&mut conn)
        .await?;
    conn.transaction(async |conn| {
        let added = diesel::insert_into(user_badges::table)
            .values((
                user_badges::user_id.eq(target.id),
                user_badges::badge_id.eq(badge_id),
            ))
            .on_conflict_do_nothing()
            .execute(conn)
            .await?;
        if added > 0 {
            notifications::notify(
                conn,
                target.id,
                Kind::BadgeEarned,
                serde_json::json!({ "badge": badge_id, "name": name, "awarded": true }),
            )
            .await?;
        }
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_badge(
    State(state): State<AppState>,
    Path((username, badge_id)): Path<(String, i16)>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    require_admin(&user)?;
    let mut conn = state.db.get().await?;
    let target = find_user(&mut conn, &username).await?;
    let removed = diesel::delete(
        user_badges::table
            .filter(user_badges::user_id.eq(target.id))
            .filter(user_badges::badge_id.eq(badge_id)),
    )
    .execute(&mut conn)
    .await?;
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
