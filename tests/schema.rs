//! Database-level behaviour of the v2 schema: triggers and constraints the app relies on.

mod common;

use common::TestApp;
use diesel::sql_types::{BigInt, Integer};
use diesel_async::RunQueryDsl;

#[derive(diesel::QueryableByName, Debug, PartialEq)]
struct Scores {
    #[diesel(sql_type = Integer)]
    snippet: i32,
    #[diesel(sql_type = Integer)]
    karma: i32,
    #[diesel(sql_type = Integer)]
    story: i32,
}

async fn scores(app: &TestApp) -> Scores {
    let mut conn = app.state.db.get().await.unwrap();
    diesel::sql_query(
        "SELECT s.score AS snippet, u.karma, st.score AS story
         FROM snippets s JOIN users u ON u.id = s.author_id JOIN stories st ON st.id = s.story_id
         WHERE s.depth = 0",
    )
    .get_result(&mut conn)
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn vote_trigger_tracks_snippet_karma_and_story_score() {
    let app = TestApp::new().await;
    app.register("author").await;
    app.register("voter").await;
    app.sql(
        "WITH st AS (
             INSERT INTO stories (place_id, author_id, title, next_canon_at)
             SELECT p.id, u.id, 'Test story', now() + interval '24 hours'
             FROM places p, users u WHERE p.slug = 'fantasy' AND u.username = 'author'
             RETURNING id, author_id
         ), sn AS (
             INSERT INTO snippets (story_id, author_id, depth, body, is_canon)
             SELECT id, author_id, 0, 'Once upon a time.', true FROM st
             RETURNING id, story_id
         )
         UPDATE stories SET canon_tip = sn.id FROM sn WHERE stories.id = sn.story_id;",
    )
    .await;
    let vote = |value: i32| {
        format!(
            "INSERT INTO snippet_votes (snippet_id, user_id, value)
             SELECT s.id, u.id, {value} FROM snippets s, users u WHERE u.username = 'voter'
             ON CONFLICT (snippet_id, user_id) DO UPDATE SET value = EXCLUDED.value
             WHERE snippet_votes.value <> EXCLUDED.value;"
        )
    };

    app.sql(&vote(1)).await;
    assert_eq!(
        scores(&app).await,
        Scores {
            snippet: 1,
            karma: 1,
            story: 1
        }
    );
    app.sql(&vote(1)).await; // repeat is a no-op
    assert_eq!(
        scores(&app).await,
        Scores {
            snippet: 1,
            karma: 1,
            story: 1
        }
    );
    app.sql(&vote(-1)).await; // changing the vote applies a delta of -2
    assert_eq!(
        scores(&app).await,
        Scores {
            snippet: -1,
            karma: -1,
            story: -1
        }
    );
    app.sql("DELETE FROM snippet_votes;").await;
    assert_eq!(
        scores(&app).await,
        Scores {
            snippet: 0,
            karma: 0,
            story: 0
        }
    );

    app.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn constraints_hold() {
    let app = TestApp::new().await;
    app.register("buyer").await;
    let mut conn = app.state.db.get().await.unwrap();

    // Plot points can't go negative, whatever the app code does.
    let overdraft = diesel::sql_query(
        "UPDATE users SET plot_points = plot_points - 1 WHERE username = 'buyer'",
    )
    .execute(&mut conn)
    .await;
    assert!(overdraft.is_err());

    // A badge can be owned once.
    let own = "INSERT INTO user_badges (user_id, badge_id) SELECT id, 3 FROM users WHERE username = 'buyer'";
    diesel::sql_query(own).execute(&mut conn).await.unwrap();
    assert!(diesel::sql_query(own).execute(&mut conn).await.is_err());

    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = BigInt)]
        n: i64,
    }
    let places: Count = diesel::sql_query("SELECT count(*) AS n FROM places")
        .get_result(&mut conn)
        .await
        .unwrap();
    assert_eq!(places.n, 5);

    drop(conn);
    app.cleanup().await;
}
