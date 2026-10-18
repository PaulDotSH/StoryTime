use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel::sql_types::{Bool, Int2, Int8, Text, Uuid as SqlUuid};
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::lower;
use crate::db::schema::{places, snippet_votes, snippets, stories, story_tags, tags, users};
use crate::error::{AppError, AppResult, unique_violation};
use crate::stories::{
    self as rules, MAX_DEPTH, MAX_PARTS, MAX_TAGS, MAX_TITLE, MIN_ENDING_DEPTH, Status,
    canon_snippet, visible_snippet,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(create))
        .route("/{id}", get(show).delete(remove))
        .route("/{id}/candidates", get(candidates))
        .route("/{id}/continue", post(continue_story))
}

// ------------------------------------------------------------------ create

#[derive(Deserialize)]
pub struct NewStory {
    place: String,
    title: String,
    body: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Serialize)]
pub struct Created {
    id: Uuid,
    /// The place reviews new stories: it appears once a moderator approves it.
    pending: bool,
}

async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<NewStory>,
) -> AppResult<(StatusCode, Json<Created>)> {
    user.require_writer()?;
    let title = body.title.trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return Err(AppError::Validation(format!(
            "Titles are 1–{MAX_TITLE} characters."
        )));
    }
    let text = rules::validate_body(&body.body)?;
    if body.tags.len() > MAX_TAGS {
        return Err(AppError::Validation(format!(
            "Pick at most {MAX_TAGS} tags."
        )));
    }

    let mut conn = state.db.get().await?;
    let (place_id, pending): (i64, bool) = places::table
        .filter(places::slug.eq(body.place.trim().to_ascii_lowercase()))
        .select((places::id, places::require_approval))
        .first(&mut conn)
        .await
        .optional()?
        .ok_or_else(|| AppError::Validation("There's no place with that name.".into()))?;
    rules::ensure_not_banned(&mut conn, place_id, user.id).await?;

    let wanted: Vec<String> = body.tags.iter().map(|t| t.trim().to_lowercase()).collect();
    let tag_ids: Vec<i32> = if wanted.is_empty() {
        Vec::new()
    } else {
        tags::table
            .filter(tags::place_id.eq(place_id))
            .filter(lower(tags::name).eq_any(&wanted))
            .select(tags::id)
            .load(&mut conn)
            .await?
    };
    let mut distinct = wanted.clone();
    distinct.sort();
    distinct.dedup();
    if tag_ids.len() != distinct.len() {
        return Err(AppError::Validation(
            "Some of those tags don't exist in this place.".into(),
        ));
    }

    let round = chrono::Duration::seconds(state.config.round_secs);
    let story_id = conn
        .transaction(async |conn| {
            let story_id: Uuid = diesel::insert_into(stories::table)
                .values((
                    stories::place_id.eq(place_id),
                    stories::author_id.eq(user.id),
                    stories::title.eq(&title),
                    // Pending stories start their first round when approved.
                    stories::status.eq(if pending { 4 } else { 0 }),
                    stories::next_canon_at.eq((!pending).then(|| Utc::now() + round)),
                ))
                .returning(stories::id)
                .get_result(conn)
                .await?;
            let opening: Uuid = diesel::insert_into(snippets::table)
                .values((
                    snippets::story_id.eq(story_id),
                    snippets::author_id.eq(user.id),
                    snippets::depth.eq(0),
                    snippets::body.eq(&text),
                    snippets::is_canon.eq(true),
                    snippets::status.eq(if pending { 1 } else { 0 }),
                ))
                .returning(snippets::id)
                .get_result(conn)
                .await?;
            diesel::update(stories::table.find(story_id))
                .set(stories::canon_tip.eq(opening))
                .execute(conn)
                .await?;
            if !tag_ids.is_empty() {
                let rows: Vec<_> = tag_ids
                    .iter()
                    .map(|t| (story_tags::story_id.eq(story_id), story_tags::tag_id.eq(*t)))
                    .collect();
                diesel::insert_into(story_tags::table)
                    .values(rows)
                    .execute(conn)
                    .await?;
            }
            Ok::<_, AppError>(story_id)
        })
        .await?;

    Ok((
        StatusCode::CREATED,
        Json(Created {
            id: story_id,
            pending,
        }),
    ))
}

// ------------------------------------------------------------------ read

