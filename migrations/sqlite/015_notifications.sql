-- Notifications: app-local, per-recipient inbox rows keyed on the
-- Janus subject. Janus owns identity; Bandscope owns events worth
-- telling a person about (club membership in v1). Title/body/link
-- and the actor name are snapshots, so a notification stays readable
-- after a club is renamed/deleted or a display name changes.
-- club_id is provenance, not the payload: ON DELETE SET NULL keeps
-- e.g. a "club deleted" notice after its club row is gone.
-- link_url is an internal path only (enforced in src/notifications.rs).

CREATE TABLE IF NOT EXISTS notifications (
    id INTEGER PRIMARY KEY,
    user_sub TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    link_url TEXT NOT NULL DEFAULT '/',
    actor_sub TEXT,
    actor_name TEXT NOT NULL DEFAULT '',
    club_id INTEGER REFERENCES clubs(id) ON DELETE SET NULL,
    read_at INTEGER,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_notifications_recipient
    ON notifications (user_sub, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_notifications_unread
    ON notifications (user_sub) WHERE read_at IS NULL;
