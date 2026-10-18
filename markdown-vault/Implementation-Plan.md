# StoryTime: Finish-Implementation Plan

Written 2026-10-18 from a full read of the repo (commit `6c927a9`).

## 1. Where the project stands

**The idea:** collaborative, reddit-like story writing. Someone posts an opening snippet in a *place* (a subreddit). Others write continuations and vote on them. Every 24h the top-voted continuation becomes **canon** and the next round starts from it. A canonized snippet marked `is_final` ends the story. There are also comments with replies, notifications, user karma, places with owners/mods/tags, and a PlotPoints (PP) currency for badges (Stripe later).

**Backend (Rust, axum 0.7, sqlx 0.7, ~1.3k LOC):** register/login, email confirmation, snippets (create, continue, edit, read, children), votes, comments (no replies), notifications, badge shop, places (create, transfer, tag). `db/migration.sql` is hand-run.

**Frontend (SvelteKit 1):** essentially a shell. Login, register and confirm pages exist. The home feed is empty and the snippet page is a stub.

Roughly: **~35% of the backend, ~5% of the frontend, and the core loop (canonization) is broken.**

## 2. Bugs that must be fixed first

### Security
1. **Anyone can impersonate any user, including Admin.** `auth_middleware` only sets the `id`/`role` headers when it finds a `TOKEN=` cookie. If the request has a `Cookie` header without `TOKEN=`, it is passed through **with the client's own `id: Admin` / `role: 3` headers**. Fix: put the authenticated user in request *extensions* (a typed `AuthUser` extractor) and never trust headers.
2. Tokens are stored in plaintext in `users.token`. A DB leak means every session is hijackable. There is also only one session per user, so logging in on a phone logs out the desktop. → `sessions` table keyed by `sha256(token)`.
3. The cookie has no `HttpOnly; Secure; SameSite=Lax` flags.
4. `println!("{:?}", request)` logs every request **including cookies**.
5. `buy_badge` does check-then-update with no transaction, so concurrent requests can spend the same PP twice or drive `pp` negative. Nothing stops buying the same badge twice either.
6. `new_place_tag` has no permission check. Anyone can tag any place.
7. Login messages ("User doesn't exist" vs "Incorrect Password") make it easy to enumerate usernames. There is no rate limiting.
8. sqlx 0.7 is affected by RUSTSEC-2024-0363. Moot now: the data layer moves to diesel-async (see §4).

### Correctness
9. **Canonization never runs.** `CALL update_story_parts()` fails because it is a FUNCTION, not a PROCEDURE. Also, pg_cron's interval syntax only accepts `1–59 seconds`, so `'5 minutes'` is invalid (use `'*/1 * * * *'`). Even when fixed, it window-scans **every row of `story_parts`** on every run.
10. **Notification trigger deletes other users' notifications.** `SELECT COUNT(*) FROM notifications` is global, not per user. Once the whole table passes 50 rows, every insert deletes the globally oldest row. It is also an O(n) count on every insert.
11. `get_notifications` uses `fetch_one`, so it returns a single notification.
12. Keyset pagination with `score < $last_score` skips ties. With 30 children at score 0, page 2 returns nothing. It needs a `(score, id)` tuple cursor.
13. A vote can't be changed: up→down hits a PK conflict and returns 500. The trigger has no `UPDATE` branch, and **author karma (`users.score`) is never updated**.
14. Continuations can attach to *any* snippet, including losing branches and already-canonized parents. The tree fans out without bound. Only the canon tip should be continuable, and only once per user (the TODO).
15. `/profile` is registered twice (inside and outside the auth layer). axum panics on overlapping method routes, so the server most likely doesn't start. CORS also allows only GET/POST, but the API uses PUT and DELETE.
16. Migration order: `tags_link` references `story_parts` before that table exists, so a fresh DB fails. `place_mod_fk` has no PK.
17. Profile shows the *oldest* 5 posts (`ORDER BY created ASC`).
18. Every error is a 500, and a missing header `expect()`s, which panics the handler.

## 3. Database redesign (Postgres 18)

### What's slow or won't scale in the current schema

| Current | Problem | Change |
|---|---|---|
| `username TEXT` as PK and FK everywhere, nondeterministic ICU collation | Wide FKs in every table. Nondeterministic collation makes btree compares slower and blocks `LIKE`. Usernames can never be renamed | `users.id bigint identity`, plus a unique index on `lower(username)` |
| `uuid_generate_v4()` PKs | Random inserts spread across the whole btree, causing page splits, WAL bloat and poor cache locality | PG18 native `uuidv7()`, which is time-ordered, so new rows append at the right edge, and `ORDER BY id` = by time |
| Hash indexes on `token`, `email`, `email_confirmation.email` | Duplicates the btree that `UNIQUE`/`PK` already create, so every write is paid twice | Drop them |
| Hash index on `story_parts(parent)` | Can't serve `ORDER BY score`, so it always does a fetch-then-sort | Composite btree `(parent_id, score DESC, id)` |
| Global `idx_story_score`, `idx_comment_score` | Never used by any query | Drop. Use per-parent composites |
| No index on `writer`, `place`, `comments.snippet`, `snippet_votes.snippet` | Profile, feed and comment queries seq-scan. FK cascades seq-scan | Indexes listed below |
| Canon deadline on every snippet + whole-table window function | Cost grows with *all* snippets ever written | The deadline lives on a new **`stories`** row (one per active story). The job reads a partial index of due stories only |
| Canon chain via `child` pointers | Reading a 9-part story takes 9 round trips or a recursive CTE | `is_canon` + `depth`, with a partial unique index `(story_id, depth) WHERE is_canon`, so the whole story is one range scan |
| `Timestamp` (no tz) | Ambiguous across servers and DST | `timestamptz` |
| Hand-run SQL file | Drift between dev and prod | `diesel_migrations` (`migrations/<timestamp>_init/up.sql`), embedded and run at startup |

