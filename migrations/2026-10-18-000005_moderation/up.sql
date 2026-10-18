-- Moderation queue. Story status 4 = pending approval (in places with require_approval);
-- snippet status 1 = pending, 3 = canon part redacted by a moderator.
-- Pending rows are few at any time, so a tiny partial index finds them all.
CREATE INDEX snippets_pending ON snippets (id) WHERE status = 1;
