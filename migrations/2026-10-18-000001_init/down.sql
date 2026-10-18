DROP TABLE IF EXISTS pp_ledger, user_badges, badges, notifications, comment_votes, comments,
    snippet_votes, story_tags, snippets, stories, tags, place_bans, place_moderators, places,
    email_tokens, sessions, users CASCADE;
DROP FUNCTION IF EXISTS apply_snippet_vote(), apply_comment_vote();
