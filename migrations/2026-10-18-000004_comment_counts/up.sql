-- Comment counters for cards ("88 comments") and parts ("34 comments") without COUNT queries.
-- Deleted comments are soft-deleted and keep counting, like reddit's "[deleted]".
ALTER TABLE snippets ADD COLUMN comment_count int NOT NULL DEFAULT 0;
ALTER TABLE stories  ADD COLUMN comment_count int NOT NULL DEFAULT 0;

CREATE FUNCTION count_comment() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    story uuid;
BEGIN
    UPDATE snippets SET comment_count = comment_count + 1
        WHERE id = NEW.snippet_id
        RETURNING story_id INTO story;
    UPDATE stories SET comment_count = comment_count + 1 WHERE id = story;
    RETURN NULL;
END $$;
CREATE TRIGGER comments_count AFTER INSERT ON comments
    FOR EACH ROW EXECUTE FUNCTION count_comment();
