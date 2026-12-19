-- Glossary: learner terms under the same overlay lifecycle as modes.
-- Jargon must be taught where it is used; definitions are editable in
-- Settings (textarea) and cross-linked from the pages that use them.
CREATE TABLE IF NOT EXISTS glossary (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    term TEXT NOT NULL,
    category TEXT NOT NULL DEFAULT 'radio-basics',
    definition TEXT NOT NULL DEFAULT '',
    see_also TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL DEFAULT 'seed',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
