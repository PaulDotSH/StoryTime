use axum::extract::State;
use axum::http::StatusCode;
use axum::{Json, Router, routing::post};
use axum_extra::extract::cookie::CookieJar;
use chrono::{Duration, Utc};
use diesel::prelude::*;
use diesel::sql_types::{Bytea, Int8};
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::Deserialize;

use crate::AppState;
use crate::auth::{self, AuthUser, Role, SESSION_COOKIE};
use crate::db::lower;
use crate::db::models::Me;
use crate::db::schema::{email_tokens, sessions, users};
use crate::error::{AppError, AppResult, unique_violation};
use crate::routes::me::load_me;

const PURPOSE_CONFIRM: i16 = 0;
const CONFIRM_TTL: Duration = Duration::hours(24);
const RESEND_COOLDOWN: Duration = Duration::seconds(60);
const PURPOSE_RESET: i16 = 1;
const RESET_TTL: Duration = Duration::hours(1);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/register", post(register))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/confirm", post(confirm))
        .route("/resend", post(resend))
        .route("/password/forgot", post(forgot_password))
        .route("/password/reset", post(reset_password))
}

#[derive(Deserialize)]
pub struct Register {
    email: String,
    username: String,
    password: String,
}

fn validate_username(name: &str) -> AppResult<()> {
    let ok = (3..=24).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
        return Err(AppError::Validation(
            "Usernames are 3–24 characters: letters, numbers and underscores.".into(),
        ));
    }
    // Reserved for anonymized accounts (`deleted_<id>`, see routes/me.rs).
    if name.to_ascii_lowercase().starts_with("deleted_") {
        return Err(AppError::Validation("That username is reserved.".into()));
    }
    Ok(())
}

/// Returns the trimmed address.
pub(crate) fn validate_email(email: &str) -> AppResult<String> {
    let email = email.trim();
    let ok = email.len() <= 254
        && email
            .split_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'));
    if !ok {
        return Err(AppError::Validation("Enter a valid email address.".into()));
    }
    Ok(email.to_owned())
}

pub(crate) fn validate_password(password: &str) -> AppResult<()> {
    if !(8..=128).contains(&password.chars().count()) {
        return Err(AppError::Validation(
            "Passwords are 8–128 characters.".into(),
        ));
    }
    Ok(())
}

async fn register(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(body): Json<Register>,
) -> AppResult<(StatusCode, CookieJar, Json<Me>)> {
    validate_username(&body.username)?;
    let email = validate_email(&body.email)?;
    validate_password(&body.password)?;
    let pw_hash = auth::hash_password(body.password).await?;

    let mut conn = state.db.get().await?;
    let inserted = diesel::insert_into(users::table)
        .values((
            users::username.eq(&body.username),
            users::email.eq(&email),
            users::pw_hash.eq(pw_hash),
        ))
        .returning(users::id)
        .get_result::<i64>(&mut conn)
        .await;
    let user_id = match inserted {
        Ok(id) => id,
        Err(err) => {
            return Err(match unique_violation(&err) {
                Some("users_username_key") => AppError::Conflict("That username is taken.".into()),
                Some("users_email_key") => {
                    AppError::Conflict("An account with this email already exists.".into())
                }
                _ => err.into(),
            });
        }
    };
    drop(conn);

    send_confirmation(&state, user_id, &email).await?;
    let token = auth::create_session(&state, user_id).await?;
    let me = load_me(&state, user_id).await?;
    let jar = jar.add(auth::session_cookie(token, state.config.cookie_secure));
    Ok((StatusCode::CREATED, jar, Json(me)))
}

#[derive(Deserialize)]
pub struct Login {
    /// Username or email.
    login: String,
    password: String,
}

