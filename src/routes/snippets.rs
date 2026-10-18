use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use diesel::prelude::*;
use diesel::sql_types::{Int8, Text, Uuid as SqlUuid};
use diesel::upsert::excluded;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::schema::{snippet_votes, snippets, stories};
use crate::error::{AppError, AppResult};
use crate::stories::{self as rules, Status};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/{id}", patch(edit).delete(remove))
        .route("/{id}/vote", put(vote).delete(unvote))
        .route(
            "/{id}/comments",
            get(crate::routes::comments::list).post(crate::routes::comments::create),
        )
}

/// What a snippet is, relative to its story right now.
struct Snippet {
    author_id: i64,
    place_id: i64,
    /// Canon, or a visible candidate in the open round.
    votable: bool,
    is_canon: bool,
}

async fn load(conn: &mut AsyncPgConnection, id: Uuid) -> AppResult<Snippet> {
    let (author_id, is_canon, parent_id, status, place_id, story_status, tip) = snippets::table
        .inner_join(stories::table.on(stories::id.eq(snippets::story_id)))
        .filter(snippets::id.eq(id))
        .select((
            snippets::author_id,
            snippets::is_canon,
            snippets::parent_id,
            snippets::status,
            stories::place_id,
            stories::status,
            stories::canon_tip,
        ))
        .first::<(i64, bool, Option<Uuid>, i16, i64, i16, Option<Uuid>)>(conn)
        .await?;
    let story = Status::from_db(story_status);
    if status != 0 || story == Status::Removed {
        return Err(AppError::NotFound);
    }
    let candidate = story == Status::Open && parent_id.is_some() && parent_id == tip;
    Ok(Snippet {
        author_id,
        place_id,
        votable: is_canon || candidate,
        is_canon,
    })
}

#[derive(Deserialize)]
pub struct Edit {
    body: String,
}

#[derive(diesel::QueryableByName)]
struct Edited {
    #[diesel(sql_type = SqlUuid)]
    #[allow(dead_code)]
    id: Uuid,
}

/// Authors can edit a candidate until it becomes canon; the opening stays editable until
/// the first round closes. The UI shows `edited_at` so voters can tell the text changed.
async fn edit(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<Edit>,
) -> AppResult<StatusCode> {
    user.require_writer()?;
    let text = rules::validate_body(&body.body)?;
    let mut conn = state.db.get().await?;
    let edited = diesel::sql_query(
        "UPDATE snippets sn SET body = $3, edited_at = now()
         FROM stories st
         WHERE sn.id = $1 AND sn.author_id = $2 AND sn.status = 0
           AND st.id = sn.story_id AND st.status = 0
           AND ((NOT sn.is_canon AND sn.parent_id = st.canon_tip)
                OR (sn.depth = 0 AND st.canon_depth = 0))
         RETURNING sn.id",
    )
    .bind::<SqlUuid, _>(id)
    .bind::<Int8, _>(user.id)
    .bind::<Text, _>(&text)
    .get_result::<Edited>(&mut conn)
    .await
    .optional()?;
    if edited.is_some() {
        return Ok(StatusCode::NO_CONTENT);
    }

    // Explain why not.
    let snippet = load(&mut conn, id).await?;
    if snippet.author_id != user.id {
        return Err(AppError::Forbidden(
            "You can only edit your own writing.".into(),
        ));
    }
    Err(AppError::Conflict(if snippet.is_canon {
        "This part is canon now, so it can't be edited.".into()
    } else {
        "Its round has closed, so it can't be edited.".into()
    }))
}

/// Authors can withdraw their candidate from the open round. Removal by moderators comes
/// with the moderation tools.
async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let snippet = load(&mut conn, id).await?;
    if snippet.author_id != user.id {
        return Err(AppError::Forbidden(
            "You can only delete your own writing.".into(),
        ));
    }
    if snippet.is_canon || !snippet.votable {
        return Err(AppError::Conflict(
            "Only continuations in an open round can be deleted.".into(),
        ));
    }
    diesel::update(snippets::table.find(id))
        .set(snippets::status.eq(2))
        .execute(&mut conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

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
    let snippet = load(conn, id).await?;
    if snippet.author_id == user.id {
        return Err(AppError::Forbidden(
            "You can't vote on your own writing.".into(),
        ));
    }
    if !snippet.votable {
        return Err(AppError::Conflict("Voting on this part has closed.".into()));
    }
    rules::ensure_not_banned(conn, snippet.place_id, user.id).await
}

async fn current_score(conn: &mut AsyncPgConnection, id: Uuid) -> AppResult<i32> {
    Ok(snippets::table
        .find(id)
        .select(snippets::score)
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
    // The trigger applies the delta (0, ±1 or ±2) to the snippet, karma and story score.
    diesel::insert_into(snippet_votes::table)
        .values((
            snippet_votes::snippet_id.eq(id),
            snippet_votes::user_id.eq(user.id),
            snippet_votes::value.eq(body.value),
        ))
        .on_conflict((snippet_votes::snippet_id, snippet_votes::user_id))
        .do_update()
        .set(snippet_votes::value.eq(excluded(snippet_votes::value)))
        .execute(&mut conn)
        .await?;
    let score = current_score(&mut conn, id).await?;
    Ok(Json(Score {
        score,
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
        snippet_votes::table
            .filter(snippet_votes::snippet_id.eq(id))
            .filter(snippet_votes::user_id.eq(user.id)),
    )
    .execute(&mut conn)
    .await?;
    let score = current_score(&mut conn, id).await?;
    Ok(Json(Score {
        score,
        my_vote: None,
    }))
}
