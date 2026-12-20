-- PostgreSQL dialect of ../sqlite/012_propagation.sql (same version, same tables/columns).
-- Differences: identity PKs, BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: freq_hz needs float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- Day/night character for shortwave broadcast meter bands.
-- Ratings are rules of thumb for a learner, not predictions:
-- poor | fair | good | excellent.
ALTER TABLE shortwave_bands ADD COLUMN day_rating TEXT NOT NULL DEFAULT 'fair';
ALTER TABLE shortwave_bands ADD COLUMN night_rating TEXT NOT NULL DEFAULT 'fair';
ALTER TABLE shortwave_bands ADD COLUMN propagation_note TEXT NOT NULL DEFAULT '';
