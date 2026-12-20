-- PostgreSQL dialect of ../sqlite/011_references_category.sql (same version, same tables/columns).
-- Differences: identity PKs, BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: freq_hz needs float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- External links grow beyond canonical allocation references:
-- categorize them (callsign lookup, propagation, listening, ...).
ALTER TABLE external_references ADD COLUMN category TEXT NOT NULL DEFAULT 'regulators';
