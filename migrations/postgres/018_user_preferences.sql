-- PostgreSQL dialect of ../sqlite/018_user_preferences.sql (same version, same tables/columns).
-- Differences: BIGINT (Any driver decodes i64).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- Per-user preferences (fleet theme harmonization, 2026-12-20):
-- the viewer's light/dark theme choice, keyed on the Janus subject
-- so it follows them across browsers/devices. Standalone mode is
-- localStorage-only in the UI; the endpoint still accepts the
-- implicit 'local' user (same shape as user_home_locations) so the
-- API is uniform, but the standalone frontend never calls it and
-- never applies a stored 'local' row over localStorage.
--
-- No FK to app_users: the standalone local user has no app_users
-- row, and a preference should survive identity-row churn. The
-- CHECK is the vocabulary: 'dark' | 'light', nothing else, in the
-- database as well as at the API boundary.

CREATE TABLE IF NOT EXISTS user_preferences (
    user_sub TEXT PRIMARY KEY,
    theme TEXT NOT NULL CHECK (theme IN ('dark', 'light')),
    updated_at BIGINT NOT NULL
);
