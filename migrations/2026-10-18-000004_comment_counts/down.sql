DROP TRIGGER IF EXISTS comments_count ON comments;
DROP FUNCTION IF EXISTS count_comment();
ALTER TABLE stories DROP COLUMN IF EXISTS comment_count;
ALTER TABLE snippets DROP COLUMN IF EXISTS comment_count;