#[derive(Serialize)]
pub struct Part {
    id: Uuid,
    author: String,
    body: String,
    depth: i16,
    score: i32,
    is_final: bool,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
    comments: i32,
    /// Redacted by a moderator (the body is a placeholder).
    removed: bool,
    /// The viewer's vote (1 / -1); `null` when they haven't voted or aren't signed in.
    my_vote: Option<i16>,
}

type PartRow = (
    Uuid,
    String,
    String,
    i16,
    i32,
    bool,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
    i32,
    i16,
);

async fn attach_votes(
    conn: &mut AsyncPgConnection,
    viewer: Option<&AuthUser>,
    rows: Vec<PartRow>,
) -> AppResult<Vec<Part>> {
    let mut mine: HashMap<Uuid, i16> = HashMap::new();
    if let Some(user) = viewer {
        let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
        mine = snippet_votes::table
            .filter(snippet_votes::user_id.eq(user.id))
            .filter(snippet_votes::snippet_id.eq_any(ids))
            .select((snippet_votes::snippet_id, snippet_votes::value))
            .load::<(Uuid, i16)>(conn)
            .await?
            .into_iter()
            .collect();
    }
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                author,
                body,
                depth,
                score,
                is_final,
                created_at,
                edited_at,
                comments,
                status,
            )| Part {
                my_vote: mine.get(&id).copied(),
                id,
                author,
                body,
                depth,
                score,
                is_final,
                created_at,
                edited_at,
                comments,
                removed: status == 3,
            },
        )
        .collect())
}

#[derive(Serialize)]
pub struct StoryView {
    id: Uuid,
    title: String,
    place: String,
    author: String,
    status: Status,
    created_at: Option<DateTime<Utc>>,
    score: i32,
    /// Comments across all parts of the story.
    comments: i32,
    tags: Vec<String>,
    /// Canon parts in reading order.
    canon: Vec<Part>,
    max_parts: i16,
    /// The earliest part that may be marked as the ending (1-based).
    ending_allowed_from_part: i16,
    /// Open round: when it closes, the part it decides, and how many continuations compete.
    next_canon_at: Option<DateTime<Utc>>,
    round_part: Option<i16>,
    candidates: i64,
}

macro_rules! part_columns {
    () => {
        (
            snippets::id,
            users::display_name,
            snippets::body,
            snippets::depth,
            snippets::score,
            snippets::is_final,
            snippets::created_at,
            snippets::edited_at,
            snippets::comment_count,
            snippets::status,
        )
    };
}

async fn show(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    viewer: Option<AuthUser>,
) -> AppResult<Json<StoryView>> {
    let mut conn = state.db.get().await?;
    let (
        title,
        place,
        author,
        status,
        canon_depth,
        canon_tip,
        next_canon_at,
        score,
        comments,
        author_id,
        place_id,
    ) = stories::table
        .inner_join(places::table)
        .inner_join(users::table)
        .filter(stories::id.eq(id))
        .filter(stories::status.ne(3))
        .select((
            stories::title,
            places::slug,
            users::display_name,
            stories::status,
            stories::canon_depth,
            stories::canon_tip,
            stories::next_canon_at,
            stories::score,
            stories::comment_count,
            stories::author_id,
            stories::place_id,
        ))
        .first::<(
            String,
            String,
            String,
            i16,
            i16,
            Option<Uuid>,
            Option<DateTime<Utc>>,
            i32,
            i32,
            i64,
            i64,
        )>(&mut conn)
        .await?;
    // Pending stories are visible to their author and the place's approvers only.
    if Status::from_db(status) == Status::Pending {
        let allowed = match &viewer {
            Some(v) if v.id == author_id => true,
            Some(v) => crate::places::access_by_id(&mut conn, place_id, v)
                .await?
                .require(crate::places::APPROVE_POSTS)
                .is_ok(),
            None => false,
        };
        if !allowed {
            return Err(AppError::NotFound);
        }
    }

    let rows: Vec<PartRow> = snippets::table
        .inner_join(users::table)
        .filter(snippets::story_id.eq(id))
        .filter(canon_snippet())
        .order(snippets::depth)
        .select(part_columns!())
        .load(&mut conn)
        .await?;
    let canon = attach_votes(&mut conn, viewer.as_ref(), rows).await?;

    let tags = story_tags::table
        .inner_join(tags::table)
        .filter(story_tags::story_id.eq(id))
        .order(tags::name)
        .select(tags::name)
        .load(&mut conn)
        .await?;

    let status = Status::from_db(status);
    let candidates = match (status, canon_tip) {
        (Status::Open, Some(tip)) => {
            snippets::table
                .filter(snippets::parent_id.eq(tip))
                .filter(visible_snippet())
                .count()
                .get_result(&mut conn)
                .await?
        }
        _ => 0,
    };

    Ok(Json(StoryView {
        id,
        title,
        place,
        author,
        status,
        created_at: rules::created_at(id),
        score,
        comments,
        tags,
        canon,
        max_parts: MAX_PARTS,
        ending_allowed_from_part: MIN_ENDING_DEPTH + 1,
        next_canon_at,
        round_part: (status == Status::Open).then_some(canon_depth + 2),
        candidates,
    }))
}

