// @generated automatically by Diesel CLI.

diesel::table! {
    badges (id) {
        id -> Int2,
        name -> Text,
        image -> Text,
        description -> Text,
        #[max_length = 7]
        color -> Bpchar,
        shop_price -> Nullable<Int4>,
        shop_description -> Text,
    }
}

diesel::table! {
    comment_votes (comment_id, user_id) {
        comment_id -> Uuid,
        user_id -> Int8,
        value -> Int2,
    }
}

diesel::table! {
    comments (id) {
        id -> Uuid,
        snippet_id -> Uuid,
        parent_id -> Nullable<Uuid>,
        author_id -> Int8,
        body -> Text,
        score -> Int4,
        deleted -> Bool,
        created_at -> Timestamptz,
        edited_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    email_tokens (token_hash) {
        token_hash -> Bytea,
        user_id -> Int8,
        purpose -> Int2,
        expires_at -> Timestamptz,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    notifications (id) {
        id -> Int8,
        user_id -> Int8,
        kind -> Int2,
        data -> Jsonb,
        read_at -> Nullable<Timestamptz>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    place_bans (place_id, user_id) {
        place_id -> Int8,
        user_id -> Int8,
        until -> Nullable<Timestamptz>,
        reason -> Text,
    }
}

diesel::table! {
    place_moderators (place_id, user_id) {
        place_id -> Int8,
        user_id -> Int8,
        perms -> Int4,
    }
}

diesel::table! {
    places (id) {
        id -> Int8,
        slug -> Text,
        description -> Text,
        rules -> Text,
        owner_id -> Int8,
        require_approval -> Bool,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    pp_ledger (id) {
        id -> Int8,
        user_id -> Int8,
        delta -> Int4,
        reason -> Int2,
        #[sql_name = "ref"]
        ref_ -> Nullable<Text>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    sessions (token_hash) {
        token_hash -> Bytea,
        user_id -> Int8,
        expires_at -> Timestamptz,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    snippet_votes (snippet_id, user_id) {
        snippet_id -> Uuid,
        user_id -> Int8,
        value -> Int2,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    snippets (id) {
        id -> Uuid,
        story_id -> Uuid,
        parent_id -> Nullable<Uuid>,
        author_id -> Int8,
        depth -> Int2,
        body -> Text,
        is_final -> Bool,
        is_canon -> Bool,
        status -> Int2,
        score -> Int4,
        created_at -> Timestamptz,
        edited_at -> Nullable<Timestamptz>,
        comment_count -> Int4,
    }
}

diesel::table! {
    stories (id) {
        id -> Uuid,
        place_id -> Int8,
        author_id -> Int8,
        title -> Text,
        status -> Int2,
        canon_tip -> Nullable<Uuid>,
        canon_depth -> Int2,
        next_canon_at -> Nullable<Timestamptz>,
        score -> Int4,
        hot -> Float8,
        last_activity_at -> Timestamptz,
        comment_count -> Int4,
    }
}

diesel::table! {
    story_tags (story_id, tag_id) {
        story_id -> Uuid,
        tag_id -> Int4,
    }
}

diesel::table! {
    stripe_purchases (session_id) {
        session_id -> Text,
        payment_intent -> Nullable<Text>,
        user_id -> Int8,
        points -> Int4,
        amount -> Int4,
        refunded_points -> Int4,
        flagged_points -> Int4,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    tags (id) {
        id -> Int4,
        place_id -> Int8,
        name -> Text,
    }
}

diesel::table! {
    user_badges (user_id, badge_id) {
        user_id -> Int8,
        badge_id -> Int2,
        earned_at -> Timestamptz,
    }
}

diesel::table! {
    users (id) {
        id -> Int8,
        username -> Text,
        email -> Text,
        pw_hash -> Text,
        role -> Int2,
        banned_until -> Nullable<Timestamptz>,
        karma -> Int4,
        plot_points -> Int4,
        created_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
        display_name -> Text,
    }
}

diesel::joinable!(comment_votes -> comments (comment_id));
diesel::joinable!(comment_votes -> users (user_id));
diesel::joinable!(comments -> snippets (snippet_id));
diesel::joinable!(comments -> users (author_id));
diesel::joinable!(email_tokens -> users (user_id));
diesel::joinable!(notifications -> users (user_id));
diesel::joinable!(place_bans -> places (place_id));
diesel::joinable!(place_bans -> users (user_id));
diesel::joinable!(place_moderators -> places (place_id));
diesel::joinable!(place_moderators -> users (user_id));
diesel::joinable!(places -> users (owner_id));
diesel::joinable!(pp_ledger -> users (user_id));
diesel::joinable!(sessions -> users (user_id));
diesel::joinable!(snippet_votes -> snippets (snippet_id));
diesel::joinable!(snippet_votes -> users (user_id));
diesel::joinable!(snippets -> users (author_id));
diesel::joinable!(stories -> places (place_id));
diesel::joinable!(stories -> users (author_id));
diesel::joinable!(story_tags -> stories (story_id));
diesel::joinable!(story_tags -> tags (tag_id));
diesel::joinable!(stripe_purchases -> users (user_id));
diesel::joinable!(tags -> places (place_id));
diesel::joinable!(user_badges -> badges (badge_id));
diesel::joinable!(user_badges -> users (user_id));

diesel::allow_tables_to_appear_in_same_query!(
    badges,
    comment_votes,
    comments,
    email_tokens,
    notifications,
    place_bans,
    place_moderators,
    places,
    pp_ledger,
    sessions,
    snippet_votes,
    snippets,
    stories,
    story_tags,
    stripe_purchases,
    tags,
    user_badges,
    users,
);
