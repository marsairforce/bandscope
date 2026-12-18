-- Shortwave Guide reference data: broadcast meter bands and notable
-- listening frequencies. Curated JSON in data/, upserted at startup
-- like allocations/receivers; never user data.
CREATE TABLE IF NOT EXISTS shortwave_bands (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    freq_low_hz REAL NOT NULL,
    freq_high_hz REAL NOT NULL,
    mode TEXT NOT NULL DEFAULT 'AM',
    note TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS notable_frequencies (
    id INTEGER PRIMARY KEY,
    -- Stable identity for future CRUD/settings UI: seed rows carry the
    -- slug from data/notable.json, user-created rows get their own.
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    freq_hz REAL NOT NULL,
    mode TEXT NOT NULL DEFAULT '',
    category TEXT NOT NULL,
    location TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    schedule TEXT NOT NULL DEFAULT '',
    -- 'seed' rows are refreshed from data/notable.json at startup;
    -- 'user' rows (created/edited via the future CRUD UI) are not.
    source TEXT NOT NULL DEFAULT 'seed',
    -- A locked row is never overwritten by seed reconciliation, even
    -- if it still carries source='seed'.
    locked INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_notable_freq ON notable_frequencies (freq_hz);
CREATE INDEX IF NOT EXISTS idx_notable_category ON notable_frequencies (category);