#[derive(Deserialize)]
pub struct CandidateQuery {
    /// Opaque cursor from the previous page's `next`.
    cursor: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
pub struct CandidatePage {
    items: Vec<Part>,
    next: Option<String>,
}

/// Continuations competing in the open round, in winner order (score, then earliest first).
async fn candidates(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<CandidateQuery>,
    viewer: Option<AuthUser>,
) -> AppResult<Json<CandidatePage>> {
    let limit = q.limit.unwrap_or(20).clamp(1, 50);
    let mut conn = state.db.get().await?;
    let (status, tip) = stories::table
        .filter(stories::id.eq(id))
        .filter(stories::status.ne(3))
        .select((stories::status, stories::canon_tip))
        .first::<(i16, Option<Uuid>)>(&mut conn)
        .await?;
    let (Some(tip), Status::Open) = (tip, Status::from_db(status)) else {
        return Ok(Json(CandidatePage {
            items: vec![],
            next: None,
        }));
    };

    let mut query = snippets::table
        .inner_join(users::table)
        .filter(snippets::parent_id.eq(tip))
        .filter(visible_snippet())
        .order((snippets::score.desc(), snippets::id.asc()))
        .select(part_columns!())
        .limit(limit + 1)
        .into_boxed();
    if let Some(cursor) = q.cursor {
        let (score, after) = decode_score_cursor(&cursor)?;
        // `score <= s` bounds the index range; the OR resolves ties by id.
        query = query
            .filter(snippets::score.le(score))
            .filter(snippets::score.lt(score).or(snippets::id.gt(after)));
    }
    let mut rows: Vec<PartRow> = query.load(&mut conn).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| format!("{}~{}", r.4, r.0))
    } else {
        None
    };
    let items = attach_votes(&mut conn, viewer.as_ref(), rows).await?;
    Ok(Json(CandidatePage { items, next }))
}

fn decode_score_cursor(cursor: &str) -> AppResult<(i32, Uuid)> {
    let bad = || AppError::BadRequest("Invalid cursor.".into());
    let (score, id) = cursor.split_once('~').ok_or_else(bad)?;
    Ok((
        score.parse().map_err(|_| bad())?,
        id.parse().map_err(|_| bad())?,
    ))
}

// ------------------------------------------------------------------ continue

#[derive(Deserialize)]
pub struct Continue {
    body: String,
    #[serde(default)]
    is_final: bool,
    /// The canon part the writer is continuing from. If the round closed meanwhile,
    /// the request fails instead of attaching the text to a part they haven't read.
    expected_tip: Uuid,
}

#[derive(diesel::QueryableByName, Serialize)]
pub struct Posted {
    #[diesel(sql_type = SqlUuid)]
    id: Uuid,
    #[diesel(sql_type = Int2)]
    depth: i16,
    #[diesel(sql_type = Bool)]
    is_final: bool,
    /// The place reviews continuations: it joins the round once a moderator approves it.
    #[diesel(sql_type = Bool)]
    pending: bool,
}