### Proposed schema

```sql
-- Postgres 18+: native uuidv7(). No extensions required (pg_trgm optional, for search).

CREATE TABLE users (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username      text NOT NULL CHECK (username ~ '^[A-Za-z0-9_]{3,24}$'),
    email         text NOT NULL,
    pw_hash       text NOT NULL,
    role          smallint NOT NULL DEFAULT 1,      -- 1 unconfirmed, 2 user, 3 admin
    banned_until  timestamptz,                       -- replaces the "unparseable pw = banned" hack
    karma         int NOT NULL DEFAULT 0,
    plot_points   int NOT NULL DEFAULT 0 CHECK (plot_points >= 0),
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_key ON users (lower(username));
CREATE UNIQUE INDEX users_email_key    ON users (lower(email));

CREATE TABLE sessions (
    token_hash  bytea PRIMARY KEY,                   -- sha256(token); raw token only in the cookie
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON sessions (user_id);
CREATE INDEX ON sessions (expires_at);

CREATE TABLE email_tokens (                          -- confirm + password reset
    token_hash  bytea PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    purpose     smallint NOT NULL,                   -- 0 confirm, 1 reset
    expires_at  timestamptz NOT NULL
);
CREATE INDEX ON email_tokens (user_id);

CREATE TABLE places (
    id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    slug              text NOT NULL CHECK (slug ~ '^[a-z0-9_]{3,32}$'),
    description       text NOT NULL,
    rules             text NOT NULL,
    owner_id          bigint NOT NULL REFERENCES users,
    require_approval  boolean NOT NULL DEFAULT false,
    created_at        timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX ON places (slug);
CREATE INDEX ON places (owner_id);

CREATE TABLE place_moderators (
    place_id  bigint NOT NULL REFERENCES places ON DELETE CASCADE,
    user_id   bigint NOT NULL REFERENCES users  ON DELETE CASCADE,
    perms     int NOT NULL DEFAULT 0,               -- bitflags: remove posts, ban, edit tags, approve…
    PRIMARY KEY (place_id, user_id)
);
CREATE INDEX ON place_moderators (user_id);

CREATE TABLE place_bans (
    place_id  bigint NOT NULL REFERENCES places ON DELETE CASCADE,
    user_id   bigint NOT NULL REFERENCES users  ON DELETE CASCADE,
    until     timestamptz,                          -- NULL = permanent
    reason    text NOT NULL DEFAULT '',
    PRIMARY KEY (place_id, user_id)
);

CREATE TABLE tags (
    id        int GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    place_id  bigint NOT NULL REFERENCES places ON DELETE CASCADE,
    name      text NOT NULL
);
CREATE UNIQUE INDEX ON tags (place_id, lower(name));  -- unique per place, not globally

-- One row per story. Feeds and the canonization job only ever touch this table.
CREATE TABLE stories (
    id                uuid PRIMARY KEY DEFAULT uuidv7(),
    place_id          bigint NOT NULL REFERENCES places,
    author_id         bigint NOT NULL REFERENCES users,
    title             text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    status            smallint NOT NULL DEFAULT 0,  -- 0 open, 1 finished, 2 abandoned, 3 removed
    canon_tip         uuid,                         -- FK added below
    canon_depth       smallint NOT NULL DEFAULT 0,
    next_canon_at     timestamptz,                  -- round deadline; NULL when not open
    score             int NOT NULL DEFAULT 0,       -- sum of canon snippet scores
    hot               double precision NOT NULL DEFAULT 0,
    last_activity_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX stories_place_hot ON stories (place_id, hot DESC, id DESC) WHERE status IN (0,1);
CREATE INDEX stories_place_new ON stories (place_id, id DESC)           WHERE status IN (0,1);
CREATE INDEX stories_hot       ON stories (hot DESC, id DESC)           WHERE status IN (0,1);
CREATE INDEX stories_due       ON stories (next_canon_at)               WHERE status = 0;
CREATE INDEX stories_author    ON stories (author_id, id DESC);

CREATE TABLE story_tags (
    story_id  uuid NOT NULL REFERENCES stories ON DELETE CASCADE,
    tag_id    int  NOT NULL REFERENCES tags    ON DELETE CASCADE,
    PRIMARY KEY (story_id, tag_id)
);
CREATE INDEX ON story_tags (tag_id, story_id);

CREATE TABLE snippets (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    story_id    uuid NOT NULL REFERENCES stories ON DELETE CASCADE,
    parent_id   uuid REFERENCES snippets,           -- the canon snippet it continues; NULL = opening
    author_id   bigint NOT NULL REFERENCES users,
    depth       smallint NOT NULL,
    body        text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 10000),
    is_final    boolean NOT NULL DEFAULT false,
    is_canon    boolean NOT NULL DEFAULT false,
    status      smallint NOT NULL DEFAULT 0,        -- 0 visible, 1 pending approval, 2 removed
    score       int NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    edited_at   timestamptz
) WITH (fillfactor = 90);                           -- headroom for frequent score updates
-- Candidates for the current round, already in winner order (serves listing AND canonization)
CREATE INDEX snippets_candidates ON snippets (parent_id, score DESC, id) WHERE status = 0;
-- The canon chain: read a whole story in one index range scan; also enforces one canon per depth
CREATE UNIQUE INDEX snippets_canon ON snippets (story_id, depth) WHERE is_canon;
-- "A user may only add one continuation per round"
CREATE UNIQUE INDEX snippets_one_per_round ON snippets (parent_id, author_id) WHERE parent_id IS NOT NULL;
CREATE INDEX snippets_author ON snippets (author_id, id DESC);

ALTER TABLE stories ADD FOREIGN KEY (canon_tip) REFERENCES snippets DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE snippet_votes (
    snippet_id  uuid   NOT NULL REFERENCES snippets ON DELETE CASCADE,
    user_id     bigint NOT NULL REFERENCES users    ON DELETE CASCADE,
    value       smallint NOT NULL CHECK (value IN (-1, 1)),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (snippet_id, user_id)                -- also serves "my votes on these ids" via = ANY($2)
);
CREATE INDEX ON snippet_votes (user_id);

CREATE TABLE comments (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    snippet_id  uuid NOT NULL REFERENCES snippets ON DELETE CASCADE,
    parent_id   uuid REFERENCES comments ON DELETE CASCADE,   -- replies
    author_id   bigint NOT NULL REFERENCES users,
    body        text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 5000),
    score       int NOT NULL DEFAULT 0,
    deleted     boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    edited_at   timestamptz
);
CREATE INDEX comments_thread ON comments (snippet_id, parent_id, score DESC, id);  -- parent_id IS NULL = top level
CREATE INDEX comments_author ON comments (author_id, id DESC);

CREATE TABLE comment_votes (                         -- same shape as snippet_votes
    comment_id  uuid   NOT NULL REFERENCES comments ON DELETE CASCADE,
    user_id     bigint NOT NULL REFERENCES users    ON DELETE CASCADE,
    value       smallint NOT NULL CHECK (value IN (-1, 1)),
    PRIMARY KEY (comment_id, user_id)
);

CREATE TABLE notifications (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    kind        smallint NOT NULL,
    data        jsonb NOT NULL,
    read_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX notifications_user   ON notifications (user_id, id DESC);
CREATE INDEX notifications_unread ON notifications (user_id) WHERE read_at IS NULL;  -- badge count

CREATE TABLE badges (                                -- merges profile_badges + profile_badges_shop
    id                smallint PRIMARY KEY,
    name              text NOT NULL,
    image             text NOT NULL,
    description       text NOT NULL,
    color             char(7) NOT NULL CHECK (color ~ '^#[0-9A-Fa-f]{6}$'),
    shop_price        int CHECK (shop_price > 0),   -- NULL = not for sale
    shop_description  text NOT NULL DEFAULT ''
);
CREATE TABLE user_badges (
    user_id    bigint   NOT NULL REFERENCES users ON DELETE CASCADE,
    badge_id   smallint NOT NULL REFERENCES badges,
    earned_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, badge_id)                  -- can't own a badge twice
);
CREATE TABLE pp_ledger (                             -- audit trail; required before Stripe
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users,
    delta       int NOT NULL,
    reason      smallint NOT NULL,                   -- purchase, badge, award, refund…
    ref         text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON pp_ledger (user_id, id DESC);
```

