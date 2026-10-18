//! Sessions, password hashing and the `AuthUser` extractor.
//!
//! The session cookie holds a random 256-bit token. The database only stores its SHA-256,
//! so a leaked `sessions` table can't be used to sign in.

use std::sync::LazyLock;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, Utc};
use diesel::deserialize::{self, FromSql, FromSqlRow};
use diesel::expression::AsExpression;
use diesel::pg::{Pg, PgValue};
use diesel::prelude::*;
use diesel::serialize::{self, Output, ToSql};
use diesel::sql_types::SmallInt;
use diesel_async::RunQueryDsl;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::db::schema::{sessions, users};
use crate::error::{AppError, AppResult};

pub const SESSION_COOKIE: &str = "st_session";

/// How long a validated session is trusted without asking the database again. Changes that
/// matter (logout, bans, role changes, password resets) invalidate entries right away on this
/// instance; other instances catch up within this window.
const SESSION_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// In-process cache of validated sessions, keyed by token hash.
#[derive(Clone)]
pub struct SessionCache(moka::sync::Cache<Vec<u8>, (AuthUser, DateTime<Utc>)>);

impl SessionCache {
    pub fn new() -> Self {
        Self(
            moka::sync::Cache::builder()
                .max_capacity(200_000)
                .time_to_live(SESSION_CACHE_TTL)
                .support_invalidation_closures()
                .build(),
        )
    }

    /// Forget one session (logout).
    pub fn forget(&self, token_hash: &[u8]) {
        self.0.invalidate(token_hash);
    }

    /// Forget every cached session of a user (role, ban, password or email changes).
    pub fn forget_user(&self, user_id: i64) {
        // Only fails if closures weren't enabled on the builder, which they are.
        let _ = self
            .0
            .invalidate_entries_if(move |_, (user, _)| user.id == user_id);
    }
}

impl Default for SessionCache {
    fn default() -> Self {
        Self::new()
    }
}
pub const SESSION_TTL: Duration = Duration::days(30);

#[repr(i16)]
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, AsExpression, FromSqlRow,
)]
#[diesel(sql_type = SmallInt)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Unconfirmed = 1,
    User = 2,
    Admin = 3,
}

impl FromSql<SmallInt, Pg> for Role {
    fn from_sql(bytes: PgValue<'_>) -> deserialize::Result<Self> {
        match <i16 as FromSql<SmallInt, Pg>>::from_sql(bytes)? {
            1 => Ok(Role::Unconfirmed),
            2 => Ok(Role::User),
            3 => Ok(Role::Admin),
            other => Err(format!("unknown role {other}").into()),
        }
    }
}

impl ToSql<SmallInt, Pg> for Role {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        let value = *self as i16;
        <i16 as ToSql<SmallInt, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

/// A random token for a cookie or an email link, and the hash to store in the database.
pub fn new_token() -> (String, Vec<u8>) {
    let mut raw = [0u8; 32];
    rand::fill(&mut raw);
    let token = URL_SAFE_NO_PAD.encode(raw);
    let hash = hash_token(&token);
    (token, hash)
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Argon2id with the OWASP-recommended defaults (19 MiB, t=2, p=1). Runs on the blocking
/// pool so a ~50ms hash doesn't stall a tokio worker.
pub async fn hash_password(password: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(AppError::internal)
    })
    .await?
}

/// Verifies against a stored PHC string. `None` (unknown user) still burns the same CPU time
/// against a dummy hash, so response timing doesn't reveal which usernames exist.
pub async fn verify_password(password: String, stored: Option<String>) -> AppResult<bool> {
    static DUMMY: LazyLock<String> = LazyLock::new(|| {
        Argon2::default()
            .hash_password(b"timing-equalizer")
            .expect("hashing a constant can't fail")
            .to_string()
    });
    tokio::task::spawn_blocking(move || {
        let exists = stored.is_some();
        let stored = stored.unwrap_or_else(|| DUMMY.clone());
        // A non-PHC value (e.g. '!' on the system account) can never match.
        let Ok(parsed) = PasswordHash::new(&stored) else {
            return Ok(false);
        };
        let ok = Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok();
        Ok(exists && ok)
    })
    .await?
}

pub fn session_cookie(token: String, secure: bool) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::seconds(SESSION_TTL.num_seconds()))
        .build()
}

pub fn clear_session_cookie(secure: bool) -> Cookie<'static> {
    let mut cookie = session_cookie(String::new(), secure);
    cookie.make_removal();
    cookie
}

/// Creates a session row and returns the raw token for the cookie.
pub async fn create_session(state: &AppState, user_id: i64) -> AppResult<String> {
    let (token, hash) = new_token();
    let mut conn = state.db.get().await?;
    diesel::insert_into(sessions::table)
        .values((
            sessions::token_hash.eq(hash),
            sessions::user_id.eq(user_id),
            sessions::expires_at.eq(Utc::now() + SESSION_TTL),
        ))
        .execute(&mut conn)
        .await?;
    Ok(token)
}

/// The signed-in user, resolved from the session cookie. Handlers that take this
/// extractor reject anonymous requests with 401; identity is never read from headers.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub role: Role,
    pub banned_until: Option<DateTime<Utc>>,
}

impl AuthUser {
    /// For actions that write content: requires a confirmed email and no active ban.
    pub fn require_writer(&self) -> AppResult<()> {
        if self.banned_until.is_some_and(|until| until > Utc::now()) {
            return Err(AppError::Forbidden("Your account is banned.".into()));
        }
        if self.role < Role::User {
            return Err(AppError::Forbidden(
                "Confirm your email address first. Check your inbox for the link.".into(),
            ));
        }
        Ok(())
    }
}

impl AuthUser {
    async fn from_cookie(parts: &Parts, state: &AppState) -> AppResult<Option<Self>> {
        let jar = CookieJar::from_headers(&parts.headers);
        let Some(token) = jar
            .get(SESSION_COOKIE)
            .map(|c| c.value())
            .filter(|t| !t.is_empty())
        else {
            return Ok(None);
        };

        let hash = hash_token(token);
        if let Some((user, expires_at)) = state.sessions.0.get(&hash) {
            if expires_at > Utc::now() {
                return Ok(Some(user));
            }
            state.sessions.forget(&hash);
        }

        let mut conn = state.db.get().await?;
        let row = sessions::table
            .inner_join(users::table)
            .filter(sessions::token_hash.eq(&hash))
            .filter(sessions::expires_at.gt(Utc::now()))
            .select((
                users::id,
                users::username,
                users::role,
                users::banned_until,
                sessions::expires_at,
            ))
            .first::<(i64, String, Role, Option<DateTime<Utc>>, DateTime<Utc>)>(&mut conn)
            .await
            .optional()?;

        Ok(row.map(|(id, username, role, banned_until, expires_at)| {
            let user = AuthUser {
                id,
                username,
                role,
                banned_until,
            };
            state.sessions.0.insert(hash, (user.clone(), expires_at));
            user
        }))
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        Self::from_cookie(parts, state)
            .await?
            .ok_or(AppError::Unauthorized)
    }
}

/// `Option<AuthUser>` in a handler: `None` for anonymous visitors (or an expired cookie).
impl OptionalFromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, AppError> {
        Self::from_cookie(parts, state).await
    }
}
