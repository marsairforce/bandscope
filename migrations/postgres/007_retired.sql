-- PostgreSQL dialect of ../sqlite/007_retired.sql (same version, same tables/columns).
-- Differences: identity PKs, BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: freq_hz needs float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- Retired notable stations: history preserved, hidden by default in
-- listening lists. ISO yyyy-mm-dd, NULL while a station is on air.
ALTER TABLE notable_frequencies ADD COLUMN retired_as_of TEXT;
