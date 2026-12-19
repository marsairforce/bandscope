-- Overlay data lifecycle: curated collections carry origin + tombstone
-- state in the database (the working store). Seed CSVs live in git;
-- optional gitignored *-user.csv overlays merge over them by key.
ALTER TABLE allocations ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE allocations ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE receivers ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE receivers ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE shortwave_bands ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE shortwave_bands ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE notable_frequencies ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS collection_state (
    collection TEXT PRIMARY KEY,
    last_export_unix INTEGER,
    last_reload_unix INTEGER,
    exported_hash TEXT NOT NULL DEFAULT ''
);
