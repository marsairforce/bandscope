-- Janus indoctrination (Phase A): local sessions, app-user side table
-- keyed on the Janus subject, OIDC login flows, per-user logbook.
-- Clubs (Phase B) will add their own tables keyed on sub; nothing
-- here anticipates them beyond app_users existing.

CREATE TABLE IF NOT EXISTS app_users (
    sub TEXT PRIMARY KEY,
    username TEXT NOT NULL DEFAULT '',
    display_name TEXT NOT NULL DEFAULT '',
    picture TEXT,
    colour TEXT NOT NULL DEFAULT '#22d3ee',
    roles_json TEXT NOT NULL DEFAULT '[]',
    first_seen_at INTEGER NOT NULL,
    last_login_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    sub TEXT NOT NULL REFERENCES app_users(sub) ON DELETE CASCADE,
    csrf_hash TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sessions_sub ON sessions (sub);

CREATE TABLE IF NOT EXISTS auth_flows (
    state_hash TEXT PRIMARY KEY,
    nonce TEXT NOT NULL,
    code_verifier TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

-- Existing entries belong to the standalone local user. The first
-- Janus admin login claims them (see src/auth.rs).
ALTER TABLE log_entries ADD COLUMN owner_sub TEXT NOT NULL DEFAULT 'local';
CREATE INDEX IF NOT EXISTS idx_log_owner ON log_entries (owner_sub);
