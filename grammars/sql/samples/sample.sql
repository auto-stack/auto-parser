/*
 * Sample DDL & DML queries for auto-parser SQL grammar
 */
CREATE TABLE users (
    id INT PRIMARY KEY,
    name TEXT NOT NULL,
    active BOOL
);

CREATE VIEW active_users AS
SELECT id, name
FROM users
WHERE active = TRUE AND (id >= 1 OR name != 'anon')
ORDER BY id DESC;

INSERT INTO users (id, name, active) VALUES (1, 'alice', TRUE);

UPDATE users SET name = 'bob', active = FALSE WHERE id = 1 + 0 * 2;