### Hot-path queries

**Continue the story** is one atomic statement. It can only target the current canon tip of an open story, enforces max depth, and forces `is_final` at `MAX_INDEX`:
```sql
INSERT INTO snippets (story_id, parent_id, author_id, depth, body, is_final, status)
SELECT s.id, s.canon_tip, $2, s.canon_depth + 1, $3,
       CASE WHEN s.canon_depth + 1 >= $max THEN true
            WHEN s.canon_depth + 1 <  $min THEN false ELSE $4 END,
       CASE WHEN p.require_approval THEN 1 ELSE 0 END
FROM stories s JOIN places p ON p.id = s.place_id
WHERE s.id = $1 AND s.status = 0 AND s.canon_tip = $5     -- $5 = tip the client saw; stale → 0 rows → 409
RETURNING id;
```

**Vote** is an upsert, which allows changing a vote. The trigger applies the delta to the snippet score and the author's karma. If the snippet is canon, the delta also goes to the story score:
```sql
INSERT INTO snippet_votes (snippet_id, user_id, value) VALUES ($1, $2, $3)
ON CONFLICT (snippet_id, user_id) DO UPDATE SET value = EXCLUDED.value
WHERE snippet_votes.value <> EXCLUDED.value;
```
```sql
CREATE FUNCTION apply_snippet_vote() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE d int := coalesce(NEW.value, 0) - coalesce(OLD.value, 0);
        s record;
BEGIN
    UPDATE snippets SET score = score + d WHERE id = coalesce(NEW.snippet_id, OLD.snippet_id)
        RETURNING author_id, story_id, is_canon INTO s;
    UPDATE users SET karma = karma + d WHERE id = s.author_id;
    IF s.is_canon THEN
        UPDATE stories SET score = score + d WHERE id = s.story_id;   -- story score = sum of canon scores
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER snippet_vote_score AFTER INSERT OR UPDATE OR DELETE ON snippet_votes
    FOR EACH ROW EXECUTE FUNCTION apply_snippet_vote();
```

