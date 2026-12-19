-- PostgreSQL dialect of ../sqlite/005_coordinates.sql (same version, same tables/columns).
-- Differences: identity PKs, BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: freq_hz needs float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- GPS coordinates for map pins. Plain nullable lat/lon (WGS84 decimal
-- degrees): SQLite has no spatial type, and personal-scale pins need
-- none. If this ever moves to PostgreSQL, PostGIS geography(Point)
-- can replace the pair; see PATTERNS.md.
ALTER TABLE log_entries ADD COLUMN latitude DOUBLE PRECISION;
ALTER TABLE log_entries ADD COLUMN longitude DOUBLE PRECISION;
ALTER TABLE notable_frequencies ADD COLUMN latitude DOUBLE PRECISION;
ALTER TABLE notable_frequencies ADD COLUMN longitude DOUBLE PRECISION;
