-- Feed sort orders. Each index matches one ORDER BY exactly, so every page is a range scan
-- starting at the cursor (no OFFSET). Partial on status keeps them small.

-- Hot rank: log-scaled score plus creation time (newer stories need fewer votes to rank).
-- uuidv7 ids carry their creation time, so stories need no created_at column.
CREATE FUNCTION story_hot(score int, id uuid) RETURNS double precision
    LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT sign(score) * log(greatest(abs(score), 1)) + extract(epoch FROM uuid_extract_timestamp(id)) / 45000
$$;
ALTER TABLE stories ALTER COLUMN hot SET DEFAULT extract(epoch FROM now()) / 45000;

-- Top: canon score.
CREATE INDEX stories_place_top ON stories (place_id, score DESC, id DESC) WHERE status IN (0, 1);
CREATE INDEX stories_top       ON stories (score DESC, id DESC)           WHERE status IN (0, 1);

-- Closing soon: open rounds by deadline (also what the canonization worker scans).
DROP INDEX stories_due;
CREATE INDEX stories_due           ON stories (next_canon_at, id)           WHERE status = 0;
CREATE INDEX stories_place_closing ON stories (place_id, next_canon_at, id) WHERE status = 0;

-- Finished: most recently completed first.
CREATE INDEX stories_finished       ON stories (last_activity_at DESC, id DESC)           WHERE status = 1;
CREATE INDEX stories_place_finished ON stories (place_id, last_activity_at DESC, id DESC) WHERE status = 1;
