use axum::extract::{Path, State};
use axum::{
    Json, Router,
    routing::{get, post},
};
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::Serialize;
use serde_json::json;

use crate::AppState;
use crate::auth::AuthUser;
use crate::db::models::ShopBadge;
use crate::db::schema::{badges, pp_ledger, user_badges, users};
use crate::error::{AppError, AppResult};
use crate::notifications::{self, Kind};

/// `pp_ledger.reason` for spending PlotPoints on a badge.
const REASON_BADGE: i16 = 1;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/badges", get(list_badges))
        .route("/badges/{id}/buy", post(buy_badge))
}

async fn list_badges(State(state): State<AppState>) -> AppResult<Json<Vec<ShopBadge>>> {
    let mut conn = state.db.get().await?;
    let list = badges::table
        .filter(badges::shop_price.is_not_null())
        .order(badges::id)
        .select(ShopBadge::as_select())
        .load(&mut conn)
        .await?;
    Ok(Json(list))
}

#[derive(Serialize)]
pub struct Purchase {
    plot_points: i32,
}

/// Race-free by construction: the `user_badges` primary key stops double purchases and the
/// conditional decrement (backed by `CHECK (plot_points >= 0)`) stops overdrafts. Any failure
/// rolls the whole transaction back.
async fn buy_badge(
    State(state): State<AppState>,
    Path(badge_id): Path<i16>,
    user: AuthUser,
) -> AppResult<Json<Purchase>> {
    user.require_writer()?;
    let mut conn = state.db.get().await?;
    let (name, price) = badges::table
        .find(badge_id)
        .select((badges::name, badges::shop_price))
        .first::<(String, Option<i32>)>(&mut conn)
        .await?;
    let Some(price) = price else {
        return Err(AppError::Conflict("That badge isn't for sale.".into()));
    };

    let balance = conn
        .transaction(async |conn| {
            let added = diesel::insert_into(user_badges::table)
                .values((
                    user_badges::user_id.eq(user.id),
                    user_badges::badge_id.eq(badge_id),
                ))
                .on_conflict_do_nothing()
                .execute(conn)
                .await?;
            if added == 0 {
                return Err(AppError::Conflict("You already own this badge.".into()));
            }

            let balance = diesel::update(
                users::table
                    .find(user.id)
                    .filter(users::plot_points.ge(price)),
            )
            .set(users::plot_points.eq(users::plot_points - price))
            .returning(users::plot_points)
            .get_result::<i32>(conn)
            .await
            .optional()?;
            let Some(balance) = balance else {
                let have: i32 = users::table
                    .find(user.id)
                    .select(users::plot_points)
                    .first(conn)
                    .await?;
                return Err(AppError::Conflict(format!(
                    "{name} costs {price} PlotPoints. You have {have}."
                )));
            };

            diesel::insert_into(pp_ledger::table)
                .values((
                    pp_ledger::user_id.eq(user.id),
                    pp_ledger::delta.eq(-price),
                    pp_ledger::reason.eq(REASON_BADGE),
                    pp_ledger::ref_.eq(format!("badge:{badge_id}")),
                ))
                .execute(conn)
                .await?;
            notifications::notify(
                conn,
                user.id,
                Kind::BadgeEarned,
                json!({ "badge": badge_id, "name": name }),
            )
            .await?;
            Ok(balance)
        })
        .await?;

    Ok(Json(Purchase {
        plot_points: balance,
    }))
}
