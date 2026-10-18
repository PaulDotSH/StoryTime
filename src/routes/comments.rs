//! Comments on story parts, with replies. Threads load one level at a time: top-level comments,
//! then `?parent=<id>` for a comment's replies. Every page carries reply counts.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{patch, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::dsl::count_star;
use diesel::prelude::*;
use diesel::upsert::excluded;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::schema::{comment_votes, comments, snippets, stories, users};
use crate::error::{AppError, AppResult};
use crate::notifications::{self, Kind};
use crate::places::{self, REMOVE_CONTENT};
use crate::stories::{self as rules, Status};

const MAX_COMMENT: usize = 5000;
const DELETED_BODY: &str = "[deleted]";

/// Routes under `/comments`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/{id}", patch(edit).delete(remove))
        .route("/{id}/vote", put(vote).delete(unvote))
}

struct SnippetCtx {
    author_id: i64,
    story_id: Uuid,
    place_id: i64,
}

/// A part that can be commented on: visible, in a story that hasn't been removed.
async fn snippet_ctx(conn: &mut AsyncPgConnection, snippet_id: Uuid) -> AppResult<SnippetCtx> {
    let (author_id, story_id, status, place_id, story_status) = snippets::table
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .filter(snippets::id.eq(snippet_id))
        .select((
            snippets::author_id,
            snippets::story_id,
            snippets::status,
            stories::place_id,
            stories::status,
        ))
        .first::<(i64, Uuid, i16, i64, i16)>(conn)
        .await?;
    if status != 0 || Status::from_db(story_status) == Status::Removed {
        return Err(AppError::NotFound);
    }
    Ok(SnippetCtx {
        author_id,
        story_id,
        place_id,
    })
}

struct CommentCtx {
    author_id: i64,
    deleted: bool,
    place_id: i64,
}

async fn comment_ctx(conn: &mut AsyncPgConnection, id: Uuid) -> AppResult<CommentCtx> {
    let (author_id, deleted, snippet_id) = comments::table
        .find(id)
        .select((comments::author_id, comments::deleted, comments::snippet_id))
        .first::<(i64, bool, Uuid)>(conn)
        .await?;
    let snippet = snippet_ctx(conn, snippet_id).await?;
    Ok(CommentCtx {
        author_id,
        deleted,
        place_id: snippet.place_id,
    })
}

fn validate(body: &str) -> AppResult<String> {
    let body = body.trim();
    if body.is_empty() || body.chars().count() > MAX_COMMENT {
        return Err(AppError::Validation(format!(
            "Comments are 1–{MAX_COMMENT} characters."
        )));
    }
    Ok(body.to_owned())
}

// ------------------------------------------------------------------ list