async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(body): Json<Login>,
) -> AppResult<(CookieJar, Json<Me>)> {
    let login = body.login.trim().to_owned();
    let mut conn = state.db.get().await?;
    let found = users::table
        .filter(lower(users::username).eq(lower(&login)))
        .or_filter(lower(users::email).eq(lower(&login)))
        .select((users::id, users::pw_hash))
        .first::<(i64, String)>(&mut conn)
        .await
        .optional()?;
    drop(conn);

    let (user_id, stored) = match found {
        Some((id, hash)) => (Some(id), Some(hash)),
        None => (None, None),
    };
    let ok = auth::verify_password(body.password, stored).await?;
    let Some(user_id) = user_id.filter(|_| ok) else {
        return Err(AppError::BadRequest("Wrong username or password.".into()));
    };

    let token = auth::create_session(&state, user_id).await?;
    let me = load_me(&state, user_id).await?;
    let jar = jar.add(auth::session_cookie(token, state.config.cookie_secure));
    Ok((jar, Json(me)))
}

async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(StatusCode, CookieJar)> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        let hash = auth::hash_token(cookie.value());
        state.sessions.forget(&hash);
        let mut conn = state.db.get().await?;
        diesel::delete(sessions::table.filter(sessions::token_hash.eq(&hash)))
            .execute(&mut conn)
            .await?;
    }
    let jar = jar.add(auth::clear_session_cookie(state.config.cookie_secure));
    Ok((StatusCode::NO_CONTENT, jar))
}

#[derive(Deserialize)]
pub struct Confirm {
    token: String,
}

#[derive(QueryableByName)]
struct ConfirmedUser {
    #[diesel(sql_type = Int8)]
    id: i64,
}

async fn confirm(
    State(state): State<AppState>,
    Json(body): Json<Confirm>,
) -> AppResult<StatusCode> {
    let mut conn = state.db.get().await?;
    // Consume the token and promote the account in one atomic statement.
    let confirmed = diesel::sql_query(
        "WITH t AS (
             DELETE FROM email_tokens
             WHERE token_hash = $1 AND purpose = 0 AND expires_at > now()
             RETURNING user_id
         )
         UPDATE users SET role = 2 FROM t
         WHERE users.id = t.user_id AND users.role = 1
         RETURNING users.id",
    )
    .bind::<Bytea, _>(auth::hash_token(&body.token))
    .get_result::<ConfirmedUser>(&mut conn)
    .await
    .optional()?;

    match confirmed {
        Some(user) => {
            state.sessions.forget_user(user.id);
            Ok(StatusCode::NO_CONTENT)
        }
        None => Err(AppError::BadRequest(
            "This confirmation link is invalid or has expired. Request a new one from your account."
                .into(),
        )),
    }
}

