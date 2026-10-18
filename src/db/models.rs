use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;

use super::schema::badges;

#[derive(Queryable, Selectable, Serialize, Debug)]
#[diesel(table_name = badges, check_for_backend(diesel::pg::Pg))]
pub struct ShopBadge {
    pub id: i16,
    pub name: String,
    pub image: String,
    pub description: String,
    pub color: String,
    #[diesel(column_name = shop_price)]
    pub price: Option<i32>,
    pub shop_description: String,
}

/// The signed-in user's own account, as returned by `/me`, `/auth/login` and `/auth/register`.
#[derive(Queryable, Serialize, Debug)]
pub struct Me {
    pub id: i64,
    pub username: String,
    pub email: String,
    pub role: crate::auth::Role,
    pub karma: i32,
    pub plot_points: i32,
    pub created_at: DateTime<Utc>,
}