async fn continue_story(
    State(state): State<AppState>,
    Path(story_id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<Continue>,
) -> AppResult<(StatusCode, Json<Posted>)> {
    user.require_writer()?;
    let text = rules::validate_body(&body.body)?;

    let mut conn = state.db.get().await?;
    let (place_id, status, tip) = stories::table
        .filter(stories::id.eq(story_id))
        .filter(stories::status.ne(3))
        .select((stories::place_id, stories::status, stories::canon_tip))
        .first::<(i64, i16, Option<Uuid>)>(&mut conn)
        .await?;
    rules::ensure_not_banned(&mut conn, place_id, user.id).await?;
    match Status::from_db(status) {
        Status::Open => {}
        Status::Pending => {
            return Err(AppError::Conflict(
                "This story is waiting for a moderator's approval.".into(),
            ));
        }
        _ => return Err(AppError::Conflict("This story has ended.".into())),
    }
    if tip != Some(body.expected_tip) {
        return Err(round_moved());
    }

    // Atomic: only attaches to the current tip of a still-open story, and applies the
    // ending rules (forced at the last part, not allowed before MIN_ENDING_DEPTH).
    let inserted = diesel::sql_query(
        "WITH ins AS (
             INSERT INTO snippets (story_id, parent_id, author_id, depth, body, is_final, status)
             SELECT s.id, s.canon_tip, $2, s.canon_depth + 1, $3,
                    CASE WHEN s.canon_depth + 1 >= $6 THEN true
                         WHEN s.canon_depth + 1 <  $7 THEN false
                         ELSE $4 END,
                    CASE WHEN p.require_approval THEN 1 ELSE 0 END
             FROM stories s JOIN places p ON p.id = s.place_id
             WHERE s.id = $1 AND s.status = 0 AND s.canon_tip = $5
             RETURNING id, story_id, depth, is_final, status = 1 AS pending
         ), touch AS (
             UPDATE stories SET last_activity_at = now() WHERE id IN (SELECT story_id FROM ins)
         )
         SELECT id, depth, is_final, pending FROM ins",
    )
    .bind::<SqlUuid, _>(story_id)
    .bind::<Int8, _>(user.id)
    .bind::<Text, _>(&text)
    .bind::<Bool, _>(body.is_final)
    .bind::<SqlUuid, _>(body.expected_tip)
    .bind::<Int2, _>(MAX_DEPTH)
    .bind::<Int2, _>(MIN_ENDING_DEPTH)
    .get_result::<Posted>(&mut conn)
    .await
    .optional();

    match inserted {
        Ok(Some(posted)) => Ok((StatusCode::CREATED, Json(posted))),
        Ok(None) => Err(round_moved()),
        Err(err) if unique_violation(&err) == Some("snippets_one_per_round") => {
            Err(AppError::Conflict(
                "You've already written a continuation for this round. You can still edit it."
                    .into(),
            ))
        }
        Err(err) => Err(err.into()),
    }
}

fn round_moved() -> AppError {
    AppError::Conflict(
        "The round just closed and a new part was added. Reload the story to continue from it."
            .into(),
    )
}

// ------------------------------------------------------------------ remove

#[derive(Deserialize, Default)]
pub struct RemoveQuery {
    reason: Option<String>,
}

/// `DELETE /stories/{id}`: authors can take down their story while it's still just the
/// opening; moderators with the remove-content permission can remove any story.
async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(q): Query<RemoveQuery>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let (author_id, place_id, canon_depth, title) = stories::table
        .filter(stories::id.eq(id))
        .filter(stories::status.ne(3))
        .select((
            stories::author_id,
            stories::place_id,
            stories::canon_depth,
            stories::title,
        ))
        .first::<(i64, i64, i16, String)>(&mut conn)
        .await?;
    let by_author = author_id == user.id && canon_depth == 0;
    if !by_author {
        crate::places::access_by_id(&mut conn, place_id, &user)
            .await?
            .require(crate::places::REMOVE_CONTENT)
            .map_err(|_| {
                if author_id == user.id {
                    AppError::Conflict(
                        "Others have added to this story, so only moderators can remove it now."
                            .into(),
                    )
                } else {
                    AppError::Forbidden("You can't remove this story.".into())
                }
            })?;
    }
    conn.transaction(async |conn| {
        diesel::update(stories::table.find(id))
            .set((
                stories::status.eq(3),
                stories::next_canon_at.eq(None::<DateTime<Utc>>),
            ))
            .execute(conn)
            .await?;
        if author_id != user.id {
            crate::notifications::notify(
                conn,
                author_id,
                crate::notifications::Kind::ContentRemoved,
                serde_json::json!({ "story": id, "title": title, "reason": q.reason }),
            )
            .await?;
        }
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
