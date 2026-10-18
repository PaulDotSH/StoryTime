use diesel::deserialize::{self, FromSql, FromSqlRow};
use diesel::expression::AsExpression;
use diesel::pg::{Pg, PgValue};
use diesel::prelude::*;
use diesel::serialize::{self, Output, ToSql};
use diesel::sql_types::{Jsonb, SmallInt};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::Serialize;

use crate::db::schema::{notifications, users};

/// What a notification is about. `data` carries the kind-specific details (ids, names).
#[repr(i16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, AsExpression, FromSqlRow)]
#[diesel(sql_type = SmallInt)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    CommentReply = 0,
    SnippetCanon = 1,
    StoryFinished = 2,
    PlaceTransferred = 3,
    BadgeEarned = 4,
    /// A top-level comment on something you wrote.
    SnippetComment = 5,
    PostApproved = 6,
    PostRejected = 7,
    /// A moderator removed something you wrote.
    ContentRemoved = 8,
    ModeratorAdded = 9,
    PlaceBanned = 10,
    PlotPointsBought = 11,
    /// To admins: a refund covered points the user had already spent.
    RefundFlagged = 12,
}

impl FromSql<SmallInt, Pg> for Kind {
    fn from_sql(bytes: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(match <i16 as FromSql<SmallInt, Pg>>::from_sql(bytes)? {
            0 => Kind::CommentReply,
            1 => Kind::SnippetCanon,
            2 => Kind::StoryFinished,
            3 => Kind::PlaceTransferred,
            4 => Kind::BadgeEarned,
            5 => Kind::SnippetComment,
            6 => Kind::PostApproved,
            7 => Kind::PostRejected,
            8 => Kind::ContentRemoved,
            9 => Kind::ModeratorAdded,
            10 => Kind::PlaceBanned,
            11 => Kind::PlotPointsBought,
            12 => Kind::RefundFlagged,
            other => return Err(format!("unknown notification kind {other}").into()),
        })
    }
}

impl ToSql<SmallInt, Pg> for Kind {
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        let value = *self as i16;
        <i16 as ToSql<SmallInt, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

/// Deleted accounts get nothing (their writing can still become canon, finish, etc.).
pub async fn notify(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    kind: Kind,
    data: serde_json::Value,
) -> QueryResult<()> {
    let recipient = users::table
        .filter(users::id.eq(user_id))
        .filter(users::deleted_at.is_null())
        .select((
            users::id,
            kind.into_sql::<SmallInt>(),
            data.into_sql::<Jsonb>(),
        ));
    diesel::insert_into(notifications::table)
        .values(recipient)
        .into_columns((
            notifications::user_id,
            notifications::kind,
            notifications::data,
        ))
        .execute(conn)
        .await
        .map(|_| ())
}