async fn resend(State(state): State<AppState>, user: AuthUser) -> AppResult<StatusCode> {
    if user.role != Role::Unconfirmed {
        return Err(AppError::Conflict(
            "Your email is already confirmed.".into(),
        ));
    }
    let mut conn = state.db.get().await?;
    let recent: i64 = email_tokens::table
        .filter(email_tokens::user_id.eq(user.id))
        .filter(email_tokens::purpose.eq(PURPOSE_CONFIRM))
        .filter(email_tokens::created_at.gt(Utc::now() - RESEND_COOLDOWN))
        .count()
        .get_result(&mut conn)
        .await?;
    if recent > 0 {
        return Err(AppError::TooManyRequests(
            "We just sent you an email. Wait a minute before asking for another.".into(),
        ));
    }
    let email: String = users::table
        .find(user.id)
        .select(users::email)
        .first(&mut conn)
        .await?;
    drop(conn);

    send_confirmation(&state, user.id, &email).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Replaces any earlier confirmation token and emails a fresh link.
pub(crate) async fn send_confirmation(
    state: &AppState,
    user_id: i64,
    email: &str,
) -> AppResult<()> {
    let (token, hash) = auth::new_token();
    let mut conn = state.db.get().await?;
    diesel::delete(
        email_tokens::table
            .filter(email_tokens::user_id.eq(user_id))
            .filter(email_tokens::purpose.eq(PURPOSE_CONFIRM)),
    )
    .execute(&mut conn)
    .await?;
    diesel::insert_into(email_tokens::table)
        .values((
            email_tokens::token_hash.eq(hash),
            email_tokens::user_id.eq(user_id),
            email_tokens::purpose.eq(PURPOSE_CONFIRM),
            email_tokens::expires_at.eq(Utc::now() + CONFIRM_TTL),
        ))
        .execute(&mut conn)
        .await?;

    let link = format!("{}/confirm?token={token}", state.config.public_origin);
    state.mailer.send(
        email,
        "Confirm your StoryTime email",
        format!(
            "Welcome to StoryTime!\n\nConfirm your email address to start writing:\n{link}\n\n\
             The link expires in 24 hours. If you didn't create an account, ignore this email."
        ),
    );
    Ok(())
}

// ------------------------------------------------------------------ password reset

#[derive(Deserialize)]
pub struct Forgot {
    email: String,
}

/// Emails a reset link if the address belongs to an account. Always answers 204, so the
/// endpoint can't be used to find out which emails are registered.
async fn forgot_password(
    State(state): State<AppState>,
    Json(body): Json<Forgot>,
) -> AppResult<StatusCode> {
    let email = body.email.trim().to_owned();
    let mut conn = state.db.get().await?;
    let found = users::table
        .filter(lower(users::email).eq(lower(&email)))
        .select((users::id, users::email))
        .first::<(i64, String)>(&mut conn)
        .await
        .optional()?;
    let Some((user_id, address)) = found else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let recent: i64 = email_tokens::table
        .filter(email_tokens::user_id.eq(user_id))
        .filter(email_tokens::purpose.eq(PURPOSE_RESET))
        .filter(email_tokens::created_at.gt(Utc::now() - RESEND_COOLDOWN))
        .count()
        .get_result(&mut conn)
        .await?;
    if recent > 0 {
        return Ok(StatusCode::NO_CONTENT);
    }

    let (token, hash) = auth::new_token();
    diesel::delete(
        email_tokens::table
            .filter(email_tokens::user_id.eq(user_id))
            .filter(email_tokens::purpose.eq(PURPOSE_RESET)),
    )
    .execute(&mut conn)
    .await?;
    diesel::insert_into(email_tokens::table)
        .values((
            email_tokens::token_hash.eq(hash),
            email_tokens::user_id.eq(user_id),
            email_tokens::purpose.eq(PURPOSE_RESET),
            email_tokens::expires_at.eq(Utc::now() + RESET_TTL),
        ))
        .execute(&mut conn)
        .await?;

    let link = format!(
        "{}/reset-password?token={token}",
        state.config.public_origin
    );
    state.mailer.send(
        &address,
        "Reset your StoryTime password",
        format!(
            "Someone asked to reset the password for your StoryTime account.\n\n\
             Choose a new password here:\n{link}\n\n\
             The link expires in an hour. If it wasn't you, ignore this email; your password stays the same."
        ),
    );
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Reset {
    token: String,
    password: String,
}

/// Sets a new password from an emailed link and signs out every session. Following the
/// link also proves the email address, so an unconfirmed account becomes confirmed.
async fn reset_password(
    State(state): State<AppState>,
    Json(body): Json<Reset>,
) -> AppResult<StatusCode> {
    validate_password(&body.password)?;
    let pw_hash = auth::hash_password(body.password).await?;
    let token_hash = auth::hash_token(&body.token);
    let mut conn = state.db.get().await?;
    conn.transaction(async |conn| {
        let user_id: Option<i64> = diesel::delete(
            email_tokens::table
                .filter(email_tokens::token_hash.eq(&token_hash))
                .filter(email_tokens::purpose.eq(PURPOSE_RESET))
                .filter(email_tokens::expires_at.gt(Utc::now())),
        )
        .returning(email_tokens::user_id)
        .get_result(conn)
        .await
        .optional()?;
        let Some(user_id) = user_id else {
            return Err(AppError::BadRequest(
                "This reset link is invalid or has expired. Ask for a new one.".into(),
            ));
        };
        diesel::update(users::table.find(user_id))
            .set(users::pw_hash.eq(&pw_hash))
            .execute(conn)
            .await?;
        diesel::update(
            users::table
                .find(user_id)
                .filter(users::role.eq(Role::Unconfirmed)),
        )
        .set(users::role.eq(Role::User))
        .execute(conn)
        .await?;
        diesel::delete(sessions::table.filter(sessions::user_id.eq(user_id)))
            .execute(conn)
            .await?;
        Ok::<_, AppError>(user_id)
    })
    .await
    .map(|user_id| state.sessions.forget_user(user_id))?;
    Ok(StatusCode::NO_CONTENT)
}
