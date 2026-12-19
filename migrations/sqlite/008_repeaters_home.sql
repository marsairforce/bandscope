-- Repeaters + home location.
--
-- Repeaters are a USER-LAYER-ONLY collection: repeater directories
-- (RepeaterBook) do not permit offline bundling/redistribution of
-- their data, so data/repeaters.csv ships header-only and real rows
-- arrive via import / `fetch repeaters` (user's own token) into the
-- gitignored overlay + database. See PATTERNS.md.
CREATE TABLE IF NOT EXISTS repeaters (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    callsign TEXT NOT NULL,
    output_freq_hz REAL NOT NULL,
    offset_hz REAL NOT NULL DEFAULT 0,
    tone_hz REAL,
    mode TEXT NOT NULL DEFAULT 'FM',
    city TEXT NOT NULL DEFAULT '',
    province_state TEXT NOT NULL DEFAULT '',
    country TEXT NOT NULL DEFAULT '',
    latitude REAL,
    longitude REAL,
    sponsor TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    retired_as_of TEXT,
    source TEXT NOT NULL DEFAULT 'user',
    locked INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);

-- Where "local" is: one row, stored only in the local database,
-- never in seed/overlay files. Grid is derived from lat/lon.
CREATE TABLE IF NOT EXISTS home_location (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    label TEXT NOT NULL DEFAULT '',
    latitude REAL NOT NULL,
    longitude REAL NOT NULL
);
