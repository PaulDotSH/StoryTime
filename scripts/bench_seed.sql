-- Load-test dataset: 20k users, 55 places, 200k stories, ~880k snippets, 1,000 sessions.
-- Run against an EMPTY, freshly migrated database (never production):
--   createdb storytime_bench
--   DATABASE_URL=.../storytime_bench diesel migration run
--   psql .../storytime_bench -f scripts/bench_seed.sql
-- Session tokens are 'bench-<user id>' (send as the st_session cookie).

\timing on

INSERT INTO users (username, email, pw_hash, role)
SELECT 'user' || g, 'user' || g || '@bench.invalid', '!', 2 FROM generate_series(1, 20000) g;

INSERT INTO places (slug, description, rules, owner_id)
SELECT 'place' || g, 'Place ' || g, '', 1 FROM generate_series(1, 50) g;

-- Stories spread over the past ~4.5 months; 10% finished, ~5% abandoned, the rest open.
INSERT INTO stories (id, place_id, author_id, title, status, canon_depth, next_canon_at, score, last_activity_at)
SELECT uuidv7(-(g * interval '1 minute')), 1 + (g % 55), 2 + (g % 20000), 'Story ' || g,
       CASE WHEN g % 10 = 0 THEN 1 WHEN g % 17 = 0 THEN 2 ELSE 0 END,
       0, now() + (g % 1440) * interval '1 minute', (g * 7919) % 500, now() - g * interval '1 minute'
FROM generate_series(1, 200000) g;
UPDATE stories SET next_canon_at = NULL WHERE status <> 0;

-- Openings (canon) and the canon tip.
INSERT INTO snippets (story_id, author_id, depth, body, is_canon, score)
SELECT id, author_id, 0, repeat('Once upon a time. ', 20), true, score FROM stories;
UPDATE stories st SET canon_tip = sn.id FROM snippets sn WHERE sn.story_id = st.id;
UPDATE stories SET hot = story_hot(score, id);

-- Four candidates per open story.
INSERT INTO snippets (story_id, parent_id, author_id, depth, body, score)
SELECT st.id, st.canon_tip, 2 + (((hashtext(st.id::text) & 1048575) + k) % 20000), 1, repeat('And then. ', 30),
       (k * 37 + (hashtext(st.id::text) & 1048575)) % 60 - 10
FROM stories st, generate_series(1, 4) k WHERE st.status = 0;

INSERT INTO sessions (token_hash, user_id, expires_at)
SELECT sha256(convert_to('bench-' || id, 'UTF8')), id, now() + interval '30 days'
FROM users WHERE username LIKE 'user%' AND id <= 1001;

ANALYZE;
SELECT (SELECT count(*) FROM stories) AS stories, (SELECT count(*) FROM snippets) AS snippets;
