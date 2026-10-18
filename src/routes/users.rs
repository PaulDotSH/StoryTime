//! Public profiles: who someone is, what they've earned, and what they've written.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::{Bool, Int4};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, Role};
use crate::db::lower;
use crate::db::schema::{badges, comments, places, snippets, stories, user_badges, users};
use crate::error::AppResult;
use crate::routes::feed::{self, FeedPage};

#[diesel::declare_sql_function]
extern "SQL" {
    fn left(s: diesel::sql_types::Text, n: Int4) -> diesel::sql_types::Text;
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/{username}", get(profile))
        .route("/{username}/stories", get(user_stories))
        .route("/{username}/snippets", get(user_snippets))
        .route("/{username}/comments", get(user_comments))
}

async fn user_id(conn: &mut AsyncPgConnection, username: &str) -> AppResult<i64> {
    Ok(users::table
        .filter(lower(users::username).eq(lower(username)))
        .filter(users::deleted_at.is_null())
        .select(users::id)
        .first(conn)
        .await?)
}

#[derive(Queryable, Serialize)]
pub struct EarnedBadge {
    id: i16,
    name: String,
    image: String,
    description: String,
    color: String,
    earned_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct Profile {
    username: String,
    is_admin: bool,
    karma: i32,
    created_at: DateTime<Utc>,
    /// Stories started (excluding removed ones).
    stories: i64,
    /// Parts that became canon, openings included.
    canon_parts: i64,
    badges: Vec<EarnedBadge>,
    owned_places: Vec<String>,
}

async fn profile(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> AppResult<Json<Profile>> {
    let mut conn = state.db.get().await?;
    let (user_id, username, role, karma, created_at) = users::table
        .filter(lower(users::username).eq(lower(&username)))
        .filter(users::deleted_at.is_null())
        .select((
            users::id,
            users::username,
            users::role,
            users::karma,
            users::created_at,
        ))
        .first::<(i64, String, Role, i32, DateTime<Utc>)>(&mut conn)
        .await?;

    let story_count = stories::table
        .filter(stories::author_id.eq(user_id))
        .filter(sql::<Bool>("stories.status IN (0, 1, 2)"))
        .count()
        .get_result(&mut conn)
        .await?;
    let canon_parts = snippets::table
        .filter(snippets::author_id.eq(user_id))
        .filter(sql::<Bool>("snippets.is_canon AND snippets.status = 0"))
        .count()
        .get_result(&mut conn)
        .await?;
    let badges = user_badges::table
        .inner_join(badges::table)
        .filter(user_badges::user_id.eq(user_id))
        .order(user_badges::earned_at)
        .select((
            badges::id,
            badges::name,
            badges::image,
            badges::description,
            badges::color,
            user_badges::earned_at,
        ))
        .load(&mut conn)
        .await?;
    let owned_places = places::table
        .filter(places::owner_id.eq(user_id))
        .order(places::slug)
        .select(places::slug)
        .load(&mut conn)
        .await?;

    Ok(Json(Profile {
        username,
        is_admin: role == Role::Admin,
        karma,
        created_at,
        stories: story_count,
        canon_parts,
        badges,
        owned_places,
    }))
}

#[derive(Deserialize)]
pub struct PageQuery {
    /// The `next` value from the previous page.
    cursor: Option<Uuid>,
    limit: Option<i64>,
}

fn limit(q: &PageQuery) -> i64 {
    q.limit.unwrap_or(25).clamp(1, 50)
}

/// Splits off the extra row fetched to detect a next page.
fn paginate<T>(mut rows: Vec<T>, limit: i64, id: impl Fn(&T) -> Uuid) -> (Vec<T>, Option<Uuid>) {
    if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        let next = rows.last().map(&id);
        (rows, next)
    } else {
        (rows, None)
    }
}

async fn user_stories(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Query(q): Query<PageQuery>,
    viewer: Option<AuthUser>,
) -> AppResult<Json<FeedPage>> {
    let mut conn = state.db.get().await?;
    let author = user_id(&mut conn, &username).await?;
    let own = viewer.is_some_and(|v| v.id == author);
    let cursor = q.cursor.map(|c| c.to_string());
    Ok(Json(
        feed::by_author(&mut conn, author, own, cursor.as_deref(), q.limit).await?,
    ))
}

#[derive(Serialize)]
pub struct WrittenPart {
    id: Uuid,
    story_id: Uuid,
    story_title: String,
    place: String,
    /// 1-based part number within the story.
    part: i16,
    excerpt: String,
    score: i32,
    is_canon: bool,
    is_final: bool,
    comments: i32,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct PartsPage {
    items: Vec<WrittenPart>,
    next: Option<Uuid>,
}

/// Everything someone wrote that's still visible: canon parts and continuations, newest first.
async fn user_snippets(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Query(q): Query<PageQuery>,
) -> AppResult<Json<PartsPage>> {
    let limit = limit(&q);
    let mut conn = state.db.get().await?;
    let author = user_id(&mut conn, &username).await?;
    let mut query = snippets::table
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .inner_join(places::table.on(places::id.eq(stories::place_id)))
        .filter(snippets::author_id.eq(author))
        .filter(sql::<Bool>(
            "snippets.status = 0 AND stories.status IN (0, 1, 2)",
        ))
        .order(snippets::id.desc())
        .select((
            snippets::id,
            stories::id,
            stories::title,
            places::slug,
            snippets::depth,
            left(snippets::body, 280),
            snippets::score,
            snippets::is_canon,
            snippets::is_final,
            snippets::comment_count,
            snippets::created_at,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(cursor) = q.cursor {
        query = query.filter(snippets::id.lt(cursor));
    }
    type Row = (
        Uuid,
        Uuid,
        String,
        String,
        i16,
        String,
        i32,
        bool,
        bool,
        i32,
        DateTime<Utc>,
    );
    let rows: Vec<Row> = query.load(&mut conn).await?;
    let (rows, next) = paginate(rows, limit, |r| r.0);
    let items = rows
        .into_iter()
        .map(
            |(
                id,
                story_id,
                story_title,
                place,
                depth,
                excerpt,
                score,
                is_canon,
                is_final,
                comments,
                created_at,
            )| {
                WrittenPart {
                    id,
                    story_id,
                    story_title,
                    place,
                    part: depth + 1,
                    excerpt,
                    score,
                    is_canon,
                    is_final,
                    comments,
                    created_at,
                }
            },
        )
        .collect();
    Ok(Json(PartsPage { items, next }))
}

#[derive(Serialize)]
pub struct WrittenComment {
    id: Uuid,
    snippet_id: Uuid,
    story_id: Uuid,
    story_title: String,
    body: String,
    score: i32,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct CommentsPage {
    items: Vec<WrittenComment>,
    next: Option<Uuid>,
}

type CommentRow = (Uuid, Uuid, Uuid, String, String, i32, DateTime<Utc>);

async fn user_comments(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Query(q): Query<PageQuery>,
) -> AppResult<Json<CommentsPage>> {
    let limit = limit(&q);
    let mut conn = state.db.get().await?;
    let author = user_id(&mut conn, &username).await?;
    let mut query = comments::table
        .inner_join(snippets::table.on(snippets::id.eq(comments::snippet_id)))
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .filter(comments::author_id.eq(author))
        .filter(sql::<Bool>(
            "NOT comments.deleted AND snippets.status = 0 AND stories.status IN (0, 1, 2)",
        ))
        .order(comments::id.desc())
        .select((
            comments::id,
            snippets::id,
            stories::id,
            stories::title,
            comments::body,
            comments::score,
            comments::created_at,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(cursor) = q.cursor {
        query = query.filter(comments::id.lt(cursor));
    }
    let rows: Vec<CommentRow> = query.load(&mut conn).await?;
    let (rows, next) = paginate(rows, limit, |r| r.0);
    let items = rows
        .into_iter()
        .map(
            |(id, snippet_id, story_id, story_title, body, score, created_at)| WrittenComment {
                id,
                snippet_id,
                story_id,
                story_title,
                body,
                score,
                created_at,
            },
        )
        .collect();
    Ok(Json(CommentsPage { items, next }))
}
