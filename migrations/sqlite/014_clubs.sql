-- Clubs (Phase B): Bandscope-local side tables keyed on the Janus
-- subject, per the USER-MODEL rule (app-specific data lives in the
-- app, keyed on sub; Janus knows nothing about clubs).
--
-- A club has one owner (its creator; the owner manages membership
-- and cannot leave — delete the club instead), members who are
-- active or inactive, and a per-club share_logbook opt-in on the
-- membership row (default off, Travis's call 2026-12-19): sharing
-- your personal logbook with one club says nothing about another.
--
-- Logbook rows: personal entry = club_id NULL, owner_sub = the user.
-- Club entry = club_id set, author_sub = who logged it, and
-- owner_sub = author_sub too (kept simple: owner_sub always names a
-- person, club_id says which log the row belongs to). Personal
-- queries must filter club_id IS NULL or club rows would leak into
-- the author's personal log.

CREATE TABLE IF NOT EXISTS clubs (
    id INTEGER PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    about TEXT NOT NULL DEFAULT '',
    website_url TEXT NOT NULL DEFAULT '',
    created_by_sub TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS club_members (
    club_id INTEGER NOT NULL REFERENCES clubs(id) ON DELETE CASCADE,
    user_sub TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    member_since TEXT NOT NULL,
    share_logbook INTEGER NOT NULL DEFAULT 0,
    joined_at INTEGER NOT NULL,
    PRIMARY KEY (club_id, user_sub)
);
CREATE INDEX IF NOT EXISTS idx_club_members_user ON club_members (user_sub);

CREATE TABLE IF NOT EXISTS club_join_requests (
    id INTEGER PRIMARY KEY,
    club_id INTEGER NOT NULL REFERENCES clubs(id) ON DELETE CASCADE,
    user_sub TEXT NOT NULL,
    message TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'declined')),
    created_at INTEGER NOT NULL,
    decided_at INTEGER,
    decided_by TEXT
);
-- One pending request per person per club; a declined request does
-- not block asking again later.
CREATE UNIQUE INDEX IF NOT EXISTS idx_club_join_pending
    ON club_join_requests (club_id, user_sub) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_club_join_club
    ON club_join_requests (club_id, status);

ALTER TABLE log_entries ADD COLUMN club_id INTEGER REFERENCES clubs(id);
ALTER TABLE log_entries ADD COLUMN author_sub TEXT;
UPDATE log_entries SET author_sub = owner_sub WHERE author_sub IS NULL;
CREATE INDEX IF NOT EXISTS idx_log_club ON log_entries (club_id);
