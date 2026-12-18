-- Seeded country reference rows for the Regions drill-in map:
-- curated collection under the same overlay lifecycle as modes/
-- references. Unseeded countries still render from bundled geometry.
CREATE TABLE IF NOT EXISTS countries (
    id INTEGER PRIMARY KEY,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    region TEXT NOT NULL DEFAULT '',
    regulator TEXT NOT NULL DEFAULT '',
    reference_url TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'seed',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
