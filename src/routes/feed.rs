//! Story lists: the global feed and per-place feeds, with keyset pagination.
//!
//! Each sort order has a matching partial index (migration `..._feeds`) and its cursor is a
//! row comparison against that index's columns, so every page is a range scan, never an OFFSET.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Utc};
use diesel::dsl::{count_star, sql};
use diesel::prelude::*;
use diesel::sql_types::{Bool, Double, Int4, Timestamptz, Uuid as SqlUuid};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::db::lower;
use crate::db::schema::{places, snippets, stories, story_tags, tags, users};
use crate::error::{AppError, AppResult};
use crate::stories::{MAX_PARTS, Status, canon_snippet, finished, listed, open, visible_snippet};

#[diesel::declare_sql_function]
extern "SQL" {
    fn left(s: diesel::sql_types::Text, n: Int4) -> diesel::sql_types::Text;
}

const EXCERPT_CHARS: i32 = 280;

#[derive(Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Hot,
    New,
    Top,
    /// Open stories whose round closes soonest.
    Closing,
    /// Finished stories, most recently completed first.
    Finished,
}

#[derive(Deserialize)]
pub struct FeedQuery {
    #[serde(default)]
    sort: Sort,
    /// Tag name (place feeds only).
    tag: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
pub struct StoryCard {
    id: Uuid,
    title: String,
    place: String,
    author: String,
    status: Status,
    parts: i16,
    max_parts: i16,
    next_canon_at: Option<DateTime<Utc>>,
    score: i32,
    comments: i32,
    excerpt: String,
    /// Continuations competing in the open round.
    candidates: i64,
    tags: Vec<String>,
}

#[derive(Serialize)]
pub struct FeedPage {
    items: Vec<StoryCard>,
    next: Option<String>,
}

#[derive(Queryable)]
struct Row {
    id: Uuid,
    title: String,
    place: String,
    author: String,
    status: i16,
    canon_depth: i16,
    canon_tip: Option<Uuid>,
    next_canon_at: Option<DateTime<Utc>>,
    score: i32,
    hot: f64,
    last_activity_at: DateTime<Utc>,
    comment_count: i32,
}

pub async fn global(
    State(state): State<AppState>,
    Query(q): Query<FeedQuery>,
) -> AppResult<Json<FeedPage>> {
    if q.tag.is_some() {
        return Err(AppError::BadRequest(
            "Tags can only be filtered within a place.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    Ok(Json(load(&mut conn, None, None, &q).await?))
}

pub async fn by_place(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<FeedQuery>,
) -> AppResult<Json<FeedPage>> {
    let mut conn = state.db.get().await?;
    let place_id: i64 = places::table
        .filter(places::slug.eq(&slug))
        .select(places::id)
        .first(&mut conn)
        .await?;
    let tag_id = match &q.tag {
        None => None,
        Some(name) => Some(
            tags::table
                .filter(tags::place_id.eq(place_id))
                .filter(lower(tags::name).eq(name.trim().to_lowercase()))
                .select(tags::id)
                .first::<i32>(&mut conn)
                .await?,
        ),
    };
    Ok(Json(load(&mut conn, Some(place_id), tag_id, &q).await?))
}

fn bad_cursor() -> AppError {
    AppError::BadRequest("Invalid cursor.".into())
}

fn split_cursor(cursor: &str) -> AppResult<(&str, Uuid)> {
    let (value, id) = cursor.split_once('~').ok_or_else(bad_cursor)?;
    Ok((value, id.parse().map_err(|_| bad_cursor())?))
}

fn parse_time(value: &str) -> AppResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| bad_cursor())
}

async fn load(
    conn: &mut AsyncPgConnection,
    place_id: Option<i64>,
    tag_id: Option<i32>,
    q: &FeedQuery,
) -> AppResult<FeedPage> {
    let limit = q.limit.unwrap_or(25).clamp(1, 50);
    let mut query = stories::table
        .inner_join(places::table)
        .inner_join(users::table)
        .select((
            stories::id,
            stories::title,
            places::slug,
            users::display_name,
            stories::status,
            stories::canon_depth,
            stories::canon_tip,
            stories::next_canon_at,
            stories::score,
            stories::hot,
            stories::last_activity_at,
            stories::comment_count,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(place_id) = place_id {
        query = query.filter(stories::place_id.eq(place_id));
    }
    if let Some(tag_id) = tag_id {
        query = query.filter(
            stories::id.eq_any(
                story_tags::table
                    .filter(story_tags::tag_id.eq(tag_id))
                    .select(story_tags::story_id),
            ),
        );
    }

    let cursor = q.cursor.as_deref();
    query = match q.sort {
        Sort::Hot => {
            let mut q = query
                .filter(listed())
                .order((stories::hot.desc(), stories::id.desc()));
            if let Some(c) = cursor {
                let (v, id) = split_cursor(c)?;
                let hot: f64 = v.parse().map_err(|_| bad_cursor())?;
                q = q.filter(
                    sql::<Bool>("(stories.hot, stories.id) < (")
                        .bind::<Double, _>(hot)
                        .sql(", ")
                        .bind::<SqlUuid, _>(id)
                        .sql(")"),
                );
            }
            q
        }
        Sort::New => {
            let mut q = query.filter(listed()).order(stories::id.desc());
            if let Some(c) = cursor {
                q = q.filter(stories::id.lt(c.parse::<Uuid>().map_err(|_| bad_cursor())?));
            }
            q
        }
        Sort::Top => {
            let mut q = query
                .filter(listed())
                .order((stories::score.desc(), stories::id.desc()));
            if let Some(c) = cursor {
                let (v, id) = split_cursor(c)?;
                let score: i32 = v.parse().map_err(|_| bad_cursor())?;
                q = q.filter(
                    sql::<Bool>("(stories.score, stories.id) < (")
                        .bind::<Int4, _>(score)
                        .sql(", ")
                        .bind::<SqlUuid, _>(id)
                        .sql(")"),
                );
            }
            q
        }
        Sort::Closing => {
            let mut q = query
                .filter(open())
                .order((stories::next_canon_at.asc(), stories::id.asc()));
            if let Some(c) = cursor {
                let (v, id) = split_cursor(c)?;
                q = q.filter(
                    sql::<Bool>("(stories.next_canon_at, stories.id) > (")
                        .bind::<Timestamptz, _>(parse_time(v)?)
                        .sql(", ")
                        .bind::<SqlUuid, _>(id)
                        .sql(")"),
                );
            }
            q
        }
        Sort::Finished => {
            let mut q = query
                .filter(finished())
                .order((stories::last_activity_at.desc(), stories::id.desc()));
            if let Some(c) = cursor {
                let (v, id) = split_cursor(c)?;
                q = q.filter(
                    sql::<Bool>("(stories.last_activity_at, stories.id) < (")
                        .bind::<Timestamptz, _>(parse_time(v)?)
                        .sql(", ")
                        .bind::<SqlUuid, _>(id)
                        .sql(")"),
                );
            }
            q
        }
    };

    let mut rows: Vec<Row> = query.load(conn).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| match q.sort {
            Sort::Hot => format!("{}~{}", r.hot, r.id),
            Sort::New => r.id.to_string(),
            Sort::Top => format!("{}~{}", r.score, r.id),
            Sort::Closing => format!(
                "{}~{}",
                r.next_canon_at
                    .unwrap_or_default()
                    .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
                r.id
            ),
            Sort::Finished => format!(
                "{}~{}",
                r.last_activity_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
                r.id
            ),
        })
    } else {
        None
    };
    let items = decorate(conn, rows).await?;
    Ok(FeedPage { items, next })
}

/// Adds excerpts, candidate counts and tags with one indexed query each for the whole page.
async fn decorate(conn: &mut AsyncPgConnection, rows: Vec<Row>) -> AppResult<Vec<StoryCard>> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let open_tips: Vec<Uuid> = rows
        .iter()
        .filter(|r| r.status == 0)
        .filter_map(|r| r.canon_tip)
        .collect();

    let excerpts: HashMap<Uuid, String> = snippets::table
        .filter(snippets::story_id.eq_any(&ids))
        .filter(canon_snippet())
        .filter(snippets::depth.eq(0))
        .select((snippets::story_id, left(snippets::body, EXCERPT_CHARS)))
        .load::<(Uuid, String)>(conn)
        .await?
        .into_iter()
        .collect();
    let candidates: HashMap<Uuid, i64> = if open_tips.is_empty() {
        HashMap::new()
    } else {
        snippets::table
            .filter(snippets::parent_id.eq_any(&open_tips))
            .filter(visible_snippet())
            .group_by(snippets::parent_id)
            .select((snippets::parent_id, count_star()))
            .load::<(Option<Uuid>, i64)>(conn)
            .await?
            .into_iter()
            .filter_map(|(tip, n)| tip.map(|t| (t, n)))
            .collect()
    };
    let mut tag_map: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (story, name) in story_tags::table
        .inner_join(tags::table)
        .filter(story_tags::story_id.eq_any(&ids))
        .order(tags::name)
        .select((story_tags::story_id, tags::name))
        .load::<(Uuid, String)>(conn)
        .await?
    {
        tag_map.entry(story).or_default().push(name);
    }

    Ok(rows
        .into_iter()
        .map(|r| StoryCard {
            excerpt: excerpts.get(&r.id).cloned().unwrap_or_default(),
            candidates: r
                .canon_tip
                .filter(|_| r.status == 0)
                .and_then(|t| candidates.get(&t).copied())
                .unwrap_or(0),
            tags: tag_map.remove(&r.id).unwrap_or_default(),
            id: r.id,
            title: r.title,
            place: r.place,
            author: r.author,
            status: Status::from_db(r.status),
            parts: r.canon_depth + 1,
            max_parts: MAX_PARTS,
            next_canon_at: r.next_canon_at,
            score: r.score,
            comments: r.comment_count,
        })
        .collect())
}

/// A user's own stories for their profile, newest first (`stories_author` index). Includes
/// abandoned stories; pending ones only when the viewer is the author.
pub async fn by_author(
    conn: &mut AsyncPgConnection,
    author_id: i64,
    include_pending: bool,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<FeedPage> {
    let limit = limit.unwrap_or(25).clamp(1, 50);
    let visible = if include_pending {
        sql::<Bool>("stories.status IN (0, 1, 2, 4)")
    } else {
        sql::<Bool>("stories.status IN (0, 1, 2)")
    };
    let mut query = stories::table
        .inner_join(places::table)
        .inner_join(users::table)
        .filter(stories::author_id.eq(author_id))
        .filter(visible)
        .order(stories::id.desc())
        .select((
            stories::id,
            stories::title,
            places::slug,
            users::display_name,
            stories::status,
            stories::canon_depth,
            stories::canon_tip,
            stories::next_canon_at,
            stories::score,
            stories::hot,
            stories::last_activity_at,
            stories::comment_count,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(c) = cursor {
        query = query.filter(stories::id.lt(c.parse::<Uuid>().map_err(|_| bad_cursor())?));
    }
    let mut rows: Vec<Row> = query.load(conn).await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| r.id.to_string())
    } else {
        None
    };
    let items = decorate(conn, rows).await?;
    Ok(FeedPage { items, next })
}
