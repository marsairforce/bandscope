-- PostgreSQL dialect of ../sqlite/003_overlay.sql (same version, same tables/columns).
-- Differences: identity PKs, BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: freq_hz needs float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- Overlay data lifecycle: curated collections carry origin + tombstone
-- state in the database (the working store). Seed CSVs live in git;
-- optional gitignored *-user.csv overlays merge over them by key.
ALTER TABLE allocations ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE allocations ADD COLUMN deleted BIGINT NOT NULL DEFAULT 0;
ALTER TABLE receivers ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE receivers ADD COLUMN deleted BIGINT NOT NULL DEFAULT 0;
ALTER TABLE shortwave_bands ADD COLUMN source TEXT NOT NULL DEFAULT 'seed';
ALTER TABLE shortwave_bands ADD COLUMN deleted BIGINT NOT NULL DEFAULT 0;
ALTER TABLE notable_frequencies ADD COLUMN deleted BIGINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS collection_state (
    collection TEXT PRIMARY KEY,
    last_export_unix BIGINT,
    last_reload_unix BIGINT,
    exported_hash TEXT NOT NULL DEFAULT ''
);
