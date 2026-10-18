//! GDPR: personal-data export and account deletion for the signed-in user.
//!
//! Deletion anonymizes the account instead of removing the row, so stories, parts and comments
//! keep their shape and show "[deleted]" as the author (`users.display_name`). Places the user
//! owns are handed to the `storytime` system account. Their votes are deleted, and the vote
//! triggers take them back out of scores and karma.

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::CookieJar;
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{self, AuthUser, Role};
use crate::db::schema::{
    badges, comment_votes, comments, email_tokens, notifications, place_bans, place_moderators,
    places, pp_ledger, sessions, snippet_votes, snippets, stories, user_badges, users,
};
use crate::error::{AppError, AppResult};
use crate::notifications::Kind;
use crate::routes::me::{Reason, check_password};
use crate::stories::{self as story_rules, Status};

// ------------------------------------------------------------------ export

#[derive(Serialize)]
struct Export {
    exported_at: DateTime<Utc>,
    profile: Profile,
    owned_places: Vec<String>,
    stories: Vec<ExportStory>,
    parts: Vec<ExportPart>,
    comments: Vec<ExportComment>,
    votes: Votes,
    badges: Vec<ExportBadge>,
    plot_points_ledger: Vec<ExportEntry>,
    notifications: Vec<ExportNotification>,
}

