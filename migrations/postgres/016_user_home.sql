-- PostgreSQL dialect of ../sqlite/016_user_home.sql (same version, same tables/columns).
-- Differences: BIGINT (Any driver decodes i64), DOUBLE PRECISION
-- (REAL would be float4: coordinates need float8 precision and f64 decode).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- Per-user home location (Travis, 2026-12-19): home is personal,
-- not an admin setting. The existing singleton home_location row
-- becomes the instance default/fallback, preserved as-is. It is
-- private to logged-in personal-layer users unless an admin
-- explicitly marks it a public reference point; existing rows
-- therefore default public_reference = 0.
--
-- user_home_locations is keyed on the Janus subject (standalone
-- uses 'local'). No FK to app_users: the standalone local user has
-- no app_users row, and a home should survive identity-row churn.

ALTER TABLE home_location ADD COLUMN public_reference BIGINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS user_home_locations (
    user_sub TEXT PRIMARY KEY,
    label TEXT NOT NULL DEFAULT '',
    latitude DOUBLE PRECISION NOT NULL,
    longitude DOUBLE PRECISION NOT NULL,
    updated_at BIGINT NOT NULL
);
