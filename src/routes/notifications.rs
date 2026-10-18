use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::schema::notifications;
use crate::error::{AppError, AppResult};
use crate::notifications::Kind;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list))
        .route("/unread-count", get(unread_count))
        .route("/read", post(mark))
}

#[derive(Queryable, Serialize)]
pub struct Notification {
    id: i64,
    kind: Kind,
    data: serde_json::Value,
    read_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct Page {
    items: Vec<Notification>,
    /// Pass as `?before=` to get the next (older) page. `null` when there are no more.
    next: Option<i64>,
}

#[derive(Deserialize)]
pub struct ListQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> AppResult<Json<Page>> {
    let limit = q.limit.unwrap_or(30).clamp(1, 50);
    let mut conn = state.db.get().await?;
    let mut query = notifications::table
        .filter(notifications::user_id.eq(user.id))
        .order(notifications::id.desc())
        .select((
            notifications::id,
            notifications::kind,
            notifications::data,
            notifications::read_at,
            notifications::created_at,
        ))
        .limit(limit + 1)
        .into_boxed();
    if let Some(before) = q.before {
        query = query.filter(notifications::id.lt(before));
    }
    let mut items: Vec<Notification> = query.load(&mut conn).await?;
    let next = if items.len() as i64 > limit {
        items.truncate(limit as usize);
        items.last().map(|n| n.id)
    } else {
        None
    };
    Ok(Json(Page { items, next }))
}

#[derive(Serialize)]
pub struct UnreadCount {
    count: i64,
}

async fn unread_count(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<UnreadCount>> {
    let mut conn = state.db.get().await?;
    let count = notifications::table
        .filter(notifications::user_id.eq(user.id))
        .filter(notifications::read_at.is_null())
        .count()
        .get_result(&mut conn)
        .await?;
    Ok(Json(UnreadCount { count }))
}

#[derive(Deserialize)]
pub struct Mark {
    /// Specific notifications, or omit and set `all` to mark everything.
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    all: bool,
    /// `false` marks them unread again.
    #[serde(default = "yes")]
    read: bool,
}

fn yes() -> bool {
    true
}

async fn mark(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<Mark>,
) -> AppResult<StatusCode> {
    if body.ids.is_empty() && !body.all {
        return Err(AppError::BadRequest(
            "Pass `ids` or set `all` to true.".into(),
        ));
    }
    if body.ids.len() > 200 {
        return Err(AppError::BadRequest(
            "Mark at most 200 notifications at a time.".into(),
        ));
    }
    let read_at = body.read.then(Utc::now);
    let mut conn = state.db.get().await?;
    let mut target = diesel::update(notifications::table)
        .filter(notifications::user_id.eq(user.id))
        .into_boxed();
    if !body.all {
        target = target.filter(notifications::id.eq_any(&body.ids));
    }
    target
        .set(notifications::read_at.eq(read_at))
        .execute(&mut conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
