use axum::Json;
use axum::extract::State;
use diesel::prelude::*;
use diesel_async::RunQueryDsl;

use crate::AppState;
use crate::db::models::ShopBadge;
use crate::db::schema::badges;
use crate::error::AppResult;

pub async fn list_badges(State(state): State<AppState>) -> AppResult<Json<Vec<ShopBadge>>> {
    let mut conn = state.db.get().await?;
    let list = badges::table
        .filter(badges::shop_price.is_not_null())
        .order(badges::id)
        .select(ShopBadge::as_select())
        .load(&mut conn)
        .await?;
    Ok(Json(list))
}
