//! Running a place: moderators, bans and the approval queue.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::Bool;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, Role};
use crate::db::lower;
use crate::db::schema::{place_bans, place_moderators, snippets, stories, users};
use crate::error::{AppError, AppResult};
use crate::notifications::{self, Kind};
use crate::places::{self, ALL, APPROVE_POSTS, BAN_USERS};
use crate::stories::Status;

/// Routes merged into `/places`.
pub fn place_routes() -> Router<AppState> {
    Router::new()
        .route("/{slug}/moderators", get(list_moderators))
        .route(
            "/{slug}/moderators/{username}",
            put(set_moderator).delete(remove_moderator),
        )
        .route("/{slug}/bans", get(list_bans))
        .route("/{slug}/bans/{username}", put(ban).delete(unban))
        .route("/{slug}/queue", get(queue))
}

pub struct Target {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

pub async fn find_user(conn: &mut AsyncPgConnection, username: &str) -> AppResult<Target> {
    let found = users::table
        .filter(lower(users::username).eq(lower(username.trim())))
        .filter(users::deleted_at.is_null())
        .select((users::id, users::username, users::role))
        .first::<(i64, String, Role)>(conn)
        .await
        .optional()?;
    let (id, username, role) =
        found.ok_or_else(|| AppError::Validation("There's no user with that name.".into()))?;
    Ok(Target { id, username, role })
}

// ------------------------------------------------------------------ moderators

#[derive(Queryable, Serialize)]
pub struct Moderator {
    username: String,
    perms: i32,
}

async fn list_moderators(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AppResult<Json<Vec<Moderator>>> {
    let mut conn = state.db.get().await?;
    let place_id = place_id(&mut conn, &slug).await?;
    let mods = place_moderators::table
        .inner_join(users::table)
        .filter(place_moderators::place_id.eq(place_id))
        .order(users::username)
        .select((users::username, place_moderators::perms))
        .load(&mut conn)
        .await?;
    Ok(Json(mods))
}

async fn place_id(conn: &mut AsyncPgConnection, slug: &str) -> AppResult<i64> {
    use crate::db::schema::places;
    Ok(places::table
        .filter(places::slug.eq(slug))
        .select(places::id)
        .first(conn)
        .await?)
}

#[derive(Deserialize)]
pub struct SetModerator {
    perms: i32,
}

/// Adds a moderator or changes their permissions. Owners and site admins only.
async fn set_moderator(
    State(state): State<AppState>,
    Path((slug, username)): Path<(String, String)>,
    user: AuthUser,
    Json(body): Json<SetModerator>,
) -> AppResult<StatusCode> {
    if body.perms == 0 || body.perms & !ALL != 0 {
        return Err(AppError::Validation(
            "Pick at least one valid permission.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    if !access.is_owner_or_admin(&user) {
        return Err(AppError::Forbidden(
            "Only the owner can choose moderators.".into(),
        ));
    }
    let target = find_user(&mut conn, &username).await?;
    if target.role < Role::User {
        return Err(AppError::Validation(
            "Moderators need a confirmed email.".into(),
        ));
    }
    if target.id == access.owner_id {
        return Err(AppError::BadRequest(
            "The owner already has every permission.".into(),
        ));
    }

    conn.transaction(async |conn| {
        diesel::insert_into(place_moderators::table)
            .values((
                place_moderators::place_id.eq(access.place_id),
                place_moderators::user_id.eq(target.id),
                place_moderators::perms.eq(body.perms),
            ))
            .on_conflict((place_moderators::place_id, place_moderators::user_id))
            .do_update()
            .set(place_moderators::perms.eq(body.perms))
            .execute(conn)
            .await?;
        notifications::notify(
            conn,
            target.id,
            Kind::ModeratorAdded,
            json!({ "place": slug, "perms": body.perms }),
        )
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a moderator. Owners and admins, or moderators stepping down themselves.
async fn remove_moderator(
    State(state): State<AppState>,
    Path((slug, username)): Path<(String, String)>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    let target = find_user(&mut conn, &username).await?;
    if target.id != user.id && !access.is_owner_or_admin(&user) {
        return Err(AppError::Forbidden(
            "Only the owner can remove moderators.".into(),
        ));
    }
    let removed = diesel::delete(
        place_moderators::table
            .filter(place_moderators::place_id.eq(access.place_id))
            .filter(place_moderators::user_id.eq(target.id)),
    )
    .execute(&mut conn)
    .await?;
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ bans

#[derive(Queryable, Serialize)]
pub struct Ban {
    username: String,
    /// `null` = permanent.
    until: Option<DateTime<Utc>>,
    reason: String,
}

async fn list_bans(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthUser,
) -> AppResult<Json<Vec<Ban>>> {
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    access.require(BAN_USERS)?;
    let bans = place_bans::table
        .inner_join(users::table)
        .filter(place_bans::place_id.eq(access.place_id))
        .order(users::username)
        .select((users::username, place_bans::until, place_bans::reason))
        .load(&mut conn)
        .await?;
    Ok(Json(bans))
}

#[derive(Deserialize)]
pub struct NewBan {
    /// Omit for a permanent ban.
    until: Option<DateTime<Utc>>,
    #[serde(default)]
    reason: String,
}

/// Bans a user from writing, voting and commenting in this place (they can still read).
/// Owners and admins can't be banned; banning a moderator takes the owner and removes
/// their moderator role.
async fn ban(
    State(state): State<AppState>,
    Path((slug, username)): Path<(String, String)>,
    user: AuthUser,
    Json(body): Json<NewBan>,
) -> AppResult<StatusCode> {
    if body.reason.chars().count() > 500 {
        return Err(AppError::Validation(
            "Keep the reason under 500 characters.".into(),
        ));
    }
    if body.until.is_some_and(|t| t <= Utc::now()) {
        return Err(AppError::Validation(
            "A ban has to end in the future.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    access.require(BAN_USERS)?;
    let target = find_user(&mut conn, &username).await?;
    if target.id == user.id {
        return Err(AppError::BadRequest("You can't ban yourself.".into()));
    }
    if target.id == access.owner_id || target.role == Role::Admin {
        return Err(AppError::Forbidden(
            "Owners and site admins can't be banned.".into(),
        ));
    }
    let is_mod: bool = diesel::select(diesel::dsl::exists(
        place_moderators::table
            .filter(place_moderators::place_id.eq(access.place_id))
            .filter(place_moderators::user_id.eq(target.id)),
    ))
    .get_result(&mut conn)
    .await?;
    if is_mod && !access.is_owner_or_admin(&user) {
        return Err(AppError::Forbidden(
            "Only the owner can ban a moderator.".into(),
        ));
    }

    conn.transaction(async |conn| {
        diesel::insert_into(place_bans::table)
            .values((
                place_bans::place_id.eq(access.place_id),
                place_bans::user_id.eq(target.id),
                place_bans::until.eq(body.until),
                place_bans::reason.eq(&body.reason),
            ))
            .on_conflict((place_bans::place_id, place_bans::user_id))
            .do_update()
            .set((
                place_bans::until.eq(body.until),
                place_bans::reason.eq(&body.reason),
            ))
            .execute(conn)
            .await?;
        diesel::delete(
            place_moderators::table
                .filter(place_moderators::place_id.eq(access.place_id))
                .filter(place_moderators::user_id.eq(target.id)),
        )
        .execute(conn)
        .await?;
        notifications::notify(
            conn,
            target.id,
            Kind::PlaceBanned,
            json!({ "place": slug, "until": body.until, "reason": body.reason }),
        )
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unban(
    State(state): State<AppState>,
    Path((slug, username)): Path<(String, String)>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    access.require(BAN_USERS)?;
    let target = find_user(&mut conn, &username).await?;
    let removed = diesel::delete(
        place_bans::table
            .filter(place_bans::place_id.eq(access.place_id))
            .filter(place_bans::user_id.eq(target.id)),
    )
    .execute(&mut conn)
    .await?;
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ approval queue

#[derive(Serialize)]
pub struct QueueItem {
    snippet_id: Uuid,
    story_id: Uuid,
    story_title: String,
    /// `story` for a new story's opening, `continuation` otherwise.
    kind: &'static str,
    author: String,
    body: String,
    created_at: DateTime<Utc>,
}

/// Pending openings and continuations in this place, oldest first.
async fn queue(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthUser,
) -> AppResult<Json<Vec<QueueItem>>> {
    let mut conn = state.db.get().await?;
    let access = places::access(&mut conn, &slug, &user).await?;
    access.require(APPROVE_POSTS)?;
    let rows = snippets::table
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .inner_join(users::table.on(users::id.eq(snippets::author_id)))
        .filter(sql::<Bool>("snippets.status = 1"))
        .filter(stories::place_id.eq(access.place_id))
        .order(snippets::id)
        .select((
            snippets::id,
            stories::id,
            stories::title,
            snippets::depth,
            users::display_name,
            snippets::body,
            snippets::created_at,
        ))
        .limit(200)
        .load::<(Uuid, Uuid, String, i16, String, String, DateTime<Utc>)>(&mut conn)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(
                |(snippet_id, story_id, story_title, depth, author, body, created_at)| QueueItem {
                    snippet_id,
                    story_id,
                    story_title,
                    kind: if depth == 0 { "story" } else { "continuation" },
                    author,
                    body,
                    created_at,
                },
            )
            .collect(),
    ))
}

struct Pending {
    depth: i16,
    author_id: i64,
    story_id: Uuid,
    title: String,
    parent_id: Option<Uuid>,
    story_status: Status,
    canon_tip: Option<Uuid>,
}

async fn load_pending(
    conn: &mut AsyncPgConnection,
    id: Uuid,
    user: &AuthUser,
) -> AppResult<Pending> {
    let row = snippets::table
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .filter(snippets::id.eq(id))
        .filter(sql::<Bool>("snippets.status = 1"))
        .select((
            snippets::depth,
            snippets::author_id,
            stories::id,
            stories::title,
            snippets::parent_id,
            stories::status,
            stories::canon_tip,
            stories::place_id,
        ))
        .first::<(i16, i64, Uuid, String, Option<Uuid>, i16, Option<Uuid>, i64)>(conn)
        .await
        .optional()?;
    let Some((depth, author_id, story_id, title, parent_id, story_status, canon_tip, place_id)) =
        row
    else {
        return Err(AppError::NotFound);
    };
    places::access_by_id(conn, place_id, user)
        .await?
        .require(APPROVE_POSTS)?;
    Ok(Pending {
        depth,
        author_id,
        story_id,
        title,
        parent_id,
        story_status: Status::from_db(story_status),
        canon_tip,
    })
}

/// `POST /snippets/{id}/approve`. Approving a story's opening starts its first round now.
pub async fn approve(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let p = load_pending(&mut conn, id, &user).await?;
    let opening = p.depth == 0;
    if !opening && (p.story_status != Status::Open || p.parent_id != p.canon_tip) {
        // Too late to compete: retire it so it leaves the queue.
        diesel::update(snippets::table.find(id))
            .set(snippets::status.eq(2))
            .execute(&mut conn)
            .await?;
        return Err(AppError::Conflict(
            "Its round closed before it was approved, so it was removed from the queue.".into(),
        ));
    }

    let round = chrono::Duration::seconds(state.config.round_secs);
    conn.transaction(async |conn| {
        diesel::update(snippets::table.find(id))
            .set(snippets::status.eq(0))
            .execute(conn)
            .await?;
        let now = Utc::now();
        if opening {
            diesel::update(stories::table.find(p.story_id))
                .set((
                    stories::status.eq(0),
                    stories::next_canon_at.eq(now + round),
                    stories::last_activity_at.eq(now),
                    // Rank from approval time, not from when it was submitted.
                    stories::hot.eq(now.timestamp() as f64 / 45000.0),
                ))
                .execute(conn)
                .await?;
        } else {
            diesel::update(stories::table.find(p.story_id))
                .set(stories::last_activity_at.eq(now))
                .execute(conn)
                .await?;
        }
        notifications::notify(
            conn,
            p.author_id,
            Kind::PostApproved,
            json!({ "story": p.story_id, "snippet": id, "title": p.title }),
        )
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
pub struct Reject {
    #[serde(default)]
    reason: String,
}

/// `POST /snippets/{id}/reject`. Rejecting an opening removes the story.
pub async fn reject(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
    body: Option<Json<Reject>>,
) -> AppResult<StatusCode> {
    let Json(body) = body.unwrap_or_default();
    let mut conn = state.db.get().await?;
    let p = load_pending(&mut conn, id, &user).await?;
    conn.transaction(async |conn| {
        diesel::update(snippets::table.find(id))
            .set(snippets::status.eq(2))
            .execute(conn)
            .await?;
        if p.depth == 0 {
            diesel::update(stories::table.find(p.story_id))
                .set((
                    stories::status.eq(3),
                    stories::next_canon_at.eq(None::<DateTime<Utc>>),
                ))
                .execute(conn)
                .await?;
        }
        notifications::notify(
            conn,
            p.author_id,
            Kind::PostRejected,
            json!({ "story": p.story_id, "title": p.title, "reason": body.reason }),
        )
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
