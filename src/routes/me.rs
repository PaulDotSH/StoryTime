use axum::Json;
use axum::extract::State;
use diesel::prelude::*;
use diesel_async::RunQueryDsl;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::models::Me;
use crate::db::schema::users;
use crate::error::AppResult;

pub async fn get_me(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Me>> {
    Ok(Json(load_me(&state, user.id).await?))
}

pub async fn load_me(state: &AppState, user_id: i64) -> AppResult<Me> {
    let mut conn = state.db.get().await?;
    Ok(users::table
        .find(user_id)
        .select((
            users::id,
            users::username,
            users::email,
            users::role,
            users::karma,
            users::plot_points,
            users::created_at,
        ))
        .first::<Me>(&mut conn)
        .await?)
}
