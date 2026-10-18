//! Story rules shared by the routes and the worker.

use chrono::{DateTime, Utc};
use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::Bool;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::Serialize;
use uuid::Uuid;

use crate::db::schema::place_bans;
use crate::error::{AppError, AppResult};

/// A story has at most this many parts (depths 0..=MAX_DEPTH); the last one is always an ending.
pub const MAX_PARTS: i16 = 9;
pub const MAX_DEPTH: i16 = MAX_PARTS - 1;
/// A continuation can be marked as the ending from this depth on (the third part).
/// A story that stops earlier because a round got no continuations is "abandoned".
pub const MIN_ENDING_DEPTH: i16 = 2;

pub const MAX_TITLE: usize = 200;
pub const MAX_BODY: usize = 10_000;
pub const MAX_TAGS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Finished,
    Abandoned,
    Removed,
    /// Waiting for a moderator (places with `require_approval`).
    Pending,
}

impl Status {
    pub fn from_db(value: i16) -> Self {
        match value {
            0 => Status::Open,
            1 => Status::Finished,
            2 => Status::Abandoned,
            4 => Status::Pending,
            _ => Status::Removed,
        }
    }
}

/// Partial-index predicates. Diesel sends every value as a bind parameter, and the planner
/// can't match `status = $1` to an index declared `WHERE status IN (0, 1)` in a generic plan,
/// so these predicates are written as SQL literals.
pub fn listed() -> diesel::expression::SqlLiteral<Bool> {
    sql("stories.status IN (0, 1)")
}
pub fn open() -> diesel::expression::SqlLiteral<Bool> {
    sql("stories.status = 0")
}
pub fn finished() -> diesel::expression::SqlLiteral<Bool> {
    sql("stories.status = 1")
}
pub fn visible_snippet() -> diesel::expression::SqlLiteral<Bool> {
    sql("snippets.status = 0")
}
pub fn canon_snippet() -> diesel::expression::SqlLiteral<Bool> {
    sql("snippets.is_canon")
}

pub fn validate_body(body: &str) -> AppResult<String> {
    let body = body.trim();
    if body.is_empty() || body.chars().count() > MAX_BODY {
        return Err(AppError::Validation(format!(
            "Each part is 1–{MAX_BODY} characters."
        )));
    }
    Ok(body.to_owned())
}

/// Creation time encoded in a uuidv7 id.
pub fn created_at(id: Uuid) -> Option<DateTime<Utc>> {
    let (secs, nanos) = id.get_timestamp()?.to_unix();
    DateTime::from_timestamp(secs as i64, nanos)
}

pub async fn ensure_not_banned(
    conn: &mut AsyncPgConnection,
    place_id: i64,
    user_id: i64,
) -> AppResult<()> {
    let banned: bool = diesel::select(diesel::dsl::exists(
        place_bans::table
            .filter(place_bans::place_id.eq(place_id))
            .filter(place_bans::user_id.eq(user_id))
            .filter(
                place_bans::until
                    .is_null()
                    .or(place_bans::until.gt(Utc::now())),
            ),
    ))
    .get_result(conn)
    .await?;
    if banned {
        return Err(AppError::Forbidden("You're banned from this place.".into()));
    }
    Ok(())
}