#[derive(Deserialize)]
pub struct ListQuery {
    /// Load the replies to this comment instead of the top-level comments.
    parent: Option<Uuid>,
    cursor: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
pub struct Comment {
    id: Uuid,
    /// `null` once the comment is deleted.
    author: Option<String>,
    body: Option<String>,
    deleted: bool,
    score: i32,
    replies: i64,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
    my_vote: Option<i16>,
}

#[derive(Serialize)]
pub struct CommentPage {
    items: Vec<Comment>,
    next: Option<String>,
}

type Row = (
    Uuid,
    String,
    String,
    bool,
    i32,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
);

/// `GET /snippets/{id}/comments`: best first (score, then oldest).
pub async fn list(
    State(state): State<AppState>,
    Path(snippet_id): Path<Uuid>,
    Query(q): Query<ListQuery>,
    viewer: Option<AuthUser>,
) -> AppResult<Json<CommentPage>> {
    let limit = q.limit.unwrap_or(25).clamp(1, 100);
    let mut conn = state.db.get().await?;
    snippet_ctx(&mut conn, snippet_id).await?;

    let mut query = comments::table
        .inner_join(users::table)
        .filter(comments::snippet_id.eq(snippet_id))
        .order((comments::score.desc(), comments::id.asc()))
        .select((
            comments::id,
            users::display_name,
            comments::body,
            comments::deleted,
            comments::score,
            comments::created_at,
            comments::edited_at,
        ))
        .limit(limit + 1)
        .into_boxed();
    query = match q.parent {
        Some(parent) => query.filter(comments::parent_id.eq(parent)),
        None => query.filter(comments::parent_id.is_null()),
    };
    if let Some(cursor) = &q.cursor {
        let bad = || AppError::BadRequest("Invalid cursor.".into());
        let (score, id) = cursor.split_once('~').ok_or_else(bad)?;
        let score: i32 = score.parse().map_err(|_| bad())?;
        let id: Uuid = id.parse().map_err(|_| bad())?;
        query = query
            .filter(comments::score.le(score))
            .filter(comments::score.lt(score).or(comments::id.gt(id)));
    }
    let mut rows: Vec<Row> = query.load(&mut conn).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| format!("{}~{}", r.4, r.0))
    } else {
        None
    };

    let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let replies: HashMap<Uuid, i64> = comments::table
        .filter(comments::snippet_id.eq(snippet_id))
        .filter(comments::parent_id.eq_any(&ids))
        .group_by(comments::parent_id)
        .select((comments::parent_id, count_star()))
        .load::<(Option<Uuid>, i64)>(&mut conn)
        .await?
        .into_iter()
        .filter_map(|(p, n)| p.map(|p| (p, n)))
        .collect();
    let mine: HashMap<Uuid, i16> = match &viewer {
        Some(user) => comment_votes::table
            .filter(comment_votes::user_id.eq(user.id))
            .filter(comment_votes::comment_id.eq_any(&ids))
            .select((comment_votes::comment_id, comment_votes::value))
            .load::<(Uuid, i16)>(&mut conn)
            .await?
            .into_iter()
            .collect(),
        None => HashMap::new(),
    };

    let items = rows
        .into_iter()
        .map(
            |(id, author, body, deleted, score, created_at, edited_at)| Comment {
                author: (!deleted).then_some(author),
                body: (!deleted).then_some(body),
                replies: replies.get(&id).copied().unwrap_or(0),
                my_vote: mine.get(&id).copied(),
                id,
                deleted,
                score,
                created_at,
                edited_at,
            },
        )
        .collect();
    Ok(Json(CommentPage { items, next }))
}

// ------------------------------------------------------------------ post