**Candidates for the current round:** a `(score, id)` cursor (no skipped ties) on an ordered index scan:
```sql
SELECT … FROM snippets
WHERE parent_id = $1 AND status = 0
  AND (score < $2 OR (score = $2 AND id > $3))                  -- first page: omit the cursor clause
ORDER BY score DESC, id LIMIT 20;
```
Ties go to the earliest snippet (uuidv7 `id` ascending). The index, this cursor and the canonization worker all use the same `score DESC, id` order.

**Read a whole story:** `SELECT … FROM snippets WHERE story_id = $1 AND is_canon ORDER BY depth;`. This is a single range scan on `snippets_canon`.

**Feeds:** `WHERE place_id = $1 AND status IN (0,1) AND (hot, id) < ($2, $3) ORDER BY hot DESC, id DESC LIMIT 25` → `stories_place_hot`. "New" uses `id DESC` directly, since uuidv7 is time-ordered.

**Canonization worker:** runs every ~30s from the Rust app. `SKIP LOCKED` makes it safe to run in every app instance, with no pg_cron dependency (many managed Postgres hosts don't offer it). Each run only touches stories that are due. One statement closes every due round: the top candidate becomes canon, and a round with **no** candidates ends the story. The story is `finished` if it reached `MIN_INDEX` depth, otherwise `abandoned` (hidden from feeds, kept on the author's profile):
```sql
WITH due AS (
    SELECT id, canon_tip FROM stories
    WHERE status = 0 AND next_canon_at <= now()
    ORDER BY next_canon_at LIMIT 200
    FOR UPDATE SKIP LOCKED
), round AS (
    SELECT d.id AS story_id, w.id AS snippet_id, w.is_final, w.score
    FROM due d
    LEFT JOIN LATERAL (
        SELECT id, is_final, score FROM snippets
        WHERE parent_id = d.canon_tip AND status = 0
        ORDER BY score DESC, id LIMIT 1               -- top of snippets_candidates, O(log n)
    ) w ON true
), promoted AS (
    UPDATE snippets s SET is_canon = true FROM round r WHERE s.id = r.snippet_id
)
UPDATE stories st SET
    canon_tip        = coalesce(r.snippet_id, st.canon_tip),
    canon_depth      = st.canon_depth + (r.snippet_id IS NOT NULL)::int,
    score            = st.score + coalesce(r.score, 0),
    status           = CASE WHEN r.snippet_id IS NULL
                            THEN CASE WHEN st.canon_depth >= $min_depth THEN 1 ELSE 2 END  -- empty round
                            WHEN r.is_final THEN 1 ELSE 0 END,
    next_canon_at    = CASE WHEN r.snippet_id IS NULL OR r.is_final THEN NULL
                            ELSE now() + interval '24 hours' END,
    last_activity_at = now()
FROM round r WHERE st.id = r.story_id
RETURNING st.id, r.snippet_id, st.status;              -- → fan out "Canon" / "Story finished" notifications
```
The same worker also recomputes `hot` every few minutes, only for stories with `last_activity_at > now() - 7 days`, and purges expired sessions/email tokens.

**Edit a snippet:** the author can edit until the snippet becomes canon. Edits set `edited_at`, and the UI shows an "edited" marker so voters can tell the text changed. The opening snippet is canon from the start, so it stays editable until the first round closes:
```sql
UPDATE snippets sn SET body = $3, edited_at = now()
FROM stories st
WHERE sn.id = $1 AND sn.author_id = $2 AND sn.status = 0 AND st.id = sn.story_id AND st.status = 0
  AND (NOT sn.is_canon OR (sn.depth = 0 AND st.canon_depth = 0));
```
Mods can always remove (`status = 2`) but never edit someone else's text.

**Buy a badge** is race-free by construction. In one transaction:
1. `INSERT INTO user_badges … ON CONFLICT DO NOTHING RETURNING 1`. 0 rows → already owned.
2. `UPDATE users SET plot_points = plot_points - $price WHERE id = $1 AND plot_points >= $price`. 0 rows → rollback, "not enough PP".
3. Insert a `pp_ledger` row, then commit.

