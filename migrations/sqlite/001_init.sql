-- Bandscope schema. Kept deliberately portable: plain types, no
-- SQLite-only functions in queries. Moving to PostgreSQL later means
-- swapping the sqlx pool type and giving `id` an identity/serial type;
-- see the README.
CREATE TABLE IF NOT EXISTS allocations (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    lane TEXT NOT NULL,
    freq_low_hz REAL NOT NULL,
    freq_high_hz REAL NOT NULL,
    modes TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    region TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS receivers (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    notes TEXT NOT NULL DEFAULT '',
    ranges_json TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS log_entries (
    id INTEGER PRIMARY KEY,
    heard_at TEXT NOT NULL,
    freq_hz REAL NOT NULL,
    mode TEXT NOT NULL DEFAULT '',
    station TEXT NOT NULL DEFAULT '',
    rst TEXT NOT NULL DEFAULT '',
    receiver TEXT NOT NULL DEFAULT '',
    antenna TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_log_heard_at ON log_entries (heard_at DESC);
CREATE INDEX IF NOT EXISTS idx_log_freq ON log_entries (freq_hz);
CREATE INDEX IF NOT EXISTS idx_alloc_freq ON allocations (freq_low_hz, freq_high_hz);
