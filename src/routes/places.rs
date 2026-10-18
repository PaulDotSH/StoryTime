use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::AppState;
use crate::auth::{AuthUser, Role};
use crate::db::lower;
use crate::db::schema::{place_moderators, places, stories, tags, users};
use crate::error::{AppError, AppResult, unique_violation};
use crate::notifications::{self, Kind};
use crate::places::{self as place_access, EDIT_PLACE, MANAGE_TAGS, MIN_PLACE_KARMA};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{slug}", get(show).patch(edit))
        .route("/{slug}/stories", get(crate::routes::feed::by_place))
        .route("/{slug}/transfer", post(transfer))
        .route("/{slug}/tags", post(add_tag))
        .route("/{slug}/tags/{tag_id}", delete(remove_tag))
        .merge(crate::routes::moderation::place_routes())
}

#[derive(Queryable, Serialize)]
pub struct PlaceSummary {
    slug: String,
    description: String,
}

async fn list(State(state): State<AppState>) -> AppResult<Json<Vec<PlaceSummary>>> {
    let mut conn = state.db.get().await?;
    let rows = places::table
        .order(places::slug)
        .select((places::slug, places::description))
        .limit(500)
        .load(&mut conn)
        .await?;
    Ok(Json(rows))
}

#[derive(Queryable, Serialize)]
pub struct Tag {
    id: i32,
    name: String,
}

#[derive(Serialize)]
pub struct PlaceView {
    slug: String,
    description: String,
    rules: String,
    owner: String,
    require_approval: bool,
    created_at: DateTime<Utc>,
    open_stories: i64,
    tags: Vec<Tag>,
    moderators: Vec<String>,
    /// The viewer's permission bitflags here (0 for anonymous visitors and regular members).
    my_perms: i32,
}

async fn show(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    viewer: Option<AuthUser>,
) -> AppResult<Json<PlaceView>> {
    let mut conn = state.db.get().await?;
    let (place_id, description, rules, owner, require_approval, created_at) = places::table
        .inner_join(users::table)
        .filter(places::slug.eq(&slug))
        .select((
            places::id,
            places::description,
            places::rules,
            users::display_name,
            places::require_approval,
            places::created_at,
        ))
        .first::<(i64, String, String, String, bool, DateTime<Utc>)>(&mut conn)
        .await?;

    let open_stories = stories::table
        .filter(stories::place_id.eq(place_id))
        .filter(stories::status.eq(0))
        .count()
        .get_result(&mut conn)
        .await?;
    let tags = tags::table
        .filter(tags::place_id.eq(place_id))
        .order(tags::name)
        .select((tags::id, tags::name))
        .load(&mut conn)
        .await?;
    let moderators = place_moderators::table
        .inner_join(users::table)
        .filter(place_moderators::place_id.eq(place_id))
        .order(users::username)
        .select(users::username)
        .load(&mut conn)
        .await?;
    let my_perms = match &viewer {
        Some(user) => place_access::access(&mut conn, &slug, user).await?.perms,
        None => 0,
    };

    Ok(Json(PlaceView {
        slug,
        description,
        rules,
        owner,
        require_approval,
        created_at,
        open_stories,
        tags,
        moderators,
        my_perms,
    }))
}

#[derive(Deserialize)]
pub struct NewPlace {
    slug: String,
    description: String,
    rules: String,
}

fn validate_text(description: Option<&str>, rules: Option<&str>) -> AppResult<()> {
    if description.is_some_and(|d| d.trim().is_empty() || d.chars().count() > 500) {
        return Err(AppError::Validation(
            "Descriptions are 1–500 characters.".into(),
        ));
    }
    if rules.is_some_and(|r| r.chars().count() > 5000) {
        return Err(AppError::Validation(
            "Rules are at most 5,000 characters.".into(),
        ));
    }
    Ok(())
}

async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<NewPlace>,
) -> AppResult<(StatusCode, Json<PlaceSummary>)> {
    user.require_writer()?;
    let slug = body.slug.trim().to_ascii_lowercase();
    let slug_ok = (3..=32).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !slug_ok {
        return Err(AppError::Validation(
            "Place names are 3–32 characters: lowercase letters, numbers and underscores.".into(),
        ));
    }
    validate_text(Some(&body.description), Some(&body.rules))?;

    let mut conn = state.db.get().await?;
    if user.role != Role::Admin {
        let karma: i32 = users::table
            .find(user.id)
            .select(users::karma)
            .first(&mut conn)
            .await?;
        if karma < MIN_PLACE_KARMA {
            return Err(AppError::Forbidden(format!(
                "You need {MIN_PLACE_KARMA} karma to open a place. You have {karma}."
            )));
        }
    }

    let description = body.description.trim().to_owned();
    let inserted = diesel::insert_into(places::table)
        .values((
            places::slug.eq(&slug),
            places::description.eq(&description),
            places::rules.eq(body.rules.trim()),
            places::owner_id.eq(user.id),
        ))
        .execute(&mut conn)
        .await;
    match inserted {
        Ok(_) => Ok((
            StatusCode::CREATED,
            Json(PlaceSummary { slug, description }),
        )),
        Err(err) if unique_violation(&err) == Some("places_slug_key") => {
            Err(AppError::Conflict("That place name is taken.".into()))
        }
        Err(err) => Err(err.into()),
    }
}

