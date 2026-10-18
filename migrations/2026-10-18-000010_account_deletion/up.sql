-- Account deletion anonymizes the row instead of deleting it, so stories, parts and comments
-- keep their author and shape. `display_name` is what the API shows for authors.
ALTER TABLE users ADD COLUMN deleted_at timestamptz;
ALTER TABLE users ADD COLUMN display_name text
    GENERATED ALWAYS AS (CASE WHEN deleted_at IS NULL THEN username ELSE '[deleted]' END) VIRTUAL;
