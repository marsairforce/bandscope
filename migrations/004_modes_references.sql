-- Modes reference and canonical external references: curated
-- collections under the same overlay lifecycle as allocations/notable.
CREATE TABLE IF NOT EXISTS modes (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    abbreviation TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL,
    bandwidth TEXT NOT NULL DEFAULT '',
    where_used TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    demodulator TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'seed',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS external_references (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    publisher TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL,
    authority TEXT NOT NULL DEFAULT '',
    last_checked TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'seed',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