#[derive(Deserialize, AsChangeset)]
#[diesel(table_name = places)]
pub struct EditPlace {
    description: Option<String>,
    rules: Option<String>,
    require_approval: Option<bool>,
}

async fn edit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthUser,
    Json(body): Json<EditPlace>,
) -> AppResult<StatusCode> {
    if body.description.is_none() && body.rules.is_none() && body.require_approval.is_none() {
        return Err(AppError::BadRequest("Nothing to change.".into()));
    }
    validate_text(body.description.as_deref(), body.rules.as_deref())?;

    let mut conn = state.db.get().await?;
    let access = place_access::access(&mut conn, &slug, &user).await?;
    access.require(EDIT_PLACE)?;
    diesel::update(places::table.find(access.place_id))
        .set(&body)
        .execute(&mut conn)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Transfer {
    new_owner: String,
}

async fn transfer(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthUser,
    Json(body): Json<Transfer>,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let access = place_access::access(&mut conn, &slug, &user).await?;
    if !access.is_owner_or_admin(&user) {
        return Err(AppError::Forbidden(
            "Only the owner can hand over a place.".into(),
        ));
    }

    let target = users::table
        .filter(lower(users::username).eq(lower(body.new_owner.trim())))
        .filter(users::deleted_at.is_null())
        .select((users::id, users::role, users::banned_until))
        .first::<(i64, Role, Option<DateTime<Utc>>)>(&mut conn)
        .await
        .optional()?;
    let Some((new_owner_id, role, banned_until)) = target else {
        return Err(AppError::Validation(
            "There's no user with that name.".into(),
        ));
    };
    if role < Role::User || banned_until.is_some_and(|t| t > Utc::now()) {
        return Err(AppError::Validation(
            "The new owner needs a confirmed email and an account in good standing.".into(),
        ));
    }
    if new_owner_id == access.owner_id {
        return Err(AppError::BadRequest("They already own this place.".into()));
    }

    let place_id = access.place_id;
    conn.transaction(async |conn| {
        diesel::update(places::table.find(place_id))
            .set(places::owner_id.eq(new_owner_id))
            .execute(conn)
            .await?;
        // Owners hold every permission, so a leftover moderator row is redundant.
        diesel::delete(
            place_moderators::table
                .filter(place_moderators::place_id.eq(place_id))
                .filter(place_moderators::user_id.eq(new_owner_id)),
        )
        .execute(conn)
        .await?;
        notifications::notify(
            conn,
            new_owner_id,
            Kind::PlaceTransferred,
            json!({ "place": slug, "from": user.username }),
        )
        .await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct NewTag {
    name: String,
}

async fn add_tag(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    user: AuthUser,
    Json(body): Json<NewTag>,
) -> AppResult<(StatusCode, Json<Tag>)> {
    let name = body.name.trim().to_owned();
    if !(1..=32).contains(&name.chars().count()) {
        return Err(AppError::Validation("Tags are 1–32 characters.".into()));
    }
    let mut conn = state.db.get().await?;
    let access = place_access::access(&mut conn, &slug, &user).await?;
    access.require(MANAGE_TAGS)?;

    let inserted = diesel::insert_into(tags::table)
        .values((tags::place_id.eq(access.place_id), tags::name.eq(&name)))
        .returning(tags::id)
        .get_result::<i32>(&mut conn)
        .await;
    match inserted {
        Ok(id) => Ok((StatusCode::CREATED, Json(Tag { id, name }))),
        Err(err) if unique_violation(&err) == Some("tags_place_name_key") => Err(
            AppError::Conflict("This place already has that tag.".into()),
        ),
        Err(err) => Err(err.into()),
    }
}

async fn remove_tag(
    State(state): State<AppState>,
    Path((slug, tag_id)): Path<(String, i32)>,
    user: AuthUser,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    let access = place_access::access(&mut conn, &slug, &user).await?;
    access.require(MANAGE_TAGS)?;
    let deleted = diesel::delete(
        tags::table
            .filter(tags::id.eq(tag_id))
            .filter(tags::place_id.eq(access.place_id)),
    )
    .execute(&mut conn)
    .await?;
    if deleted == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}