#[derive(Queryable, Serialize)]
struct Profile {
    id: i64,
    username: String,
    email: String,
    role: Role,
    karma: i32,
    plot_points: i32,
    banned_until: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportStory {
    id: Uuid,
    place: String,
    title: String,
    status: Status,
    parts: i16,
    score: i32,
    created_at: Option<DateTime<Utc>>,
    last_activity_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum PartStatus {
    Visible,
    Pending,
    Removed,
    Redacted,
}

#[derive(Serialize)]
struct ExportPart {
    id: Uuid,
    story_id: Uuid,
    parent_id: Option<Uuid>,
    depth: i16,
    body: String,
    is_canon: bool,
    is_final: bool,
    status: PartStatus,
    score: i32,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
}

#[derive(Queryable, Serialize)]
struct ExportComment {
    id: Uuid,
    part_id: Uuid,
    parent_id: Option<Uuid>,
    body: String,
    deleted: bool,
    score: i32,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct Votes {
    parts: Vec<PartVote>,
    comments: Vec<CommentVote>,
}

#[derive(Queryable, Serialize)]
struct PartVote {
    part_id: Uuid,
    value: i16,
    created_at: DateTime<Utc>,
}

#[derive(Queryable, Serialize)]
struct CommentVote {
    comment_id: Uuid,
    value: i16,
}

#[derive(Queryable, Serialize)]
struct ExportBadge {
    id: i16,
    name: String,
    earned_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct ExportEntry {
    id: i64,
    delta: i32,
    reason: Reason,
    #[serde(rename = "ref")]
    reference: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Queryable, Serialize)]
struct ExportNotification {
    id: i64,
    kind: Kind,
    data: serde_json::Value,
    read_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

type StoryRow = (Uuid, String, String, i16, i16, i32, DateTime<Utc>);
type PartRow = (
    Uuid,
    Uuid,
    Option<Uuid>,
    i16,
    String,
    bool,
    bool,
    i16,
    i32,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
);
type EntryRow = (i64, i32, i16, Option<String>, DateTime<Utc>);

/// Everything stored about the signed-in user, as a JSON download.
pub async fn export(State(state): State<AppState>, user: AuthUser) -> AppResult<impl IntoResponse> {
    let mut conn = state.db.get().await?;
    let id = user.id;

    let profile = users::table
        .find(id)
        .select((
            users::id,
            users::username,
            users::email,
            users::role,
            users::karma,
            users::plot_points,
            users::banned_until,
            users::created_at,
        ))
        .first::<Profile>(&mut conn)
        .await?;
    let owned_places = places::table
        .filter(places::owner_id.eq(id))
        .order(places::slug)
        .select(places::slug)
        .load(&mut conn)
        .await?;
    let stories = stories::table
        .inner_join(places::table)
        .filter(stories::author_id.eq(id))
        .order(stories::id)
        .select((
            stories::id,
            places::slug,
            stories::title,
            stories::status,
            stories::canon_depth,
            stories::score,
            stories::last_activity_at,
        ))
        .load::<StoryRow>(&mut conn)
        .await?
        .into_iter()
        .map(
            |(id, place, title, status, depth, score, last_activity_at)| ExportStory {
                id,
                place,
                title,
                status: Status::from_db(status),
                parts: depth + 1,
                score,
                created_at: story_rules::created_at(id),
                last_activity_at,
            },
        )
        .collect();
    let parts = snippets::table
        .filter(snippets::author_id.eq(id))
        .order(snippets::id)
        .select((
            snippets::id,
            snippets::story_id,
            snippets::parent_id,
            snippets::depth,
            snippets::body,
            snippets::is_canon,
            snippets::is_final,
            snippets::status,
            snippets::score,
            snippets::created_at,
            snippets::edited_at,
        ))
        .load::<PartRow>(&mut conn)
        .await?
        .into_iter()
        .map(
            |(
                id,
                story_id,
                parent_id,
                depth,
                body,
                is_canon,
                is_final,
                status,
                score,
                created_at,
                edited_at,
            )| {
                ExportPart {
                    id,
                    story_id,
                    parent_id,
                    depth,
                    body,
                    is_canon,
                    is_final,
                    status: match status {
                        0 => PartStatus::Visible,
                        1 => PartStatus::Pending,
                        3 => PartStatus::Redacted,
                        _ => PartStatus::Removed,
                    },
                    score,
                    created_at,
                    edited_at,
                }
            },
        )
        .collect();
    let comments = comments::table
        .filter(comments::author_id.eq(id))
        .order(comments::id)
        .select((
            comments::id,
            comments::snippet_id,
            comments::parent_id,
            comments::body,
            comments::deleted,
            comments::score,
            comments::created_at,
            comments::edited_at,
        ))
        .load::<ExportComment>(&mut conn)
        .await?;
    let part_votes = snippet_votes::table
        .filter(snippet_votes::user_id.eq(id))
        .order(snippet_votes::created_at)
        .select((
            snippet_votes::snippet_id,
            snippet_votes::value,
            snippet_votes::created_at,
        ))
        .load::<PartVote>(&mut conn)
        .await?;
    let comment_votes = comment_votes::table
        .filter(comment_votes::user_id.eq(id))
        .order(comment_votes::comment_id)
        .select((comment_votes::comment_id, comment_votes::value))
        .load::<CommentVote>(&mut conn)
        .await?;
    let badges = user_badges::table
        .inner_join(badges::table)
        .filter(user_badges::user_id.eq(id))
        .order(user_badges::earned_at)
        .select((badges::id, badges::name, user_badges::earned_at))
        .load::<ExportBadge>(&mut conn)
        .await?;
    let plot_points_ledger = pp_ledger::table
        .filter(pp_ledger::user_id.eq(id))
        .order(pp_ledger::id)
        .select((
            pp_ledger::id,
            pp_ledger::delta,
            pp_ledger::reason,
            pp_ledger::ref_,
            pp_ledger::created_at,
        ))
        .load::<EntryRow>(&mut conn)
        .await?
        .into_iter()
        .map(|(id, delta, reason, reference, created_at)| ExportEntry {
            id,
            delta,
            reason: Reason::from_db(reason),
            reference,
            created_at,
        })
        .collect();
    let notifications = notifications::table
        .filter(notifications::user_id.eq(id))
        .order(notifications::id)
        .select((
            notifications::id,
            notifications::kind,
            notifications::data,
            notifications::read_at,
            notifications::created_at,
        ))
        .load::<ExportNotification>(&mut conn)
        .await?;

    let filename = format!(
        "attachment; filename=\"storytime-{}-{}.json\"",
        profile.username,
        Utc::now().format("%Y-%m-%d")
    );
    let body = Export {
        exported_at: Utc::now(),
        profile,
        owned_places,
        stories,
        parts,
        comments,
        votes: Votes {
            parts: part_votes,
            comments: comment_votes,
        },
        badges,
        plot_points_ledger,
        notifications,
    };
    Ok((
        [
            (header::CONTENT_DISPOSITION, filename),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        Json(body),
    ))
}

// ------------------------------------------------------------------ deletion

/// Owner of the places a deleted user leaves behind (created by the seed migration).
const SYSTEM_ACCOUNT: &str = "storytime";
/// What other people's notifications show instead of a deleted user's name.
const DELETED_NAME: &str = "[deleted]";

#[derive(Deserialize)]
pub struct DeleteAccount {
    password: String,
}

/// Anonymizes the account and signs it out everywhere. Writing stays, credited to "[deleted]";
/// owned places go to the system account. Kept: the PlotPoints ledger (purchase records).
pub async fn delete(
    State(state): State<AppState>,
    jar: CookieJar,
    user: AuthUser,
    Json(body): Json<DeleteAccount>,
) -> AppResult<(StatusCode, CookieJar)> {
    check_password(&state, user.id, body.password).await?;
    let id = user.id;

    let mut conn = state.db.get().await?;
    conn.transaction(async |conn| {
        let username: String = users::table
            .find(id)
            .filter(users::deleted_at.is_null())
            .select(users::username)
            .for_update()
            .first(conn)
            .await?;
        let system: i64 = users::table
            .filter(users::username.eq(SYSTEM_ACCOUNT))
            .select(users::id)
            .first(conn)
            .await?;
        if system == id {
            return Err(AppError::Forbidden(
                "The system account can't be deleted.".into(),
            ));
        }

        diesel::update(places::table.filter(places::owner_id.eq(id)))
            .set(places::owner_id.eq(system))
            .execute(conn)
            .await?;
        // Row-by-row deletes fire the vote triggers, which take the votes back out of scores
        // and the authors' karma.
        diesel::delete(snippet_votes::table.filter(snippet_votes::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(comment_votes::table.filter(comment_votes::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(sessions::table.filter(sessions::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(email_tokens::table.filter(email_tokens::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(notifications::table.filter(notifications::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(place_moderators::table.filter(place_moderators::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(place_bans::table.filter(place_bans::user_id.eq(id)))
            .execute(conn)
            .await?;
        diesel::delete(user_badges::table.filter(user_badges::user_id.eq(id)))
            .execute(conn)
            .await?;
        // Other people's notifications name them as a comment author ("by") or as the
        // previous owner of a place ("from").
        diesel::sql_query(
            "UPDATE notifications SET data = data || jsonb_build_object('by', $2::text)
                 WHERE data->>'by' = $1",
        )
        .bind::<Text, _>(&username)
        .bind::<Text, _>(DELETED_NAME)
        .execute(conn)
        .await?;
        diesel::sql_query(
            "UPDATE notifications SET data = data || jsonb_build_object('from', $2::text)
                 WHERE data->>'from' = $1",
        )
        .bind::<Text, _>(&username)
        .bind::<Text, _>(DELETED_NAME)
        .execute(conn)
        .await?;

        // `deleted_<id>` can't collide: registration rejects the `deleted_` prefix.
        diesel::sql_query(
            "UPDATE users SET username = 'deleted_' || id,
                              email = 'deleted-' || id || '@deleted.invalid',
                              pw_hash = '!',
                              role = 1,
                              banned_until = NULL,
                              deleted_at = now()
                 WHERE id = $1",
        )
        .bind::<BigInt, _>(id)
        .execute(conn)
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    drop(conn);

    state.sessions.forget_user(id);
    let jar = jar.add(auth::clear_session_cookie(state.config.cookie_secure));
    Ok((StatusCode::NO_CONTENT, jar))
}
