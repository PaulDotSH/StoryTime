-- StoryTime schema v2. Requires PostgreSQL 18+ (native uuidv7()).
-- Design notes: markdown-vault/Implementation-Plan.md §3.

-- ---------------------------------------------------------------- accounts

CREATE TABLE users (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username      text NOT NULL CHECK (username ~ '^[A-Za-z0-9_]{3,24}$'),
    email         text NOT NULL CHECK (char_length(email) <= 254 AND email LIKE '%_@_%'),
    pw_hash       text NOT NULL,                     -- argon2 PHC string; '!' = cannot log in
    role          smallint NOT NULL DEFAULT 1 CHECK (role IN (1, 2, 3)),  -- 1 unconfirmed, 2 user, 3 admin
    banned_until  timestamptz,                       -- 'infinity' = permanent
    karma         int NOT NULL DEFAULT 0,
    plot_points   int NOT NULL DEFAULT 0 CHECK (plot_points >= 0),
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_key ON users (lower(username));
CREATE UNIQUE INDEX users_email_key    ON users (lower(email));

CREATE TABLE sessions (
    token_hash  bytea PRIMARY KEY,                   -- sha256(token); the raw token only lives in the cookie
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sessions_user_id ON sessions (user_id);
CREATE INDEX sessions_expires_at ON sessions (expires_at);

CREATE TABLE email_tokens (                          -- email confirmation + password reset
    token_hash  bytea PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    purpose     smallint NOT NULL,                   -- 0 confirm email, 1 reset password
    expires_at  timestamptz NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX email_tokens_user_purpose ON email_tokens (user_id, purpose);
CREATE INDEX email_tokens_expires_at ON email_tokens (expires_at);

-- ---------------------------------------------------------------- places

CREATE TABLE places (
    id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    slug              text NOT NULL CHECK (slug ~ '^[a-z0-9_]{3,32}$'),
    description       text NOT NULL CHECK (char_length(description) <= 500),
    rules             text NOT NULL CHECK (char_length(rules) <= 5000),
    owner_id          bigint NOT NULL REFERENCES users,
    require_approval  boolean NOT NULL DEFAULT false,
    created_at        timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX places_slug_key ON places (slug);
CREATE INDEX places_owner_id ON places (owner_id);

CREATE TABLE place_moderators (
    place_id  bigint NOT NULL REFERENCES places ON DELETE CASCADE,
    user_id   bigint NOT NULL REFERENCES users  ON DELETE CASCADE,
    perms     int NOT NULL DEFAULT 0,               -- bitflags, see src/places.rs
    PRIMARY KEY (place_id, user_id)
);
CREATE INDEX place_moderators_user_id ON place_moderators (user_id);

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
    name      text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 32)
);
CREATE UNIQUE INDEX tags_place_name_key ON tags (place_id, lower(name));

-- ---------------------------------------------------------------- stories

-- One row per story. Feeds and the canonization worker only ever scan this table.
CREATE TABLE stories (
    id                uuid PRIMARY KEY DEFAULT uuidv7(),
    place_id          bigint NOT NULL REFERENCES places,
    author_id         bigint NOT NULL REFERENCES users,
    title             text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    status            smallint NOT NULL DEFAULT 0,  -- 0 open, 1 finished, 2 abandoned, 3 removed
    canon_tip         uuid,                         -- last canon snippet; FK added below
    canon_depth       smallint NOT NULL DEFAULT 0,
    next_canon_at     timestamptz,                  -- current round deadline; NULL unless open
    score             int NOT NULL DEFAULT 0,       -- sum of canon snippet scores
    hot               double precision NOT NULL DEFAULT 0,
    last_activity_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX stories_place_hot ON stories (place_id, hot DESC, id DESC) WHERE status IN (0, 1);
CREATE INDEX stories_place_new ON stories (place_id, id DESC)           WHERE status IN (0, 1);
CREATE INDEX stories_hot       ON stories (hot DESC, id DESC)           WHERE status IN (0, 1);
CREATE INDEX stories_due       ON stories (next_canon_at)               WHERE status = 0;
CREATE INDEX stories_author    ON stories (author_id, id DESC);

CREATE TABLE story_tags (
    story_id  uuid NOT NULL REFERENCES stories ON DELETE CASCADE,
    tag_id    int  NOT NULL REFERENCES tags    ON DELETE CASCADE,
    PRIMARY KEY (story_id, tag_id)
);
CREATE INDEX story_tags_tag ON story_tags (tag_id, story_id);

CREATE TABLE snippets (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    story_id    uuid NOT NULL REFERENCES stories ON DELETE CASCADE,
    parent_id   uuid REFERENCES snippets,           -- the canon snippet it continues; NULL = opening
    author_id   bigint NOT NULL REFERENCES users,
    depth       smallint NOT NULL CHECK (depth >= 0),
    body        text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 10000),
    is_final    boolean NOT NULL DEFAULT false,
    is_canon    boolean NOT NULL DEFAULT false,
    status      smallint NOT NULL DEFAULT 0,        -- 0 visible, 1 pending approval, 2 removed
    score       int NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    edited_at   timestamptz
) WITH (fillfactor = 90);
-- Candidates of the open round, already in winner order (listing + canonization).
-- Ties go to the earliest snippet (uuidv7 ascending).
CREATE INDEX snippets_candidates ON snippets (parent_id, score DESC, id) WHERE status = 0;
-- The canon chain: a whole story is one range scan; also enforces one canon part per depth.
CREATE UNIQUE INDEX snippets_canon ON snippets (story_id, depth) WHERE is_canon;
-- One continuation per user per round.
CREATE UNIQUE INDEX snippets_one_per_round ON snippets (parent_id, author_id) WHERE parent_id IS NOT NULL;
CREATE INDEX snippets_author ON snippets (author_id, id DESC);

ALTER TABLE stories ADD CONSTRAINT stories_canon_tip_fkey
    FOREIGN KEY (canon_tip) REFERENCES snippets DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE snippet_votes (
    snippet_id  uuid   NOT NULL REFERENCES snippets ON DELETE CASCADE,
    user_id     bigint NOT NULL REFERENCES users    ON DELETE CASCADE,
    value       smallint NOT NULL CHECK (value IN (-1, 1)),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (snippet_id, user_id)
);
CREATE INDEX snippet_votes_user_id ON snippet_votes (user_id);

-- Applies a vote delta to the snippet, the author's karma and (for canon parts) the story score.
CREATE FUNCTION apply_snippet_vote() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    d int := coalesce(NEW.value, 0) - coalesce(OLD.value, 0);
    s record;
BEGIN
    IF d = 0 THEN
        RETURN NULL;
    END IF;
    UPDATE snippets SET score = score + d
        WHERE id = coalesce(NEW.snippet_id, OLD.snippet_id)
        RETURNING author_id, story_id, is_canon INTO s;
    IF NOT FOUND THEN                                -- snippet is being deleted (cascade)
        RETURN NULL;
    END IF;
    UPDATE users SET karma = karma + d WHERE id = s.author_id;
    IF s.is_canon THEN
        UPDATE stories SET score = score + d WHERE id = s.story_id;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER snippet_votes_apply AFTER INSERT OR UPDATE OR DELETE ON snippet_votes
    FOR EACH ROW EXECUTE FUNCTION apply_snippet_vote();

-- ---------------------------------------------------------------- comments

CREATE TABLE comments (
    id          uuid PRIMARY KEY DEFAULT uuidv7(),
    snippet_id  uuid NOT NULL REFERENCES snippets ON DELETE CASCADE,
    parent_id   uuid REFERENCES comments ON DELETE CASCADE,
    author_id   bigint NOT NULL REFERENCES users,
    body        text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 5000),
    score       int NOT NULL DEFAULT 0,
    deleted     boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    edited_at   timestamptz
);
CREATE INDEX comments_thread ON comments (snippet_id, parent_id, score DESC, id);  -- parent_id IS NULL = top level
CREATE INDEX comments_author ON comments (author_id, id DESC);

CREATE TABLE comment_votes (
    comment_id  uuid   NOT NULL REFERENCES comments ON DELETE CASCADE,
    user_id     bigint NOT NULL REFERENCES users    ON DELETE CASCADE,
    value       smallint NOT NULL CHECK (value IN (-1, 1)),
    PRIMARY KEY (comment_id, user_id)
);
CREATE INDEX comment_votes_user_id ON comment_votes (user_id);

CREATE FUNCTION apply_comment_vote() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    d int := coalesce(NEW.value, 0) - coalesce(OLD.value, 0);
    author bigint;
BEGIN
    IF d = 0 THEN
        RETURN NULL;
    END IF;
    UPDATE comments SET score = score + d
        WHERE id = coalesce(NEW.comment_id, OLD.comment_id)
        RETURNING author_id INTO author;
    IF FOUND THEN
        UPDATE users SET karma = karma + d WHERE id = author;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER comment_votes_apply AFTER INSERT OR UPDATE OR DELETE ON comment_votes
    FOR EACH ROW EXECUTE FUNCTION apply_comment_vote();

-- ---------------------------------------------------------------- notifications

CREATE TABLE notifications (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    kind        smallint NOT NULL,
    data        jsonb NOT NULL DEFAULT '{}',
    read_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX notifications_user   ON notifications (user_id, id DESC);
CREATE INDEX notifications_unread ON notifications (user_id) WHERE read_at IS NULL;

-- ---------------------------------------------------------------- badges & plot points

CREATE TABLE badges (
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
    PRIMARY KEY (user_id, badge_id)
);

CREATE TABLE pp_ledger (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id     bigint NOT NULL REFERENCES users,
    delta       int NOT NULL,
    reason      smallint NOT NULL,                   -- 0 purchase, 1 badge, 2 award, 3 refund, 4 admin
    ref         text,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX pp_ledger_user ON pp_ledger (user_id, id DESC);
