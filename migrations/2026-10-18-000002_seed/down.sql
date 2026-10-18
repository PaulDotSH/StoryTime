DELETE FROM places WHERE owner_id = (SELECT id FROM users WHERE username = 'storytime');
DELETE FROM users WHERE username = 'storytime';
DELETE FROM badges WHERE id BETWEEN 1 AND 8;
