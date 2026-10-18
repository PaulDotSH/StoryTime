//! Who may do what inside a place. Owners and site admins hold every permission;
//! moderators hold the bitflags stored in `place_moderators.perms`.

use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::auth::{AuthUser, Role};
use crate::db::schema::{place_moderators, places};
use crate::error::{AppError, AppResult};

pub const EDIT_PLACE: i32 = 1 << 0;
pub const MANAGE_TAGS: i32 = 1 << 1;
pub const REMOVE_CONTENT: i32 = 1 << 2;
pub const BAN_USERS: i32 = 1 << 3;
pub const APPROVE_POSTS: i32 = 1 << 4;
pub const ALL: i32 = EDIT_PLACE | MANAGE_TAGS | REMOVE_CONTENT | BAN_USERS | APPROVE_POSTS;

/// Users need this much karma to open a new place (admins are exempt).
pub const MIN_PLACE_KARMA: i32 = 10_000;

pub struct PlaceAccess {
    pub place_id: i64,
    pub owner_id: i64,
    pub perms: i32,
}

impl PlaceAccess {
    pub fn is_owner_or_admin(&self, user: &AuthUser) -> bool {
        self.owner_id == user.id || user.role == Role::Admin
    }

    pub fn require(&self, perm: i32) -> AppResult<()> {
        if self.perms & perm == perm {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "You don't have permission to do that in this place.".into(),
            ))
        }
    }
}

/// The place behind `slug` and the caller's permissions in it. 404 if no such place.
pub async fn access(
    conn: &mut AsyncPgConnection,
    slug: &str,
    user: &AuthUser,
) -> AppResult<PlaceAccess> {
    let place_id: i64 = places::table
        .filter(places::slug.eq(slug))
        .select(places::id)
        .first(conn)
        .await?;
    access_by_id(conn, place_id, user).await
}

/// Like [`access`], for callers that already know the place id. One query.
pub async fn access_by_id(
    conn: &mut AsyncPgConnection,
    place_id: i64,
    user: &AuthUser,
) -> AppResult<PlaceAccess> {
    let (owner_id, mod_perms) = places::table
        .left_join(
            place_moderators::table.on(place_moderators::place_id
                .eq(places::id)
                .and(place_moderators::user_id.eq(user.id))),
        )
        .filter(places::id.eq(place_id))
        .select((places::owner_id, place_moderators::perms.nullable()))
        .first::<(i64, Option<i32>)>(conn)
        .await?;

    let perms = if owner_id == user.id || user.role == Role::Admin {
        ALL
    } else {
        mod_perms.unwrap_or(0)
    };
    Ok(PlaceAccess {
        place_id,
        owner_id,
        perms,
    })
}