#[derive(Deserialize)]
pub struct NewComment {
    body: String,
    /// Reply to this comment (it must be on the same part).
    parent_id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct Posted {
    id: Uuid,
}

/// `POST /snippets/{id}/comments`. Notifies the parent comment's author, or for a top-level
/// comment the part's author (never yourself).
pub async fn create(
    State(state): State<AppState>,
    Path(snippet_id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<NewComment>,
) -> AppResult<(StatusCode, Json<Posted>)> {
    user.require_writer()?;
    let text = validate(&body.body)?;
    let mut conn = state.db.get().await?;
    let snippet = snippet_ctx(&mut conn, snippet_id).await?;
    rules::ensure_not_banned(&mut conn, snippet.place_id, user.id).await?;

    let (notify_id, kind) = match body.parent_id {
        None => (snippet.author_id, Kind::SnippetComment),
        Some(parent) => {
            let found = comments::table
                .find(parent)
                .filter(comments::snippet_id.eq(snippet_id))
                .select((comments::author_id, comments::deleted))
                .first::<(i64, bool)>(&mut conn)
                .await
                .optional()?;
            match found {
                None => {
                    return Err(AppError::Validation(
                        "That comment isn't on this part.".into(),
                    ));
                }
                Some((_, true)) => {
                    return Err(AppError::Conflict(
                        "You can't reply to a deleted comment.".into(),
                    ));
                }
                Some((author, false)) => (author, Kind::CommentReply),
            }
        }
    };

    let excerpt: String = text.chars().take(140).collect();
    let id = conn
        .transaction(async |conn| {
            let id: Uuid = diesel::insert_into(comments::table)
                .values((
                    comments::snippet_id.eq(snippet_id),
                    comments::parent_id.eq(body.parent_id),
                    comments::author_id.eq(user.id),
                    comments::body.eq(&text),
                ))
                .returning(comments::id)
                .get_result(conn)
                .await?;
            if notify_id != user.id {
                notifications::notify(
                    conn,
                    notify_id,
                    kind,
                    json!({
                        "story": snippet.story_id,
                        "snippet": snippet_id,
                        "comment": id,
                        "by": user.username,
                        "excerpt": excerpt,
                    }),
                )
                .await?;
            }
            Ok::<_, AppError>(id)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(Posted { id })))
}

// ------------------------------------------------------------------ edit & delete

#[derive(Deserialize)]
pub struct Edit {
    body: String,
}

async fn edit(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<Edit>,
) -> AppResult<StatusCode> {
    user.require_writer()?;
    let text = validate(&body.body)?;
    let mut conn = state.db.get().await?;
    let ctx = comment_ctx(&mut conn, id).await?;
    if ctx.author_id != user.id {
        return Err(AppError::Forbidden(
            "You can only edit your own comments.".into(),
        ));
    }
    if ctx.deleted {
        return Err(AppError::Conflict("This comment was deleted.".into()));
    }
    diesel::update(comments::table.find(id))
        .set((comments::body.eq(&text), comments::edited_at.eq(Utc::now())))
        .execute(&mut conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Soft delete: the text is erased but the comment stays as "[deleted]" so replies keep
/// their place in the thread. Authors and moderators with the remove-content permission.
async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let ctx = comment_ctx(&mut conn, id).await?;
    if ctx.author_id != user.id {
        places::access_by_id(&mut conn, ctx.place_id, &user)
            .await?
            .require(REMOVE_CONTENT)?;
    }
    diesel::update(comments::table.find(id))
        .set((comments::deleted.eq(true), comments::body.eq(DELETED_BODY)))
        .execute(&mut conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ votes

#[derive(Deserialize)]
pub struct Vote {
    value: i16,
}

#[derive(Serialize)]
pub struct Score {
    score: i32,
    my_vote: Option<i16>,
}

async fn check_vote(conn: &mut AsyncPgConnection, id: Uuid, user: &AuthUser) -> AppResult<()> {
    user.require_writer()?;
    let ctx = comment_ctx(conn, id).await?;
    if ctx.author_id == user.id {
        return Err(AppError::Forbidden(
            "You can't vote on your own comment.".into(),
        ));
    }
    if ctx.deleted {
        return Err(AppError::Conflict("This comment was deleted.".into()));
    }
    rules::ensure_not_banned(conn, ctx.place_id, user.id).await
}

async fn score(conn: &mut AsyncPgConnection, id: Uuid) -> AppResult<i32> {
    Ok(comments::table
        .find(id)
        .select(comments::score)
        .first(conn)
        .await?)
}

async fn vote(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<Vote>,
) -> AppResult<Json<Score>> {
    if body.value != 1 && body.value != -1 {
        return Err(AppError::Validation("A vote is 1 or -1.".into()));
    }
    let mut conn = state.db.get().await?;
    check_vote(&mut conn, id, &user).await?;
    diesel::insert_into(comment_votes::table)
        .values((
            comment_votes::comment_id.eq(id),
            comment_votes::user_id.eq(user.id),
            comment_votes::value.eq(body.value),
        ))
        .on_conflict((comment_votes::comment_id, comment_votes::user_id))
        .do_update()
        .set(comment_votes::value.eq(excluded(comment_votes::value)))
        .execute(&mut conn)
        .await?;
    Ok(Json(Score {
        score: score(&mut conn, id).await?,
        my_vote: Some(body.value),
    }))
}

async fn unvote(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
) -> AppResult<Json<Score>> {
    let mut conn = state.db.get().await?;
    check_vote(&mut conn, id, &user).await?;
    diesel::delete(
        comment_votes::table
            .filter(comment_votes::comment_id.eq(id))
            .filter(comment_votes::user_id.eq(user.id)),
    )
    .execute(&mut conn)
    .await?;
    Ok(Json(Score {
        score: score(&mut conn, id).await?,
        my_vote: None,
    }))
}
