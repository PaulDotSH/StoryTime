-- Reference data: badges (images in assets/badges/), the system account and the starter places.

INSERT INTO badges (id, name, image, description, color, shop_price) VALUES
    (1, 'Apple branch',         'apple-branch.svg',     'Bathed in the gentle hues of twilight, a solitary apple dangles from a timeworn branch.', '#C72E2D', 513),
    (2, 'Caffeine Connoisseur', 'coffee.svg',           'The elixir of productivity.', '#6F4E37', 500),
    (3, 'Diamond',              'diamond.svg',          'True wealth is refined through time, pressure and hard work.', '#33B1B5', 5000),
    (4, 'Christmas tree',       'christmas-tree.svg',   'For true lovers of Christmas.', '#1DCF43', 500),
    (5, 'Crown',                'crown.svg',            'Royalty among storytellers.', '#CFA81D', 512),
    (6, 'Flower',               'flower.svg',           'Beauty, nature and calmness.', '#C90000', 542),
    (7, 'Magnifying glass',     'magnifying-glass.svg', 'For people fascinated by mystery and puzzles.', '#1DCF43', 221),
    (8, 'Master wizard hat',    'wizard-hat.svg',       'A hat woven with celestial symbols, hinting at a young sorcerer''s magical journey.', '#A15727', 777);

-- The system account owns the starter places. pw_hash '!' is not a valid hash, so nobody can log in as it.
INSERT INTO users (username, email, pw_hash, role) VALUES ('storytime', 'system@storytime.invalid', '!', 3);

INSERT INTO places (slug, description, rules, owner_id)
SELECT p.slug, p.description, 'Continue the story; don''t restart it. Mark content warnings with tags.', u.id
FROM users u, (VALUES
    ('fantasy', 'Dragons, curses, small villages with big secrets.'),
    ('scifi',   'Starships, strange signals and the near future.'),
    ('horror',  'Things that knock after midnight.'),
    ('mystery', 'Locked rooms, missing heirs and unreliable narrators.'),
    ('romance', 'Slow burns, second chances and meet-cutes.')
) AS p(slug, description)
WHERE u.username = 'storytime';
