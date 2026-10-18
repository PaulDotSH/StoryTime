//! Background jobs: closing rounds, refreshing hot ranks and cleaning up expired rows.
//!
//! Every job is a set-based statement guarded by `FOR UPDATE SKIP LOCKED` (or idempotent),
//! so any number of app instances can run the worker at once.

use std::time::Duration;

use diesel::sql_types::{Double, Int2, Int8, Nullable, Uuid as SqlUuid};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use uuid::Uuid;

use crate::AppState;
use crate::stories::MIN_ENDING_DEPTH;

const BATCH: i64 = 200;

#[derive(diesel::QueryableByName, Debug, Clone, PartialEq)]
pub struct ClosedRound {
    #[diesel(sql_type = SqlUuid)]
    pub story_id: Uuid,
    /// New story status: 0 open (next round started), 1 finished, 2 abandoned.
    #[diesel(sql_type = Int2)]
    pub status: i16,
    /// The continuation that became canon; `None` when the round was empty.
    #[diesel(sql_type = Nullable<SqlUuid>)]
    pub snippet_id: Option<Uuid>,
}

/// Closes every round whose deadline has passed (up to `BATCH` per call): the top candidate
/// becomes canon, the story advances or ends, and the winner/contributors are notified.
///
/// Snapshot note: all CTEs see the same snapshot, so `ended` adds the round winner explicitly;
/// it isn't canon yet from the snapshot's point of view.
pub async fn close_due_rounds(
    conn: &mut AsyncPgConnection,
    round_secs: i64,
) -> diesel::QueryResult<Vec<ClosedRound>> {
    diesel::sql_query(
        "WITH due AS (
             SELECT id, canon_tip FROM stories
             WHERE status = 0 AND next_canon_at <= now()
             ORDER BY next_canon_at, id
             LIMIT $1
             FOR UPDATE SKIP LOCKED
         ), round AS (
             SELECT d.id AS story_id, w.id AS snippet_id, w.author_id AS winner_id, w.is_final, w.score
             FROM due d
             LEFT JOIN LATERAL (
                 SELECT id, author_id, is_final, score FROM snippets
                 WHERE parent_id = d.canon_tip AND status = 0
                 ORDER BY score DESC, id
                 LIMIT 1
             ) w ON true
         ), promoted AS (
             UPDATE snippets s SET is_canon = true
             FROM round r WHERE s.id = r.snippet_id
         ), updated AS (
             UPDATE stories st SET
                 canon_tip        = coalesce(r.snippet_id, st.canon_tip),
                 canon_depth      = st.canon_depth + (r.snippet_id IS NOT NULL)::int,
                 score            = st.score + coalesce(r.score, 0),
                 status           = CASE
                                        WHEN r.snippet_id IS NULL THEN
                                            CASE WHEN st.canon_depth >= $2 THEN 1 ELSE 2 END
                                        WHEN r.is_final THEN 1
                                        ELSE 0
                                    END,
                 next_canon_at    = CASE WHEN r.snippet_id IS NULL OR r.is_final THEN NULL
                                         ELSE now() + make_interval(secs => $3) END,
                 last_activity_at = now()
             FROM round r WHERE st.id = r.story_id
             RETURNING st.id, st.title, st.status, st.canon_depth, r.snippet_id, r.winner_id
         ), won AS (
             INSERT INTO notifications (user_id, kind, data)
             SELECT winner_id, 1, jsonb_build_object(
                 'story', id, 'snippet', snippet_id, 'title', title, 'part', canon_depth + 1)
             FROM updated WHERE snippet_id IS NOT NULL
         ), ended AS (
             INSERT INTO notifications (user_id, kind, data)
             SELECT DISTINCT c.author_id, 2, jsonb_build_object(
                 'story', u.id, 'title', u.title, 'abandoned', u.status = 2)
             FROM updated u
             CROSS JOIN LATERAL (
                 SELECT author_id FROM snippets WHERE story_id = u.id AND is_canon
                 UNION
                 SELECT u.winner_id WHERE u.winner_id IS NOT NULL
             ) c
             WHERE u.status IN (1, 2)
         )
         SELECT id AS story_id, status, snippet_id FROM updated",
    )
    .bind::<Int8, _>(BATCH)
    .bind::<Int2, _>(MIN_ENDING_DEPTH)
    .bind::<Double, _>(round_secs as f64)
    .load(conn)
    .await
}

/// Recomputes story score (sum of canon parts) and hot rank for recently active stories.
/// The vote trigger keeps scores current; this corrects drift from votes that raced a
/// round closing, and lets hot ranks decay.
pub async fn refresh_hot(conn: &mut AsyncPgConnection) -> diesel::QueryResult<usize> {
    diesel::sql_query(
        "UPDATE stories st SET score = c.total, hot = story_hot(c.total, st.id)
         FROM stories s
         CROSS JOIN LATERAL (
             SELECT coalesce(sum(score), 0)::int AS total
             FROM snippets WHERE story_id = s.id AND is_canon
         ) c
         WHERE st.id = s.id
           AND s.status IN (0, 1)
           AND s.last_activity_at > now() - interval '7 days'
           AND (st.score <> c.total OR st.hot <> story_hot(c.total, st.id))",
    )
    .execute(conn)
    .await
}

/// Deletes expired sessions and email tokens, and notifications older than 60 days (in batches).
pub async fn purge_expired(conn: &mut AsyncPgConnection) -> diesel::QueryResult<()> {
    diesel::sql_query("DELETE FROM sessions WHERE expires_at < now()")
        .execute(conn)
        .await?;
    diesel::sql_query("DELETE FROM email_tokens WHERE expires_at < now()")
        .execute(conn)
        .await?;
    diesel::sql_query(
        "DELETE FROM notifications WHERE id IN (
             SELECT id FROM notifications WHERE created_at < now() - interval '60 days' LIMIT 10000)",
    )
    .execute(conn)
    .await?;
    Ok(())
}

/// Runs the jobs forever: rounds every 15s, hot ranks every 5 minutes, cleanup hourly.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut n: u64 = 0;
        loop {
            tick.tick().await;
            let mut conn = match state.db.get().await {
                Ok(conn) => conn,
                Err(err) => {
                    tracing::warn!(%err, "worker: no database connection");
                    continue;
                }
            };
            // Drain everything that's due, one batch at a time.
            loop {
                match close_due_rounds(&mut conn, state.config.round_secs).await {
                    Ok(closed) if closed.is_empty() => break,
                    Ok(closed) => {
                        tracing::info!(count = closed.len(), "closed story rounds");
                        if (closed.len() as i64) < BATCH {
                            break;
                        }
                    }
                    Err(err) => {
                        tracing::error!(%err, "worker: closing rounds failed");
                        break;
                    }
                }
            }
            if n.is_multiple_of(20)
                && let Err(err) = refresh_hot(&mut conn).await
            {
                tracing::error!(%err, "worker: refreshing hot ranks failed");
            }
            if n.is_multiple_of(240)
                && let Err(err) = purge_expired(&mut conn).await
            {
                tracing::error!(%err, "worker: cleanup failed");
            }
            n = n.wrapping_add(1);
        }
    });
}
