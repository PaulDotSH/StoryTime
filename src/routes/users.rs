use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use serde::Serialize;

use crate::AppState;
use crate::auth::Role;
use crate::db::lower;
use crate::db::schema::{badges, places, user_badges, users};
use crate::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/{username}", get(profile))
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
        .select((
            users::id,
            users::username,
            users::role,
            users::karma,
            users::created_at,
        ))
        .first::<(i64, String, Role, i32, DateTime<Utc>)>(&mut conn)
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
        badges,
        owned_places,
    }))
}
