-- PostgreSQL dialect of ../sqlite/017_backchannel_logout.sql (same version, same tables/columns).
-- Keep in lockstep with the SQLite file; see src/db.rs.
-- OIDC back-channel logout (receiver side): remember which Janus
-- central session (`sid` claim in the ID token) each local session
-- was minted from, so a signed logout token from Janus can delete
-- exactly those local sessions when the central session ends.
-- Nullable: sessions created before this migration, and logins
-- against an older Janus that sends no `sid`, have NULL and are
-- only reachable by a sub-only logout token (delete all of the
-- user's sessions). Sessions are ephemeral auth state and stay
-- excluded from the backend-wizard copy spec (src/backend.rs).

ALTER TABLE sessions ADD COLUMN janus_sid TEXT;
CREATE INDEX IF NOT EXISTS idx_sessions_janus_sid ON sessions (janus_sid);
