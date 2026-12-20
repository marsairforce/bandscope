-- Codes reference: phonetic alphabet, Morse, Q-codes, numeric
-- sign-offs and ten-codes under the same overlay lifecycle.
CREATE TABLE IF NOT EXISTS codes (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    code TEXT NOT NULL,
    meaning TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'seed',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