The PK prevents buying twice and the `CHECK (plot_points >= 0)` prevents overdraft, even if the app code is wrong.

**Notifications:** drop the trigger entirely. Read with `ORDER BY id DESC LIMIT 50`, which uses the index. Retention runs as a worker job that deletes rows older than 60 days in batches of 10k. If the table ever reaches hundreds of millions of rows, switch to monthly range partitions and `DROP PARTITION`.

### Scaling roadmap (in order, only when metrics demand it)
1. Enable `pg_stat_statements` from day one, and check `EXPLAIN (ANALYZE, BUFFERS)` for every hot query against a seeded dataset (1M snippets, 10M votes).
2. Pool sizing: `max_connections ≈ 2–4 × cores` per instance, with `acquire_timeout` set. Add **PgBouncer** (transaction mode, ≥1.21 with `max_prepared_statements` so diesel-async's cached prepared statements keep working) when you run more than ~3 app instances.
3. Anonymous GETs (feeds, story reader) get `Cache-Control: public, max-age=10, stale-while-revalidate=60` behind a CDN. This removes most read load without Redis.
4. A read replica for feeds/profiles/search.
5. **Vote hot rows:** the per-row trigger handles roughly hundreds of votes/sec on a single viral snippet. If `pg_stat_activity` shows lock waits on `snippets`/`users`/`stories`, switch to batching: votes append to an unlogged `vote_deltas` table, and the worker folds deltas into snippet/story `score` and `karma` every 2s. That collapses N row updates into 1.
6. Realtime (live vote counts, canon events): `LISTEN/NOTIFY` → SSE from axum. No extra infrastructure.
7. Search: a generated `tsvector` column on `stories(title)` + the opening snippet with a GIN index, and `pg_trgm` GIN on `users.username`/`places.slug` for autocomplete.

## 4. Backend changes (Rust)

- **Auth:** a `FromRequestParts` extractor that yields `AuthUser { id, username, role }`, plus `OptionalAuthUser` for public routes, replacing the header plumbing. Session lookup is `sha256(cookie)` → `sessions`, with a short in-process cache (`moka`, 30s TTL) so not every request hits the DB.
- **Argon2 in `spawn_blocking`.** Hashing currently blocks a tokio worker for ~50–100ms per login. Use OWASP params (m=19 MiB, t=2, p=1).
- **Errors:** an `AppError` enum mapped to 400/401/403/404/409/422/429/500. Internal errors are logged, not echoed to the client.
- **Upgrades:** axum 0.8 (paths become `/{id}`), `std::sync::LazyLock` instead of `lazy_static`. Move the SMTP transport into `AppState`, and send email from a `tokio::spawn` so requests don't wait on SMTP.
- **Middleware:** `tower_http` `TraceLayer` + `tracing` (replacing `println!`), compression, body size limit, timeouts, a CORS origin taken from config with all methods allowed, and `tower_governor` rate limits on login/register/resend/vote/post.
- **Data layer: diesel + diesel-async** (switched from sqlx on 2026-10-18).
  - Pooling: `deadpool` via diesel-async's pool feature, `AsyncPgConnection`, sized from config.
  - Simple CRUD goes through the typed DSL against a generated `schema.rs`. It is checked at compile time **without a live database**, so CI needs no `DATABASE_URL` and no `prepare` step.
  - The hot-path statements from §3 use `diesel::sql_query` with `#[derive(QueryableByName)]` structs, kept in one `db/` module with a test each. These are the CTE + `LATERAL` canonization, `ON CONFLICT … DO UPDATE … WHERE` votes, and `FOR UPDATE SKIP LOCKED`. The DSL can't express them, so their SQL is checked by tests rather than the compiler.
  - Migrations: `diesel_migrations::embed_migrations!()`, run at startup through `AsyncConnectionWrapper` inside `spawn_blocking`.
  - TLS: diesel-async connects with tokio-postgres `NoTls` by default. For a managed/remote Postgres, add a custom `ManagerConfig::custom_setup` with `tokio-postgres-rustls`.
  - Tests: each integration test clones a migrated template database (`CREATE DATABASE t_x TEMPLATE storytime_test`, ~50ms) and drops it afterwards.
  - Performance: diesel-async shows lower per-query overhead than sqlx in diesel's published benchmarks, mostly on large result sets. For this app's small, indexed queries, round-trips dominate, so the schema/index work in §3 matters more than the driver.
- **Dev env:** `docker-compose.yml` with `postgres:18` and Mailpit (to catch outgoing mail locally), plus an `.env-example` covering every variable.
- **Layout:** split the code into `routes/` (handlers), `db/` (queries per aggregate), `worker.rs` (canonization, hot, retention), `auth.rs` and `config.rs`.

### API v2 surface
```
POST   /auth/register | /auth/login | /auth/logout | /auth/confirm | /auth/resend
POST   /auth/password/forgot | /auth/password/reset
GET    /me                         PATCH /me
GET    /feed?sort=hot|new|top&cursor=          (global; ?following=1 later)
GET    /places/{slug}              POST /places          PATCH /places/{slug}
GET    /places/{slug}/stories?sort=&tag=&cursor=
POST   /places/{slug}/transfer     /places/{slug}/moderators (POST/DELETE)
POST   /places/{slug}/bans         /places/{slug}/tags (POST/DELETE)
GET    /places/{slug}/queue        POST /snippets/{id}/approve      (require_approval)
POST   /stories                    (title, place, opening body, tags)
GET    /stories/{id}               (story + canon chain + round deadline + my votes)
GET    /stories/{id}/candidates?cursor=
POST   /stories/{id}/continue      (body, is_final, expected_tip)
PATCH  /snippets/{id}              DELETE /snippets/{id}  (author until canon; delete also by mod)
PUT    /snippets/{id}/vote         DELETE /snippets/{id}/vote
GET    /snippets/{id}/comments?parent=&cursor=   POST /snippets/{id}/comments
PATCH  /comments/{id}  DELETE /comments/{id}  PUT|DELETE /comments/{id}/vote
GET    /notifications?cursor=      GET /notifications/unread-count
POST   /notifications/read         (ids[] or all)
GET    /users/{username}           GET /users/{username}/stories|snippets|comments|badges
GET    /shop/badges                POST /shop/badges/{id}/buy
```

## 5. Phased plan

| Phase | Scope | Done when |
|---|---|---|
| **0. Foundation** | axum 0.8 + diesel-async, config, docker-compose (Postgres 18 + Mailpit), the full schema v2 migration from §3 + seed data, error enum, tracing/CORS/limits, `sessions`-based auth extractor with secure cookies, auth routes (register, login, logout, confirm, resend), `GET /me`, `GET /shop/badges`, offline CI. The old sqlx endpoints are removed and rewritten in their own phase. Porting them to diesel on the old schema would be thrown away | Server boots and migrates a fresh DB. Spoofed `id`/`role` headers get 401. Register → confirm → login → `/me` works. CI builds without a database |
| **1. Data layer** | Remaining ports onto v2: places (create, transfer, tags), notifications, public profile, badge purchase. Template-DB test harness | Every pre-rewrite endpoint has a v2 equivalent with integration tests |
| **2. Core loop** | Stories, continue-the-tip, vote upsert + karma, canonization worker, story reader, candidates, feeds (hot/new/top), tags on stories | A story can be played end to end in tests that fake the clock: rounds → final snippet, and empty round → finished or abandoned |
| **3. Social** | Comment replies, comment votes, notifications (reply, canon, your-snippet-won, story-finished), unread count, retention | Reply → notification arrives. A round closing notifies the contributors |
| **4. Places & moderation** | Moderators with perm bitflags, bans, approval queue, remove snippet/comment, edit rules/description, site-wide admin tools | A mod can run a place without DB access |
| **5. Profile & economy** | Public profiles (newest first, paginated), badges, PP ledger, atomic purchase. Stripe checkout + webhook → ledger credit is a separate later step | A purchase race test can't overdraw or double-buy |
| **6. Frontend** | New SvelteKit 2 / Svelte 5 app with `adapter-node`, replacing the old shell (carry over the logo and styles). Pages: feeds, place, story reader (canon chain + candidates + countdown + vote), write/continue editor (markdown), comments, notifications, profile, settings, shop, mod queue | A new user can sign up, confirm, read, write, vote and get notified in the browser |
| **7. Hardening** | Rate limits, load test (`oha`/k6) on the seeded dataset, `EXPLAIN` review of every hot query, `pg_stat_statements` dashboard, backups (`pg_dump`/WAL-G) | p95 < 50ms for feed/story reads at target load |

### Progress

- **Phase 0, done (2026-10-18).** Diesel-async foundation, schema v2 + seed, session auth, auth routes, `/me`, `/shop/badges`. 6 integration tests.
- **Phase 1, done (2026-10-18).**
  - Places: list, show (with tags, moderators, open-story count and the viewer's `my_perms`), create (10k karma or admin), edit, transfer (notifies the new owner), tag add/remove. Moderator permissions are bitflags in `src/places.rs`.
  - Notifications: cursor pagination (`?before=`), unread count, mark read/unread.
  - Public profiles at `/users/{username}`, with badges and owned places.
  - Atomic badge purchase with a PP ledger entry. A concurrency test shows it never overdraws or double-buys.
  - 12 integration tests.
  - Not done: the template-DB harness. Creating and migrating a database per test takes ~0.3s, which is fast enough for now.

- **Phase 2, done (2026-10-18).**
  - Stories: create (with tags), read (canon chain, round info, the viewer's votes), candidates with a `(score, id)` cursor, continue-the-tip (an atomic insert with `expected_tip`, one continuation per user per round, ending rules), edit until canon, withdraw a candidate.
  - Votes: upsert/delete; no self-votes; only canon parts and open-round candidates are votable.
  - Worker: one set-based statement closes due rounds with `SKIP LOCKED` and sends notifications. A 5-minute hot/score refresh and hourly cleanup also run.
  - Feeds: hot, new, top, closing and finished, globally and per place, with tag filters and keyset cursors.
  - 17 integration tests.
  - **Measured on 200k stories / 878k snippets, with generic plans:**
    - A place feed page 3,000 rows deep takes 0.36 ms.
    - Candidates take 0.07 ms.
    - The closing-soon feed takes 0.09 ms.
    - Closing 200 rounds, notifications included, takes 28 ms.
  - **Diesel gotcha:** diesel sends every value as a bind parameter, so a partial-index predicate like `status = $1` stops matching in generic plans. The same feed query went from 0.36 ms to 25 ms (parallel seq scan). Partial-index predicates therefore live in `src/stories.rs` as SQL literals (`listed()`, `open()`, …).
  - Round length is configurable (`ROUND_MINUTES`) for demos.

- **Phase 3, done (2026-10-18).**
  - Comments on any visible part, loaded one level at a time (`?parent=`) with reply counts.
  - Ordering is best-first with a `(score, id)` cursor.
  - Edit is author-only. Delete is a soft delete that keeps the thread shape; authors or moderators with `REMOVE_CONTENT` can do it.
  - Comment votes feed into karma.
  - Notifications: `snippet_comment` for the part's author, `comment_reply` for the parent comment's author (never yourself), plus the Phase 2 `snippet_canon` and `story_finished`.
  - Denormalized `comment_count` on snippets and stories, kept by a trigger, so cards show counts without a COUNT query.
  - Unread counts and retention were already in place (Phases 1–2).
  - 18 integration tests.

- **Phase 4, done (2026-10-18).**
  - Moderators: the owner or an admin sets permission bitflags; moderators can step down.
  - Place bans: temporary or permanent, with a reason. They block writing, voting and commenting in that place only. Owners and admins can't be banned. Banning a moderator takes the owner and removes the role.
  - Approval queue for `require_approval` places: new stories are `pending` (status 4) and visible only to their author and approvers. Approval starts the first round at that moment. Pending continuations join the round on approval, and are retired if their round closed first.
  - Removal: authors withdraw their own candidates. Moderators remove candidates, redact canon parts (`removed: true`, so the chain stays intact), or remove whole stories via their opening or `DELETE /stories/{id}`. Authors can delete their own story while it's only the opening.
  - Site admin tools: account bans (read-only access), roles, PlotPoints adjustments recorded in the ledger. `storytime-backend make-admin <username>` bootstraps the first admin.
  - New notification kinds: approved, rejected, content removed, moderator added, banned.
  - 22 integration tests.

- **Phase 5, done (2026-10-18). Stripe is still to do; design below.**
  - Profiles: stats (stories started, canon parts), plus paginated lists of the user's stories, parts and comments. Abandoned stories stay on the profile; pending ones show only to their author; removed and deleted content is hidden.
  - Account: PlotPoints ledger history, password change (signs out other sessions), email change (re-confirmation required).
  - Forgot/reset password: always answers 204, so it can't reveal which emails exist. Links expire after 1h and are single-use. A reset signs out every session and confirms the email.
  - Admins can award or revoke any badge.
  - 26 integration tests.

- **Phase 6, done (2026-10-18).**
  - New frontend on **SvelteKit 3.1 / Svelte 5** (newer than the planned 2.x; it was the current major) with adapter-node.
  - Pages: home and place feeds (five sorts, tag filters, cursor paging), the story reader (canon spine, open round with a draining clock, candidates, votes, composer with ending rules, threaded comments, edit/withdraw, moderator removal), start a story, profile (stats, badges, stories/parts/comments), notifications, settings (password, email, PlotPoints history), badge shop, moderation (queue, settings, tags, bans, moderators, transfer), and auth (sign in, join, confirm, forgot/reset).
  - Same-origin `/api` proxy, so cookies stay HttpOnly and first-party.
  - Verified in a browser at mobile width (sign in, vote, post, comment, notifications, shop, moderation) and with headless desktop screenshots. `pnpm check` is clean and the production build serves.
  - `scripts/seed_demo.py` fills a dev database with demo content.

- **Phase 7, done (2026-10-18).** Details and runbook: [Operations.md](Operations.md).
  - Pool: wait and create timeouts, a per-connection `statement_timeout`, idle-in-transaction timeout, and a slow-query log (SQL only, never binds). Migrations run on their own connection.
  - A 30s in-process session cache, invalidated on logout, confirmation, password/email changes, and admin bans or role changes.
  - Per-client rate limits (tower_governor) with a `TRUST_PROXY` switch; 429s carry `Retry-After`.
  - Security headers on both tiers, plus a nonce-based CSP on the frontend.
  - Load test on 200k stories: 7.8k req/s on the hot feed (p99 10 ms), 13k on the story view, 33k on cached `/me`. A worst-case single-snippet vote storm stayed consistent at 8k writes/s. EXPLAIN of every remaining hot query showed index scans under 1 ms, so nothing needed fixing.
  - 30 integration tests.

#### Stripe PlotPoints purchases (built 2026-10-18; end-to-end run against Stripe test mode still pending)

What was built (design notes below still hold):
- `GET /shop/plot-points/packs`, `POST /shop/plot-points/checkout {pack}`, `GET /shop/plot-points/sessions/{id}` (the success page polls it), `POST /stripe/webhook`. Packs come from `PP_PACKS=id:points:cents,...`; purchases are off unless `STRIPE_SECRET_KEY` is set.
- Migration `000006_stripe`: the partial unique index, plus a `stripe_purchases` table. `charge.refunded` only names the PaymentIntent, so the table maps it back to the user and points. It also tracks `refunded_points` (partial refunds debit in proportion; `amount_refunded` is cumulative, so redeliveries debit nothing) and `flagged_points`.
- When the balance can't cover a refund, nothing is debited. The amount goes into `flagged_points` and every admin gets a `refund_flagged` notification; they settle it with the existing PlotPoints adjustment.
- Also handles `checkout.session.async_payment_succeeded` (delayed payment methods complete unpaid first). The buyer gets a `plot_points_bought` notification.
- Frontend: a "Buy PlotPoints" section on /shop, plus `/shop/plot-points/success` and `/shop/plot-points/cancel`.
- `tests/stripe.rs`: signature checks (missing, wrong secret, stale, tampered body), concurrent and repeated delivery, partial/full/over-spent refunds, checkout against a fake Stripe API, and the no-keys mode.


1. `POST /shop/plot-points/checkout {pack}` creates a Stripe Checkout Session server-side. Packs and prices live in config; `client_reference_id` carries the user id. It returns the session URL.
2. `POST /stripe/webhook` verifies `Stripe-Signature`: HMAC-SHA256 with the webhook secret, a 5-minute timestamp tolerance, and a constant-time compare. On `checkout.session.completed` with `payment_status = paid`, it credits the user in one transaction.
3. **Idempotency:** add a unique partial index `pp_ledger (ref) WHERE reason = 0`, with `ref` = the Checkout Session id. The ledger insert is `ON CONFLICT DO NOTHING`, and `plot_points` is only incremented when a row was actually inserted. Stripe's webhook retries then can't double-credit.
4. Refunds: `charge.refunded` writes a negative `refund` ledger entry. If the user already spent the points, the balance CHECK refuses; flag the account for an admin instead of going negative.
5. Test locally with `stripe listen --forward-to localhost:5431/stripe/webhook` and test cards.

Account deletion and data export are done (`DELETE /me`, `GET /me/export`); see Operations.md, "Account deletion".

Phases 0→1→2 are sequential (phase 0 now includes the schema, because the ORM switch would otherwise mean porting to the old schema and then again to the new one). After phase 2, phases 3, 4 and 5 are independent of one another, and phase 6 can start against the phase-2 API.

## 6. Decisions (settled 2026-10-18)

1. **Empty round ends the story.** If the deadline hits with zero continuations, the story ends at its current canon tip.
2. **Early end = abandoned.** A story that ends on an empty round before `MIN_INDEX` depth gets `status = 2` (abandoned). It is hidden from feeds and kept on the author's profile. At or past `MIN_INDEX` it is `finished`.
3. **Canon tip only.** Each round, continuations can only target the latest canon snippet. One continuation per user per round.
4. **Fresh start.** There is no production data. Schema v2 is a clean initial migration plus seed data (badges, default place).
5. **Story score = sum of canon snippet scores.** The vote trigger maintains it for canon snippets, and canonization adds the winner's score.
6. **Editing until canon.** Candidates are editable by their author until canonized, with a visible "edited" marker. The opening is editable until the first round closes.
7. **Fresh frontend.** A new SvelteKit 2 / Svelte 5 app with `adapter-node`.

## 7. Frontend design direction

Mockup: [`design/mockup.html`](../design/mockup.html). Open it in a browser and use the switch at the bottom to change between the place feed and the story view.

- **Concept: the story spine.** Canon parts hang off a crimson thread in reading order. The open round sits at the tip with a draining clock ring, and the candidate continuations branch off it, sorted by votes. In feeds the spine shrinks to a row of page ticks: filled = canon parts, ring = the open round, empty = parts still possible (max 9). The row shows depth, progress and the length limit at a glance.
- **Layout:** reddit-like three columns: places on the left, the feed in the middle, place info + "closing soon" on the right. The sidebars collapse at 1080px and 760px. Feed rows are separated by rules inside one panel, with a reddit-style vote rail.
- **Palette:** paper `#F3F5F1`, leaf `#FFFFFF`, ink `#1D2433`, graphite `#5B6475`, rule `#DCE0D8`, ribbon `#A4243B` (canon, upvotes, finished), fountain `#2F5DA8` (the open round, candidates, links, downvotes). There is a matching dark palette.
- **Type:** Literata (reading serif) for story text, titles and place names; Schibsted Grotesk for UI. Story text is 18px/1.72 with a ~64ch measure.
- **Restraint:** the spine and the page ticks are the only decorative devices. There is no gradient decoration and no per-card shadows. The only motion is a small bump on vote, and it respects reduced-motion.
