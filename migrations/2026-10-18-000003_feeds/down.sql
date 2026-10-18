DROP INDEX IF EXISTS stories_place_top, stories_top, stories_place_closing, stories_finished, stories_place_finished;
DROP INDEX IF EXISTS stories_due;
CREATE INDEX stories_due ON stories (next_canon_at) WHERE status = 0;
ALTER TABLE stories ALTER COLUMN hot SET DEFAULT 0;
DROP FUNCTION IF EXISTS story_hot(int, uuid);
