//! "Change backend" migration: move Bandscope's data from the
//! current database to a new one (SQLite <-> PostgreSQL), the
//! JamWiki/Gogs setup-wizard shape, mirrored from Janus Phase 1.5.
//!
//! The contract, same as Janus:
//!   * The app NEVER writes `.env`. In a Kubernetes/Helm deployment
//!     that file is a managed secret; the wizard tests, migrates,
//!     then tells the operator what to update (`DATABASE_URL`,
//!     plus `BANDSCOPE_DB_SCHEMA` when a schema is in play). They
//!     restart Bandscope pointing at the new backend. The old
//!     database is untouched and remains the fallback.
//!   * Target credentials exist only for the duration of one
//!     request: never stored, never logged. Failure diagnostics
//!     give the admin an actionable error *category* (unreachable,
//!     auth failed, no pg_hba entry, ...); the server log gets the
//!     sanitized underlying detail; neither ever contains the
//!     password or a credential-bearing URL.
//!   * Sessions and auth flows do NOT migrate. They are ephemeral
//!     by design — everyone logs in again on the new backend,
//!     which is also what you want after a backend move. App
//!     users, clubs, memberships, join requests, notifications,
//!     log entries, default + per-user home locations, per-user
//!     theme preferences, collection state and every
//!     reference/seed table do migrate, ids preserved.
//!   * Seed/overlay files are untouched: rows copy as-is (source,
//!     locked and tombstone flags included), `*-user.csv` overlays
//!     remain files in DATA_DIR, and Reload seed data keeps
//!     working after the switch exactly as before.
//!   * A non-empty target is refused unless the operator
//!     explicitly confirms a wipe (typed WIPE in the wizard,
//!     `--wipe` in the CLI). "Non-empty" means: any table
//!     Bandscope does not own, or any Bandscope table with rows.
//!     An already-migrated but empty Bandscope schema is fine
//!     (migrations are idempotent).
//!
//! Gating (Travis, 2026-12-19): the wizard lives on the Settings
//! page under `/api/settings/backend*`, which the auth middleware
//! already classifies Admin — standalone mode's implicit local
//! user can run it (single local user), Janus mode requires the
//! app admin role; anonymous/read/edit are denied by the same
//! middleware as every other Settings endpoint, CSRF included.
//! There is no password re-entry: Bandscope has no local password
//! to re-enter (identity is Janus's), so admin role + CSRF +
//! attempt rate limiting is the control.
//!
//! This module is shared by the Settings wizard (handlers below)
//! and the CLI twin (`bandscope migrate-db` / `bandscope test-db`
//! in main.rs), so the headless/Kubernetes-job path runs exactly
//! the same code.

use crate::auth::CurrentUser;
use crate::db::{Backend, DbConfig, Pool};
use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    extract::{ConnectInfo, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

/// Tables copied, in foreign-key order (parents before children,
/// so FK constraints hold at every step). Column lists are
/// explicit — never `SELECT *` — so a schema change breaks this
/// loudly in review instead of silently copying the wrong shape.
/// When a migration adds a table/column, extend this list in the
/// same commit (the spec test below pins the exclusions).
struct TableSpec {
    name: &'static str,
    /// (column, kind). Every column is INTEGER/BIGINT,
    /// REAL/DOUBLE PRECISION or TEXT in both dialects; that
    /// portability is what makes this copy a simple value shuffle
    /// with no type translation.
    columns: &'static [(&'static str, Kind)],
    order_by: &'static str,
    /// Has an identity/serial `id` whose sequence needs resetting
    /// after inserting explicit ids (Postgres only).
    has_identity: bool,
}

#[derive(Clone, Copy)]
enum Kind {
    Int,
    Text,
    Real,
}

use Kind::{Int, Real, Text};

const TABLES: &[TableSpec] = &[
    // Reference/seed collections + settings state: no FKs, copy
    // as-is (source/locked/deleted flags travel with the rows).
    TableSpec {
        name: "allocations",
        columns: &[
            ("id", Int), ("name", Text), ("lane", Text),
            ("freq_low_hz", Real), ("freq_high_hz", Real), ("modes", Text),
            ("description", Text), ("region", Text), ("source", Text),
            ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "receivers",
        columns: &[
            ("id", Int), ("name", Text), ("notes", Text),
            ("ranges_json", Text), ("source", Text), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "shortwave_bands",
        columns: &[
            ("id", Int), ("name", Text), ("freq_low_hz", Real),
            ("freq_high_hz", Real), ("mode", Text), ("note", Text),
            ("source", Text), ("deleted", Int), ("day_rating", Text),
            ("night_rating", Text), ("propagation_note", Text),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "notable_frequencies",
        columns: &[
            ("id", Int), ("slug", Text), ("name", Text), ("freq_hz", Real),
            ("mode", Text), ("category", Text), ("location", Text),
            ("description", Text), ("schedule", Text), ("source", Text),
            ("locked", Int), ("latitude", Real), ("longitude", Real),
            ("deleted", Int), ("retired_as_of", Text),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "modes",
        columns: &[
            ("id", Int), ("slug", Text), ("name", Text),
            ("abbreviation", Text), ("category", Text), ("bandwidth", Text),
            ("where_used", Text), ("description", Text),
            ("demodulator", Text), ("notes", Text), ("source", Text),
            ("locked", Int), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "external_references",
        columns: &[
            ("id", Int), ("slug", Text), ("title", Text),
            ("publisher", Text), ("url", Text), ("authority", Text),
            ("last_checked", Text), ("source", Text), ("locked", Int),
            ("deleted", Int), ("category", Text),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "countries",
        columns: &[
            ("id", Int), ("code", Text), ("name", Text), ("region", Text),
            ("regulator", Text), ("reference_url", Text), ("notes", Text),
            ("source", Text), ("locked", Int), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "repeaters",
        columns: &[
            ("id", Int), ("slug", Text), ("callsign", Text),
            ("output_freq_hz", Real), ("offset_hz", Real), ("tone_hz", Real),
            ("mode", Text), ("city", Text), ("province_state", Text),
            ("country", Text), ("latitude", Real), ("longitude", Real),
            ("sponsor", Text), ("notes", Text), ("retired_as_of", Text),
            ("source", Text), ("locked", Int), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "home_location",
        columns: &[
            ("id", Int), ("label", Text), ("latitude", Real),
            ("longitude", Real), ("public_reference", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "glossary",
        columns: &[
            ("id", Int), ("slug", Text), ("term", Text), ("category", Text),
            ("definition", Text), ("see_also", Text), ("source", Text),
            ("locked", Int), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "codes",
        columns: &[
            ("id", Int), ("slug", Text), ("kind", Text), ("code", Text),
            ("meaning", Text), ("detail", Text), ("sort_order", Int),
            ("source", Text), ("locked", Int), ("deleted", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "collection_state",
        columns: &[
            ("collection", Text), ("last_export_unix", Int),
            ("last_reload_unix", Int), ("exported_hash", Text),
        ],
        order_by: "collection",
        has_identity: false,
    },
    // People and their data. app_users before clubs/logbook for
    // readability; the only real FKs are clubs -> members /
    // join requests / log_entries / notifications.
    TableSpec {
        name: "app_users",
        columns: &[
            ("sub", Text), ("username", Text), ("display_name", Text),
            ("picture", Text), ("colour", Text), ("roles_json", Text),
            ("first_seen_at", Int), ("last_login_at", Int),
        ],
        order_by: "sub",
        has_identity: false,
    },
    TableSpec {
        name: "user_home_locations",
        columns: &[
            ("user_sub", Text), ("label", Text), ("latitude", Real),
            ("longitude", Real), ("updated_at", Int),
        ],
        order_by: "user_sub",
        has_identity: false,
    },
    TableSpec {
        name: "user_preferences",
        columns: &[
            ("user_sub", Text), ("theme", Text), ("updated_at", Int),
        ],
        order_by: "user_sub",
        has_identity: false,
    },
    TableSpec {
        name: "clubs",
        columns: &[
            ("id", Int), ("slug", Text), ("name", Text), ("about", Text),
            ("website_url", Text), ("created_by_sub", Text),
            ("created_at", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "club_members",
        columns: &[
            ("club_id", Int), ("user_sub", Text), ("role", Text),
            ("status", Text), ("member_since", Text),
            ("share_logbook", Int), ("joined_at", Int),
        ],
        order_by: "club_id, user_sub",
        has_identity: false,
    },
    TableSpec {
        name: "club_join_requests",
        columns: &[
            ("id", Int), ("club_id", Int), ("user_sub", Text),
            ("message", Text), ("status", Text), ("created_at", Int),
            ("decided_at", Int), ("decided_by", Text),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "log_entries",
        columns: &[
            ("id", Int), ("heard_at", Text), ("freq_hz", Real),
            ("mode", Text), ("station", Text), ("rst", Text),
            ("receiver", Text), ("antenna", Text), ("notes", Text),
            ("latitude", Real), ("longitude", Real), ("owner_sub", Text),
            ("club_id", Int), ("author_sub", Text),
        ],
        order_by: "id",
        has_identity: true,
    },
    TableSpec {
        name: "notifications",
        columns: &[
            ("id", Int), ("user_sub", Text), ("kind", Text),
            ("title", Text), ("body", Text), ("link_url", Text),
            ("actor_sub", Text), ("actor_name", Text), ("club_id", Int),
            ("read_at", Int), ("created_at", Int),
        ],
        order_by: "id",
        has_identity: true,
    },
];

/// Every table Bandscope owns (copied or deliberately not). Used
/// to decide whether a target is "non-empty": unknown tables or
/// rows in known tables both count. `sessions` and `auth_flows`
/// are the deliberate exclusions — ephemeral auth state.
const BANDSCOPE_TABLES: &[&str] = &[
    "allocations", "receivers", "log_entries", "shortwave_bands",
    "notable_frequencies", "collection_state", "modes",
    "external_references", "countries", "repeaters", "home_location",
    "glossary", "codes", "app_users", "sessions", "auth_flows",
    "clubs", "club_members", "club_join_requests", "notifications",
    "user_home_locations", "user_preferences",
    "_sqlx_migrations",
];

#[derive(Debug, Clone)]
pub struct Target {
    pub backend: Backend,
    /// Full connection URL, credentials included. Lives only in
    /// memory for one request; returned to the admin in the
    /// completion screen (they typed it), never persisted.
    pub url: String,
    /// Human display with NO password:
    /// `postgres bandscope@host:5432/app_dev (schema bandscope)`
    /// or `sqlite /app/db/bandscope.db`. This is the form that may
    /// appear in logs.
    pub display: String,
    /// `DATABASE_URL=…` with the password masked, for display.
    pub env_assignment_masked: String,
    /// Pieces of the display, kept separately so error messages
    /// can name the host/port/user/database the operator typed.
    /// No password field exists here on purpose.
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    /// Postgres schema Bandscope should live in inside
    /// `database` (shared-database deployments: e.g. database
    /// `app_dev`, schema `bandscope`). Empty = `public`
    /// (pinned as search_path, never Postgres's `"$user",public`
    /// default). Always empty for SQLite.
    pub schema: String,
}

impl Target {
    /// The environment the operator must set after migrating: the
    /// URL, plus BANDSCOPE_DB_SCHEMA when a schema is in play
    /// (the schema is not part of the URL; Bandscope applies it
    /// as search_path on every pooled connection).
    pub fn env_assignment(&self) -> String {
        if self.schema.is_empty() {
            format!("DATABASE_URL={}", self.url)
        } else {
            format!("DATABASE_URL={}\nBANDSCOPE_DB_SCHEMA={}", self.url, self.schema)
        }
    }

    /// Effective schema for catalog scoping: an explicit schema,
    /// or `public` when none was chosen. Non-empty checks and
    /// wipe NEVER look outside this schema — in a shared database
    /// the other schemas are somebody else's data.
    pub fn effective_schema(&self) -> &str {
        if self.schema.is_empty() { "public" } else { &self.schema }
    }
}

/// Is `target` the same database (and schema) as `current`?
///
/// Compared on normalized identity, never on the display string:
/// display spellings differ for the same database — an omitted
/// `:5432`, host case, `localhost` vs `127.0.0.1`, a blank schema
/// vs explicit `public`, a SQLite path spelled through `.`/`..`
/// or a symlinked directory. A guard that misses those lets a
/// wipe destroy the only copy, so normalization errs toward
/// "same": the username is ignored (same database+schema under
/// another login is still the same data).
fn same_database(current: &Target, target: &Target) -> bool {
    if current.backend != target.backend {
        return false;
    }
    match current.backend {
        Backend::Postgres => {
            fn norm_host(h: &str) -> String {
                let h = h.trim().trim_end_matches('.').to_ascii_lowercase();
                match h.as_str() {
                    "127.0.0.1" | "::1" | "[::1]" => "localhost".to_string(),
                    _ => h,
                }
            }
            fn norm_port(p: u16) -> u16 {
                if p == 0 { 5432 } else { p }
            }
            norm_host(&current.host) == norm_host(&target.host)
                && norm_port(current.port) == norm_port(target.port)
                && current.database == target.database
                && current.effective_schema() == target.effective_schema()
        }
        Backend::Sqlite => {
            fn norm_path(p: &str) -> std::path::PathBuf {
                use std::path::{Component, Path, PathBuf};
                let path = Path::new(p);
                // Existing file (or symlinked parent) resolves
                // through the filesystem; a not-yet-created
                // target canonicalizes via its parent.
                if let Ok(c) = std::fs::canonicalize(path) {
                    return c;
                }
                if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
                    && let Ok(c) = std::fs::canonicalize(parent)
                {
                    return c.join(name);
                }
                // Lexical fallback: absolutize, fold `.`/`..`.
                let abs = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    std::env::current_dir()
                        .unwrap_or_else(|_| PathBuf::from("/"))
                        .join(path)
                };
                let mut out = PathBuf::new();
                for comp in abs.components() {
                    match comp {
                        Component::CurDir => {}
                        Component::ParentDir => {
                            out.pop();
                        }
                        c => out.push(c.as_os_str()),
                    }
                }
                out
            }
            current.database == target.database
                || norm_path(&current.database) == norm_path(&target.database)
        }
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Build a target from the wizard form fields.
#[allow(clippy::too_many_arguments)]
pub fn target_from_form(
    kind: &str,
    host: &str,
    port: u16,
    database: &str,
    username: &str,
    password: &str,
    sqlite_path: &str,
    schema: &str,
) -> Result<Target> {
    match kind {
        "postgres" => {
            let host = host.trim();
            let database = database.trim();
            let username = username.trim();
            // Host goes into a URL authority; reject anything that
            // could smuggle in a different authority/path.
            anyhow::ensure!(
                !host.is_empty()
                    && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)),
                "invalid host"
            );
            anyhow::ensure!(port > 0, "invalid port");
            anyhow::ensure!(
                !database.is_empty() && !username.is_empty(),
                "database and username required"
            );
            let schema = schema.trim();
            anyhow::ensure!(
                schema.is_empty() || crate::db::valid_schema_name(schema),
                "invalid schema name (plain identifier, no pg_ prefix)"
            );
            let url = format!(
                "postgres://{}:{}@{}:{}/{}",
                percent_encode(username),
                percent_encode(password),
                host,
                port,
                percent_encode(database),
            );
            let display = if schema.is_empty() {
                format!("postgres {username}@{host}:{port}/{database}")
            } else {
                format!("postgres {username}@{host}:{port}/{database} (schema {schema})")
            };
            let mut env_assignment_masked = format!(
                "DATABASE_URL=postgres://{}:••••@{}:{}/{}",
                percent_encode(username),
                host,
                port,
                percent_encode(database),
            );
            if !schema.is_empty() {
                env_assignment_masked.push_str(&format!("\nBANDSCOPE_DB_SCHEMA={schema}"));
            }
            Ok(Target {
                backend: Backend::Postgres,
                display,
                env_assignment_masked,
                url,
                host: host.to_string(),
                port,
                database: database.to_string(),
                username: username.to_string(),
                schema: schema.to_string(),
            })
        }
        "sqlite" => {
            let path = sqlite_path.trim();
            anyhow::ensure!(!path.is_empty() && !path.contains('?'), "invalid sqlite path");
            let url = format!("sqlite://{path}?mode=rwc");
            Ok(Target {
                backend: Backend::Sqlite,
                display: format!("sqlite {path}"),
                env_assignment_masked: format!("DATABASE_URL={url}"),
                url,
                host: String::new(),
                port: 0,
                database: path.to_string(),
                username: String::new(),
                schema: String::new(),
            })
        }
        _ => bail!("unknown database type"),
    }
}

/// Build a target from a URL (CLI `--to`, and describing the
/// current backend). Display/masked forms strip the password.
#[allow(dead_code)] // convenience wrapper; used by tests
pub fn target_from_url(url: &str) -> Result<Target> {
    target_from_url_schema(url, "")
}

/// As above, with a Postgres schema (CLI `--schema`, or the
/// current backend's BANDSCOPE_DB_SCHEMA for display).
pub fn target_from_url_schema(url: &str, schema: &str) -> Result<Target> {
    let schema = schema.trim();
    anyhow::ensure!(
        schema.is_empty() || crate::db::valid_schema_name(schema),
        "invalid schema name (plain identifier, no pg_ prefix)"
    );
    if let Some(rest) = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
    {
        // authority[/database][?params]; userinfo may contain an
        // encoded password but never a literal '@'.
        let (authority, path) = match rest.split_once('/') {
            Some((a, p)) => (a, p),
            None => (rest, ""),
        };
        let database = percent_decode(path.split('?').next().unwrap_or(""));
        let (userinfo, hostport) = match authority.rsplit_once('@') {
            Some((u, h)) => (u, h),
            None => ("", authority),
        };
        let username = percent_decode(userinfo.split(':').next().unwrap_or(""));
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
                (h.trim_matches(['[', ']']).to_string(), p.parse().unwrap_or(5432))
            }
            _ => (hostport.trim_matches(['[', ']']).to_string(), 5432),
        };
        let display = if schema.is_empty() {
            format!("postgres {username}@{hostport}/{database}")
        } else {
            format!("postgres {username}@{hostport}/{database} (schema {schema})")
        };
        // Masked env line: rebuild without the password.
        let mut masked = format!(
            "DATABASE_URL=postgres://{}:••••@{}/{}",
            percent_encode(&username),
            hostport,
            percent_encode(&database),
        );
        if !schema.is_empty() {
            masked.push_str(&format!("\nBANDSCOPE_DB_SCHEMA={schema}"));
        }
        Ok(Target {
            backend: Backend::Postgres,
            url: url.to_string(),
            display,
            env_assignment_masked: masked,
            host,
            port,
            database,
            username,
            schema: schema.to_string(),
        })
    } else if url.starts_with("sqlite:") {
        let path = url
            .strip_prefix("sqlite://")
            .or_else(|| url.strip_prefix("sqlite:"))
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        Ok(Target {
            backend: Backend::Sqlite,
            url: url.to_string(),
            display: format!("sqlite {path}"),
            env_assignment_masked: format!("DATABASE_URL={url}"),
            host: String::new(),
            port: 0,
            database: path.to_string(),
            username: String::new(),
            schema: String::new(),
        })
    } else {
        bail!("unsupported database URL (expected postgres://… or sqlite:…)")
    }
}

/// A target failure in two layers:
///   * `message` — the actionable category shown to the admin
///     (wizard UI, CLI). Built only from values the operator
///     typed (host/port/user/database) plus the error class;
///     never a raw driver string.
///   * `detail` — the sanitized underlying error, for the server
///     log and `bandscope test-db --verbose`. Scrubbed of the
///     target password (raw and percent-encoded) and the full
///     URL before it exists, so logging it is always safe.
#[derive(Debug, Clone)]
pub struct TargetError {
    pub message: String,
    pub detail: String,
}

impl TargetError {
    fn msg(message: impl Into<String>) -> Self {
        let message = message.into();
        TargetError { detail: message.clone(), message }
    }
}

impl std::fmt::Display for TargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<String> for TargetError {
    fn from(message: String) -> Self {
        TargetError::msg(message)
    }
}

impl From<&str> for TargetError {
    fn from(message: &str) -> Self {
        TargetError::msg(message)
    }
}

/// The password embedded in a target URL, if any. Exists only so
/// it can be scrubbed out of error text; never logged/returned.
fn url_password(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let authority = rest.split('/').next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    let encoded = userinfo.split_once(':')?.1;
    if encoded.is_empty() {
        None
    } else {
        Some(percent_decode(encoded))
    }
}

/// Remove anything credential-shaped from error text: the full
/// URL, the password, and its percent-encoded form.
fn scrub(text: &str, target: &Target) -> String {
    let mut out = text.replace(&target.url, &target.display);
    if let Some(password) = url_password(&target.url) {
        out = out.replace(&password, "••••");
        out = out.replace(&percent_encode(&password), "••••");
    }
    out
}

fn log_target_failure(context: &str, target: &Target, err: &TargetError) {
    // Host/port/db/user are in `display`; the password is not,
    // and `detail` was scrubbed when the error was categorized.
    eprintln!(
        "bandscope backend: {context} failed for {}: {} [detail: {}]",
        target.display, err.message, err.detail
    );
}

/// Map a driver error to an operator-actionable category. The
/// categories are deliberately coarse (unreachable / auth /
/// missing database / pg_hba / ...) — enough to fix the usual
/// Docker-host Postgres traps without echoing raw server text
/// to the browser. (Janus's table, renamed.)
fn categorize(err: &sqlx::Error, target: &Target) -> TargetError {
    let detail = scrub(&err.to_string(), target);
    let hostport = format!("{}:{}", target.host, target.port);
    let message = match err {
        sqlx::Error::Io(io) => {
            let text = io.to_string().to_lowercase();
            if text.contains("lookup")
                || text.contains("name or service not known")
                || text.contains("temporary failure in name resolution")
                || text.contains("nodename nor servname")
                || text.contains("no such host")
            {
                format!(
                    "could not resolve host {} (DNS) — check the hostname; from inside the container, `getent hosts {}` should answer",
                    target.host, target.host
                )
            } else {
                match io.kind() {
                    std::io::ErrorKind::ConnectionRefused => format!(
                        "could not reach {hostport} (connection refused) — nothing is listening there, or Postgres listen_addresses does not include the interface the container arrives on"
                    ),
                    std::io::ErrorKind::TimedOut => format!(
                        "could not reach {hostport} (timed out) — a firewall is likely dropping the connection"
                    ),
                    std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable => format!(
                        "no route to host {hostport} — from inside Docker this usually means \
                         host.docker.internal points at the wrong bridge gateway; it should be \
                         the compose network gateway (see README troubleshooting)"
                    ),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => {
                        format!("connection to {hostport} was reset by the server")
                    }
                    _ => format!("could not reach {hostport} ({})", io.kind()),
                }
            }
        }
        // Pool acquire timeout is how a silently-dropped
        // connection (firewall, wrong bridge) usually presents.
        sqlx::Error::PoolTimedOut => format!(
            "could not reach {hostport} (timed out) — a firewall is likely dropping the connection, or the host is not answering"
        ),
        sqlx::Error::Database(db) => {
            let code = db.code().map(|c| c.into_owned()).unwrap_or_default();
            let server = db.message();
            let lower = server.to_lowercase();
            if lower.contains("no pg_hba.conf entry") {
                // PG's message names the source host as *it* sees
                // it (the container's bridge IP) — that is the
                // address the operator needs for pg_hba.conf, and
                // it is not a secret. Extract only that token.
                let seen = server
                    .split("for host \"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .filter(|h| {
                        !h.is_empty()
                            && h.chars().all(|c| c.is_ascii_alphanumeric() || ".:-".contains(c))
                    });
                match seen {
                    Some(h) => format!(
                        "no pg_hba.conf entry for host {h}, user {}, database {} — add a host line covering that address and reload Postgres",
                        target.username, target.database
                    ),
                    None => format!(
                        "no pg_hba.conf entry for user {}, database {} — check pg_hba.conf and reload Postgres",
                        target.username, target.database
                    ),
                }
            } else if code == "28P01" || lower.contains("password authentication failed") {
                format!("authentication failed for user {}", target.username)
            } else if code == "3D000" || lower.contains("does not exist") && lower.contains("database") {
                format!(
                    "database {} does not exist — create it first (CREATE DATABASE {} OWNER {};)",
                    target.database, target.database, target.username
                )
            } else if lower.contains("does not exist") && lower.contains("role") {
                format!(
                    "role {} does not exist — create it first (CREATE USER {} WITH PASSWORD '…'; )",
                    target.username, target.username
                )
            } else if code == "28000" {
                format!(
                    "Postgres rejected the login for user {} (check pg_hba.conf and that the role exists)",
                    target.username
                )
            } else if code == "42501" {
                format!(
                    "permission denied for user {} on database {}",
                    target.username, target.database
                )
            } else if code == "57P03" {
                "Postgres is starting up or in recovery; try again shortly".to_string()
            } else if code == "53300" {
                "Postgres has too many connections already".to_string()
            } else if lower.contains("unable to open database file") {
                format!(
                    "could not open SQLite file {} (directory missing or not writable by the api user)",
                    target.database
                )
            } else if lower.contains("readonly") {
                format!("SQLite file {} is read-only for the api user", target.database)
            } else if lower.contains("database is locked") {
                format!("SQLite file {} is locked by another process", target.database)
            } else if code.is_empty() {
                "the target database rejected the connection".to_string()
            } else {
                format!("the target database rejected the connection (SQLSTATE {code})")
            }
        }
        sqlx::Error::Protocol(_) => format!(
            "the server at {hostport} did not answer like PostgreSQL — wrong host/port, or something else is listening there"
        ),
        sqlx::Error::Tls(_) => format!(
            "TLS handshake with {hostport} failed — check whether the server requires/forbids SSL"
        ),
        sqlx::Error::Configuration(_) | sqlx::Error::InvalidArgument(_) => {
            "invalid target database configuration".to_string()
        }
        // Decoding/mapping failures mean we *reached* the
        // database and it answered — the bug is in Bandscope's
        // driver layer (e.g. an Any-driver-unsupported column
        // type), not in connectivity. Saying "could not connect"
        // here sent Travis debugging his firewall for a
        // type-cast bug (Janus, 2026-12-18).
        sqlx::Error::Decode(_)
        | sqlx::Error::ColumnDecode { .. }
        | sqlx::Error::AnyDriverError(_)
        | sqlx::Error::TypeNotFound { .. }
        | sqlx::Error::ColumnNotFound(_)
        | sqlx::Error::ColumnIndexOutOfBounds { .. } => {
            "internal driver error talking to the target database \
             (the database answered, but Bandscope could not decode its reply — \
             this is a Bandscope bug; the server log has the detail)"
                .to_string()
        }
        sqlx::Error::Encode(_) => {
            "internal driver error encoding a value for the target database \
             (this is a Bandscope bug; the server log has the detail)"
                .to_string()
        }
        _ => "could not connect to the target database".to_string(),
    };
    TargetError { message, detail }
}

/// Categorize an anyhow chain from `connect_url`: find the sqlx
/// error inside it if there is one, else fall back to generic
/// with the scrubbed chain as detail.
fn categorize_anyhow(err: &anyhow::Error, target: &Target) -> TargetError {
    for cause in err.chain() {
        if let Some(sqlx_err) = cause.downcast_ref::<sqlx::Error>() {
            let mut categorized = categorize(sqlx_err, target);
            categorized.detail = scrub(&format!("{err:#}"), target);
            return categorized;
        }
    }
    TargetError {
        message: "could not connect to the target database".to_string(),
        detail: scrub(&format!("{err:#}"), target),
    }
}

/// Connect to a target with a short timeout.
///
/// A single-connection probe goes first, on purpose: a pool
/// swallows the underlying refusal/DNS/auth error behind its own
/// acquire timeout ("pool timed out"), which would miscategorize
/// a refused connection as a firewall drop. One bare connection
/// surfaces the real driver error; only then do we build the
/// pool the migration actually uses.
async fn connect_target(target: &Target, create_schema: bool) -> Result<Pool, TargetError> {
    use sqlx::Connection as _;
    sqlx::any::install_default_drivers();
    let probe = tokio::time::timeout(
        Duration::from_secs(5),
        sqlx::AnyConnection::connect(&target.url),
    )
    .await;
    match probe {
        Ok(Ok(mut conn)) => {
            // Migrating (not probing) ensures the schema if
            // needed: test-connect must not write anything into
            // someone's shared database. Existence is checked
            // FIRST, on purpose: CREATE SCHEMA IF NOT EXISTS
            // makes Postgres check CREATE privilege on the
            // database before the existence check, so the
            // least-privilege shape — admin pre-creates the
            // schema owned by the app user, who has CONNECT only
            // (Travis's app_dev: one schema per app, each owned
            // by its app user) — would still fail with
            // "permission denied for database". Only a genuinely
            // missing schema is created. The name passed
            // valid_schema_name, so quoting it is safe.
            if create_schema && target.backend == Backend::Postgres && !target.schema.is_empty() {
                use crate::db::{PgSchemaAction, pg_schema_action, pg_schema_state};
                let state = match pg_schema_state(&mut conn, &target.schema).await {
                    Ok(state) => state,
                    Err(e) => {
                        let _ = conn.close().await;
                        let err = categorize(&e, target);
                        log_target_failure("inspect schema", target, &err);
                        return Err(err);
                    }
                };
                match pg_schema_action(state.as_ref()) {
                    PgSchemaAction::UseExisting => {}
                    PgSchemaAction::Denied => {
                        let state = state.expect("denied implies schema exists");
                        let _ = conn.close().await;
                        let err = TargetError::msg(crate::db::pg_schema_denied_message(
                            &target.schema,
                            &target.database,
                            &state,
                        ));
                        log_target_failure("inspect schema", target, &err);
                        return Err(err);
                    }
                    PgSchemaAction::Create => {
                        let created = sqlx::query(&format!(
                            "CREATE SCHEMA \"{}\"",
                            target.schema
                        ))
                        .execute(&mut conn)
                        .await;
                        if let Err(e) = created {
                            let code = match &e {
                                sqlx::Error::Database(db) => {
                                    db.code().map(|c| c.into_owned()).unwrap_or_default()
                                }
                                _ => String::new(),
                            };
                            // 42P06 duplicate_schema: created
                            // concurrently between probe and
                            // create. Re-check usability instead
                            // of failing.
                            if code == "42P06" {
                                match pg_schema_state(&mut conn, &target.schema).await {
                                    Ok(state)
                                        if pg_schema_action(state.as_ref())
                                            == PgSchemaAction::UseExisting => {}
                                    Ok(Some(state)) => {
                                        let _ = conn.close().await;
                                        let err = TargetError::msg(
                                            crate::db::pg_schema_denied_message(
                                                &target.schema,
                                                &target.database,
                                                &state,
                                            ),
                                        );
                                        log_target_failure("inspect schema", target, &err);
                                        return Err(err);
                                    }
                                    _ => {
                                        let _ = conn.close().await;
                                        let err = categorize(&e, target);
                                        log_target_failure("create schema", target, &err);
                                        return Err(err);
                                    }
                                }
                            } else if code == "42501" {
                                let _ = conn.close().await;
                                let mut err = TargetError::msg(
                                    crate::db::pg_schema_create_denied_message(
                                        &target.schema,
                                        &target.database,
                                        &target.username,
                                    ),
                                );
                                err.detail = scrub(&e.to_string(), target);
                                log_target_failure("create schema", target, &err);
                                return Err(err);
                            } else {
                                let _ = conn.close().await;
                                let err = categorize(&e, target);
                                log_target_failure("create schema", target, &err);
                                return Err(err);
                            }
                        }
                    }
                }
            }
            let _ = conn.close().await;
        }
        Ok(Err(e)) => {
            let err = categorize(&e, target);
            log_target_failure("target connect", target, &err);
            return Err(err);
        }
        Err(_) => {
            let err = TargetError::msg(format!(
                "could not reach {}:{} (timed out) — a firewall is likely dropping the connection, or the host is not answering",
                target.host, target.port
            ));
            log_target_failure("target connect", target, &err);
            return Err(err);
        }
    }
    crate::db::connect_url(&target.url, target.backend, false, Duration::from_secs(5), &target.schema)
        .await
        .map_err(|e| {
            let err = categorize_anyhow(&e, target);
            log_target_failure("target connect", target, &err);
            err
        })
}

/// Test-connect: connect + `SELECT 1`, nothing created or
/// written (a SQLite target file may be created empty by opening
/// it — that is the file the operator just named, and it is
/// documented in the wizard).
pub async fn test_connect(target: &Target) -> Result<(), TargetError> {
    let pool = connect_target(target, false).await?;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        sqlx::query_scalar::<_, i64>("SELECT 1").fetch_one(&pool),
    )
    .await;
    pool.close().await;
    match result {
        Ok(Ok(1)) => Ok(()),
        Ok(Ok(_)) => Err(TargetError::msg("target database answered unexpectedly")),
        Ok(Err(e)) => {
            let err = categorize(&e, target);
            log_target_failure("test-connect query", target, &err);
            Err(err)
        }
        Err(_) => {
            let err = TargetError::msg(format!(
                "could not reach {}:{} (timed out)",
                target.host, target.port
            ));
            log_target_failure("test-connect query", target, &err);
            Err(err)
        }
    }
}

/// Tables in the target's Bandscope schema ONLY. In a shared
/// database (app_dev with a bandscope schema), other schemas are
/// somebody else's data: the non-empty check must not refuse
/// because of them, and wipe must never reach them.
async fn target_user_tables(pool: &Pool, target: &Target) -> Result<Vec<String>> {
    let rows: Vec<(String,)> = match target.backend {
        Backend::Sqlite => {
            sqlx::query_as(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )
            .fetch_all(pool)
            .await?
        }
        Backend::Postgres => {
            // ::text casts: pg_tables name columns are catalog
            // `name` type, which the Any driver cannot decode
            // into String (see db::pg_schema_state).
            sqlx::query_as(
                "SELECT tablename::text FROM pg_tables WHERE schemaname::text = $1",
            )
                .bind(target.effective_schema())
                .fetch_all(pool)
                .await?
        }
    };
    Ok(rows.into_iter().map(|(n,)| n).collect())
}

/// Why a target counts as non-empty, or None if it is safe to use.
async fn non_empty_reason(pool: &Pool, target: &Target) -> Result<Option<String>> {
    let tables = target_user_tables(pool, target).await?;
    for table in &tables {
        if !BANDSCOPE_TABLES.contains(&table.as_str()) {
            return Ok(Some(format!(
                "target schema {} already contains a table Bandscope does not own: {table}",
                target.effective_schema()
            )));
        }
    }
    for table in BANDSCOPE_TABLES.iter().filter(|t| **t != "_sqlx_migrations") {
        if tables.iter().any(|t| t == table) {
            // Schema-qualified on Postgres (never resolved via
            // search_path), and a count failure propagates: an
            // error swallowed as 0 would wave a non-empty — or
            // unreadable — target through as empty.
            let sql = match target.backend {
                Backend::Postgres => format!(
                    "SELECT COUNT(*) FROM \"{}\".\"{table}\"",
                    target.effective_schema()
                ),
                Backend::Sqlite => format!("SELECT COUNT(*) FROM \"{table}\""),
            };
            let count: i64 = sqlx::query_scalar(&sql)
                .fetch_one(pool)
                .await
                .with_context(|| format!("counting rows in target table {table}"))?;
            if count > 0 {
                return Ok(Some(format!("target table {table} already has {count} row(s)")));
            }
        }
    }
    Ok(None)
}

/// Drop every user table in the target. Only reached after
/// explicit wipe confirmation (typed WIPE in the wizard, `--wipe`
/// in the CLI, where shell access is already the authority).
/// Table names come from the target's own catalog, quoted
/// defensively.
async fn wipe_target(pool: &Pool, target: &Target) -> Result<()> {
    let backend = target.backend;
    let tables = target_user_tables(pool, target).await?;
    // One connection for the whole wipe: SQLite's foreign_keys
    // pragma is per-connection, and dropping a parent table
    // while children reference it needs FK checks off (Postgres
    // CASCADE handles its side). We are destroying the target on
    // purpose, after explicit confirmation — referential
    // integrity of the doomed schema is not a concern.
    let mut conn = pool.acquire().await?;
    if backend == Backend::Sqlite {
        sqlx::query("PRAGMA foreign_keys=OFF").execute(&mut *conn).await?;
    }
    for table in tables {
        let quoted = format!("\"{}\"", table.replace('"', "\"\""));
        let sql = match backend {
            // Schema-qualified: wipe can only ever drop inside
            // the Bandscope schema, even if search_path were
            // wrong.
            Backend::Postgres => format!(
                "DROP TABLE IF EXISTS \"{}\".{quoted} CASCADE",
                target.effective_schema()
            ),
            Backend::Sqlite => format!("DROP TABLE IF EXISTS {quoted}"),
        };
        sqlx::query(&sql).execute(&mut *conn).await?;
    }
    if backend == Backend::Sqlite {
        sqlx::query("PRAGMA foreign_keys=ON").execute(&mut *conn).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct TableCount {
    pub table: String,
    pub rows: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MigrationReport {
    pub counts: Vec<TableCount>,
    pub target_display: String,
}

enum Value {
    Int(Option<i64>),
    Text(Option<String>),
    Real(Option<f64>),
}

/// Read the whole source into memory (household scale).
///
/// This MUST run before the target is connected to, inspected,
/// wiped or schema-migrated: if the source read fails — or the
/// target turns out to alias the source despite the guard — the
/// only copy of the data is still intact on disk and in memory,
/// never destroyed by a wipe that preceded the read.
async fn read_source(source: &Pool) -> Result<Vec<(&'static TableSpec, Vec<Vec<Value>>)>, TargetError> {
    let mut copied: Vec<(&TableSpec, Vec<Vec<Value>>)> = Vec::new();
    for spec in TABLES {
        let cols: Vec<&str> = spec.columns.iter().map(|(c, _)| *c).collect();
        let sql = format!(
            "SELECT {} FROM {} ORDER BY {}",
            cols.join(", "),
            spec.name,
            spec.order_by
        );
        let rows = sqlx::query(&sql)
            .fetch_all(source)
            .await
            .map_err(|e| {
                TargetError::msg(format!("reading source table {} failed: {e}", spec.name))
            })?;
        let mut values = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut vals = Vec::with_capacity(spec.columns.len());
            for (i, (_, kind)) in spec.columns.iter().enumerate() {
                // `try_get` by index: the Any driver returns each
                // column in its native type; our portable schema
                // guarantees INTEGER/BIGINT, REAL/DOUBLE
                // PRECISION or TEXT.
                let value = match kind {
                    Int => Value::Int(
                        row.try_get::<Option<i64>, _>(i)
                            .map_err(|e| TargetError::msg(e.to_string()))?,
                    ),
                    Text => Value::Text(
                        row.try_get::<Option<String>, _>(i)
                            .map_err(|e| TargetError::msg(e.to_string()))?,
                    ),
                    Real => Value::Real(
                        row.try_get::<Option<f64>, _>(i)
                            .map_err(|e| TargetError::msg(e.to_string()))?,
                    ),
                };
                vals.push(value);
            }
            values.push(vals);
        }
        copied.push((spec, values));
    }
    Ok(copied)
}

/// Run the migration: schema on target, copy, verify counts.
/// The caller owns maintenance mode (HTTP). Source is only read.
pub async fn migrate(
    source: &Pool,
    current: &Target,
    target: &Target,
    wipe: bool,
) -> Result<MigrationReport, TargetError> {
    if same_database(current, target) {
        return Err(TargetError::msg("target is the current database"));
    }
    // Read the ENTIRE source into memory before connecting to,
    // inspecting, wiping or schema-migrating the target. A
    // source-read failure (or a same-database alias the guard
    // could not see) must never find the target already wiped:
    // until this returns, nothing destructive has happened.
    let copied = read_source(source).await?;
    let pool = connect_target(target, true).await?;

    // Refuse / wipe before touching schema.
    match non_empty_reason(&pool, target).await {
        Ok(Some(reason)) if !wipe => {
            pool.close().await;
            return Err(TargetError::msg(format!(
                "{reason}. Refusing to migrate into a non-empty target; \
                 confirm the wipe option if that data should be destroyed."
            )));
        }
        Ok(Some(_)) => {
            if let Err(e) = wipe_target(&pool, target).await {
                pool.close().await;
                let err = TargetError {
                    message: "could not wipe the target database".to_string(),
                    detail: scrub(&format!("{e:#}"), target),
                };
                log_target_failure("target wipe", target, &err);
                return Err(err);
            }
        }
        Ok(None) => {}
        Err(e) => {
            pool.close().await;
            let err = TargetError {
                message: "could not inspect the target database".to_string(),
                detail: scrub(&format!("{e:#}"), target),
            };
            log_target_failure("target inspect", target, &err);
            return Err(err);
        }
    }

    // Schema: same embedded migrations as normal startup, via a
    // fresh connect with migrations enabled.
    pool.close().await;
    let pool = match crate::db::connect_url(
        &target.url,
        target.backend,
        true,
        Duration::from_secs(5),
        &target.schema,
    )
    .await
    {
        Ok(pool) => pool,
        Err(e) => {
            let err = TargetError {
                message: "schema migration on the target failed".to_string(),
                detail: scrub(&format!("{e:#}"), target),
            };
            log_target_failure("target schema migration", target, &err);
            return Err(err);
        }
    };

    // Insert + verify inside one transaction on the target:
    // either the whole copy lands or none of it does.
    let outcome = async {
        let mut tx = pool.begin().await.context("begin target transaction")?;
        let mut counts = Vec::new();
        for (spec, rows) in &copied {
            let cols: Vec<&str> = spec.columns.iter().map(|(c, _)| *c).collect();
            let placeholders: Vec<String> =
                (1..=spec.columns.len()).map(|i| format!("${i}")).collect();
            let sql = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                spec.name,
                cols.join(", "),
                placeholders.join(", ")
            );
            for vals in rows {
                let mut q = sqlx::query(&sql);
                for v in vals {
                    q = match v {
                        Value::Int(n) => q.bind(*n),
                        Value::Text(s) => q.bind(s.clone()),
                        Value::Real(f) => q.bind(*f),
                    };
                }
                q.execute(&mut *tx)
                    .await
                    .with_context(|| format!("inserting into target table {}", spec.name))?;
            }
            counts.push(TableCount { table: spec.name.to_string(), rows: rows.len() as i64 });
        }
        // Explicit ids were inserted; Postgres identity sequences
        // must be advanced past them or the next INSERT collides.
        // (SQLite INTEGER PRIMARY KEY derives from MAX(rowid), so
        // there is nothing to reset.)
        if target.backend == Backend::Postgres {
            for spec in TABLES.iter().filter(|s| s.has_identity) {
                let qualified = format!("\"{}\".\"{}\"", target.effective_schema(), spec.name);
                // setval returns bigint — decode it explicitly
                // rather than execute()-discarding the row, so
                // the value passes through the Any driver's
                // supported-type mapping like everything else.
                let sql = format!(
                    "SELECT setval(pg_get_serial_sequence('{0}', 'id'), \
                     COALESCE((SELECT MAX(id) FROM {0}), 1), \
                     EXISTS (SELECT 1 FROM {0}))::bigint",
                    qualified
                );
                let _: i64 = sqlx::query_scalar(&sql).fetch_one(&mut *tx).await?;
            }
        }
        // Verify: target counts must equal source counts, per
        // table, before we call this a success.
        for count in &counts {
            let actual: i64 =
                sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {}", count.table))
                    .fetch_one(&mut *tx)
                    .await?;
            anyhow::ensure!(
                actual == count.rows,
                "row count mismatch on {}: source {} target {}",
                count.table,
                count.rows,
                actual
            );
        }
        tx.commit().await.context("commit target transaction")?;
        Ok::<Vec<TableCount>, anyhow::Error>(counts)
    }
    .await;

    pool.close().await;
    match outcome {
        Ok(counts) => Ok(MigrationReport { counts, target_display: target.display.clone() }),
        Err(e) => {
            let err = TargetError {
                message: "migration failed (target left uncommitted)".to_string(),
                detail: scrub(&format!("{e:#}"), target),
            };
            log_target_failure("migration copy", target, &err);
            Err(err)
        }
    }
}

// ---------- HTTP: Settings wizard + maintenance mode ----------

/// Wizard state: the live pool + configured backend (for the
/// "current" display and target-is-current check), the
/// maintenance flag, and recent attempt timestamps for rate
/// limiting the test-connect network probe.
#[derive(Clone)]
pub struct BackendState {
    pub pool: Pool,
    pub config: Arc<DbConfig>,
    /// Maintenance mode during a backend migration: writes pause
    /// (503) so nothing writes to the source database mid-copy.
    /// In-process only — the CLI twin warns the operator to stop
    /// the server first instead.
    pub maintenance: Arc<std::sync::atomic::AtomicBool>,
    /// Recent wizard attempts (sub, ip, unix time). In memory:
    /// restarting Bandscope resets it, acceptable for an
    /// admin-only endpoint.
    attempts: Arc<std::sync::Mutex<Vec<(String, String, i64)>>>,
}

impl BackendState {
    pub fn new(pool: Pool, config: DbConfig) -> Self {
        Self {
            pool,
            config: Arc::new(config),
            maintenance: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            attempts: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }
}

pub fn backend_routes() -> Router<BackendState> {
    Router::new()
        .route("/api/settings/backend", get(backend_status))
        .route("/api/settings/backend/test", post(backend_test))
        .route("/api/settings/backend/migrate", post(backend_migrate))
}

/// During a backend migration, writes pause (503) so nothing
/// writes to the source database mid-copy; login flows pause too
/// (the callback writes a session). Reads continue — the source
/// is unchanged until the operator restarts on the new backend —
/// and the status poll stays open so the wizard can show the
/// maintenance state. (Static frontend files come from nginx, so
/// the Settings page itself still loads.)
pub fn maintenance_blocks(method: &Method, path: &str) -> bool {
    if method == Method::GET && path == "/api/settings/backend" {
        return false;
    }
    let write = !matches!(*method, Method::GET | Method::HEAD);
    write || path.starts_with("/auth/")
}

pub async fn maintenance_guard(
    State(flag): State<Arc<std::sync::atomic::AtomicBool>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if flag.load(std::sync::atomic::Ordering::SeqCst)
        && maintenance_blocks(req.method(), req.uri().path())
    {
        return err(
            StatusCode::SERVICE_UNAVAILABLE,
            "Bandscope is in maintenance mode (backend migration in progress); try again shortly",
        );
    }
    next.run(req).await
}

/// RAII: maintenance lifts on drop, including early returns and
/// panics. (Rust lesson: destructors are how you make cleanup
/// un-forgettable — same idea as a file handle closing itself.)
struct MaintenanceGuard(Arc<std::sync::atomic::AtomicBool>);
impl Drop for MaintenanceGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

fn err(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

#[derive(Deserialize)]
struct TargetForm {
    kind: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    database: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    sqlite_path: String,
    /// Postgres schema inside the database (shared-database
    /// deployments). Empty = public.
    #[serde(default)]
    schema: String,
}

impl TargetForm {
    fn target(&self) -> Result<Target, String> {
        target_from_form(
            &self.kind,
            &self.host,
            self.port,
            &self.database,
            &self.username,
            &self.password,
            &self.sqlite_path,
            &self.schema,
        )
        .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
struct BackendTestBody {
    target: TargetForm,
}

#[derive(Deserialize)]
struct BackendMigrateBody {
    target: TargetForm,
    #[serde(default)]
    wipe: bool,
    #[serde(default)]
    confirm: String,
}

/// Rate-limit wizard attempts per admin+IP (10 / 15 min). The
/// test-connect button is a network probe; even behind the admin
/// role it should not be a free port scanner for a hijacked
/// session.
fn attempt_allowed(state: &BackendState, sub: &str, ip: &str) -> bool {
    let mut attempts = state.attempts.lock().unwrap();
    let cutoff = crate::auth::now() - 900;
    attempts.retain(|(_, _, at)| *at > cutoff);
    let count = attempts
        .iter()
        .filter(|(u, i, _)| u == sub && i == ip)
        .count();
    if count >= 10 {
        return false;
    }
    attempts.push((sub.to_string(), ip.to_string(), crate::auth::now()));
    true
}

/// Peer IP for rate limiting; headers are not trusted here (the
/// wizard is admin-only and same-origin behind nginx, whose
/// X-Forwarded-For would make every admin one bucket — the peer
/// is the conservative choice). Tests (oneshot) have no peer.
fn peer_ip(peer: &Option<axum::Extension<ConnectInfo<SocketAddr>>>) -> String {
    peer.as_ref()
        .map(|axum::Extension(ConnectInfo(addr))| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

async fn backend_status(State(state): State<BackendState>) -> Response {
    let current =
        target_from_url_schema(&state.config.database_url, &state.config.db_schema);
    Json(serde_json::json!({
        "current": {
            "backend": state.config.backend().as_str(),
            "display": current.map(|t| t.display).unwrap_or_else(|_| "unknown".into()),
        },
        "maintenance": state.maintenance.load(std::sync::atomic::Ordering::SeqCst),
    }))
    .into_response()
}

async fn backend_test(
    State(state): State<BackendState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    Json(body): Json<BackendTestBody>,
) -> Response {
    let target = match body.target.target() {
        Ok(t) => t,
        Err(msg) => return err(StatusCode::BAD_REQUEST, &msg),
    };
    if !attempt_allowed(&state, &user.sub, &peer_ip(&peer)) {
        return err(
            StatusCode::TOO_MANY_REQUESTS,
            "too many backend attempts; wait a few minutes and try again",
        );
    }
    match test_connect(&target).await {
        Ok(()) => Json(serde_json::json!({ "ok": true, "target": target.display })).into_response(),
        // The categorized message goes to the admin; the
        // sanitized detail went to the server log (above).
        Err(e) => err(StatusCode::BAD_REQUEST, &e.message),
    }
}

async fn backend_migrate(
    State(state): State<BackendState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    Json(body): Json<BackendMigrateBody>,
) -> Response {
    let target = match body.target.target() {
        Ok(t) => t,
        Err(msg) => return err(StatusCode::BAD_REQUEST, &msg),
    };
    if !attempt_allowed(&state, &user.sub, &peer_ip(&peer)) {
        return err(
            StatusCode::TOO_MANY_REQUESTS,
            "too many backend attempts; wait a few minutes and try again",
        );
    }
    // Wipe needs a typed confirmation: destroying a database
    // should require spelling it.
    if body.wipe && body.confirm.trim() != "WIPE" {
        return err(
            StatusCode::BAD_REQUEST,
            "wipe confirmation required: type WIPE to confirm destroying the target's data",
        );
    }
    if state.maintenance.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return err(StatusCode::CONFLICT, "a backend migration is already in progress");
    }
    let _guard = MaintenanceGuard(state.maintenance.clone());
    let current = match target_from_url_schema(&state.config.database_url, &state.config.db_schema)
    {
        Ok(t) => t,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    eprintln!(
        "bandscope backend: migration {} -> {} started by {} (wipe={})",
        current.display, target.display, user.sub, body.wipe
    );
    let result = migrate(&state.pool, &current, &target, body.wipe).await;
    drop(_guard);
    match result {
        Ok(report) => Json(serde_json::json!({
            "ok": true,
            "counts": report.counts,
            "target": report.target_display,
            "env_assignment": target.env_assignment(),
            "env_assignment_masked": target.env_assignment_masked,
            "warnings": [
                "Bandscope does not write .env: update your environment (or Helm secret) yourself — DATABASE_URL, plus BANDSCOPE_DB_SCHEMA if shown — then restart Bandscope.",
                "Keep the data volume: seed CSVs and *-user.csv overlays live there, not in the database. Reload seed data keeps working after the switch.",
                "Sessions were not migrated: everyone logs in again (Janus mode).",
                "The old database was not modified and remains your fallback until you delete it.",
            ],
        }))
        .into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, &e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_covers_durable_tables_and_excludes_ephemeral() {
        let names: Vec<&str> = TABLES.iter().map(|t| t.name).collect();
        // Ephemeral auth state never migrates.
        assert!(!names.contains(&"sessions"));
        assert!(!names.contains(&"auth_flows"));
        // Everything durable does.
        for expected in [
            "allocations", "receivers", "shortwave_bands", "notable_frequencies",
            "modes", "external_references", "countries", "repeaters",
            "home_location", "glossary", "codes", "collection_state",
            "app_users", "clubs", "club_members", "club_join_requests",
            "log_entries", "notifications", "user_home_locations", "user_preferences",
        ] {
            assert!(names.contains(&expected), "spec missing {expected}");
        }
        // FK order: clubs before its children.
        let pos = |n: &str| names.iter().position(|t| *t == n).unwrap();
        for child in ["club_members", "club_join_requests", "log_entries", "notifications"] {
            assert!(pos("clubs") < pos(child), "clubs must precede {child}");
        }
        // Every copied table is a known Bandscope table, and the
        // only known-but-uncopied tables are the exclusions.
        for name in &names {
            assert!(BANDSCOPE_TABLES.contains(name), "{name} not in BANDSCOPE_TABLES");
        }
        let uncopied: Vec<&&str> = BANDSCOPE_TABLES
            .iter()
            .filter(|t| !names.contains(t))
            .collect();
        assert_eq!(uncopied, [&"sessions", &"auth_flows", &"_sqlx_migrations"]);
    }

    #[test]
    fn target_forms_mask_password() {
        let t = target_from_form(
            "postgres", "host.docker.internal", 5432, "app_dev",
            "bandscope", "s3cret pass", "", "bandscope",
        )
        .unwrap();
        assert!(!t.display.contains("s3cret"));
        assert!(!t.env_assignment_masked.contains("s3cret"));
        assert!(t.env_assignment_masked.contains("BANDSCOPE_DB_SCHEMA=bandscope"));
        assert!(t.env_assignment().contains("s3cret%20pass"));
        assert_eq!(t.effective_schema(), "bandscope");
        // Scrub removes raw + encoded password and the full URL.
        let scrubbed = scrub(&format!("boom {} s3cret pass", t.url), &t);
        assert!(!scrubbed.contains("s3cret"), "{scrubbed}");
        // Host smuggling is refused.
        assert!(target_from_form("postgres", "evil@host", 5432, "db", "u", "p", "", "").is_err());
        assert!(target_from_form("postgres", "host", 5432, "db", "u", "p", "", "pg_x").is_err());
    }

    #[test]
    fn maintenance_blocks_writes_and_auth_not_reads() {
        assert!(maintenance_blocks(&Method::POST, "/api/log"));
        assert!(maintenance_blocks(&Method::PUT, "/api/settings/home"));
        assert!(maintenance_blocks(&Method::DELETE, "/api/clubs/x"));
        assert!(maintenance_blocks(&Method::POST, "/api/settings/backend/migrate"));
        assert!(maintenance_blocks(&Method::GET, "/auth/login"));
        assert!(maintenance_blocks(&Method::GET, "/auth/callback"));
        assert!(!maintenance_blocks(&Method::GET, "/api/allocations"));
        assert!(!maintenance_blocks(&Method::GET, "/api/settings/backend"));
        assert!(!maintenance_blocks(&Method::HEAD, "/api/health"));
    }

    fn temp_sqlite(name: &str) -> (String, Target) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "bandscope-backend-test-{}-{name}-{n}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let target = target_from_url(&url).unwrap();
        (url, target)
    }

    async fn seeded_source() -> (Pool, Target) {
        let (url, current) = temp_sqlite("source");
        let pool = crate::db::connect_url(
            &url,
            Backend::Sqlite,
            true,
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        // One row (or a few) in every durable table + ephemeral
        // rows that must NOT travel.
        for sql in [
            "INSERT INTO allocations (name, lane, freq_low_hz, freq_high_hz) VALUES ('2m', 'amateur', 144000000, 148000000)",
            "INSERT INTO receivers (name) VALUES ('RTL-SDR')",
            "INSERT INTO shortwave_bands (name, freq_low_hz, freq_high_hz) VALUES ('49m', 5900000, 6200000)",
            "INSERT INTO notable_frequencies (slug, name, freq_hz, category, latitude, retired_as_of) VALUES ('chu', 'CHU', 3330000, 'time_space', 45.295, '2026-06-22')",
            "INSERT INTO modes (slug, name, category) VALUES ('ft8', 'FT8', 'digital')",
            "INSERT INTO external_references (slug, title, url) VALUES ('ised', 'ISED', 'https://example.ca')",
            "INSERT INTO countries (code, name) VALUES ('CA', 'Canada')",
            "INSERT INTO repeaters (slug, callsign, output_freq_hz, tone_hz) VALUES ('ve3ttt', 'VE3TTT', 146940000, 114.8)",
            "INSERT INTO home_location (id, label, latitude, longitude) VALUES (1, 'Home', 45.4215, -75.6972)",
            "INSERT INTO glossary (slug, term) VALUES ('chirp', 'CHIRP')",
            "INSERT INTO codes (slug, kind, code, sort_order) VALUES ('qth', 'qcode', 'QTH', 10)",
            "INSERT INTO collection_state (collection, last_reload_unix, exported_hash) VALUES ('notable', 1700000000, 'abc')",
            "INSERT INTO app_users (sub, username, first_seen_at, last_login_at) VALUES ('sub-1', 'travis', 1, 2)",
            "INSERT INTO sessions (token_hash, sub, csrf_hash, created_at, expires_at, last_seen_at) VALUES ('h', 'sub-1', 'c', 1, 9999999999, 1)",
            "INSERT INTO auth_flows (state_hash, nonce, code_verifier, created_at, expires_at) VALUES ('s', 'n', 'v', 1, 9999999999)",
            "INSERT INTO clubs (slug, name, created_by_sub, created_at) VALUES ('ottawa', 'Ottawa', 'sub-1', 1)",
            "INSERT INTO club_members (club_id, user_sub, role, member_since, joined_at) VALUES (1, 'sub-1', 'owner', '2026-12-19', 1)",
            "INSERT INTO club_join_requests (club_id, user_sub, created_at) VALUES (1, 'sub-2', 1)",
            "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub, author_sub, club_id) VALUES ('2026-12-19T00:00:00Z', 7074000, 'VE3ABC', 'sub-1', 'sub-1', 1)",
            "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub, author_sub) VALUES ('2026-12-19T01:00:00Z', 14074000.5, 'VE3XYZ', 'local', 'local')",
            "INSERT INTO notifications (user_sub, kind, title, club_id, created_at) VALUES ('sub-1', 'club', 'hi', 1, 1)",
            "INSERT INTO user_home_locations (user_sub, label, latitude, longitude, updated_at) VALUES ('sub-1', 'Mine', 43.6532, -79.3832, 1)",
            "INSERT INTO user_preferences (user_sub, theme, updated_at) VALUES ('sub-1', 'light', 1)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        (pool, current)
    }

    #[tokio::test]
    async fn migrate_sqlite_to_sqlite_copies_durable_excludes_ephemeral() {
        let (source, current) = seeded_source().await;
        let (_url, target) = temp_sqlite("target");
        test_connect(&target).await.unwrap();
        let report = migrate(&source, &current, &target, false).await.unwrap();
        assert_eq!(report.counts.len(), TABLES.len());
        let count = |name: &str| {
            report.counts.iter().find(|c| c.table == name).unwrap().rows
        };
        assert_eq!(count("log_entries"), 2);
        assert_eq!(count("clubs"), 1);
        assert_eq!(count("home_location"), 1);
        assert_eq!(count("user_home_locations"), 1);
        assert_eq!(count("user_preferences"), 1);

        let pool = crate::db::connect_url(
            &target.url,
            Backend::Sqlite,
            false,
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        // Ephemeral state stayed behind.
        for table in ["sessions", "auth_flows"] {
            let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(n, 0, "{table} must not migrate");
        }
        // Values survive exactly, REALs included.
        let (freq, station, club_id): (f64, String, Option<i64>) = sqlx::query_as(
            "SELECT freq_hz, station, club_id FROM log_entries WHERE id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((freq, station.as_str(), club_id), (7074000.0, "VE3ABC", Some(1)));
        let tone: Option<f64> =
            sqlx::query_scalar("SELECT tone_hz FROM repeaters WHERE slug = 've3ttt'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(tone, Some(114.8));
        // Ids preserved: next insert continues past them.
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO clubs (slug, name, created_by_sub, created_at) \
             VALUES ('second', 'Second', 'sub-1', 2) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(id, 2);
        pool.close().await;

        // Migrating into the now-non-empty target is refused
        // without wipe, and allowed (destructively) with it.
        let refused = migrate(&source, &current, &target, false).await;
        assert!(refused.is_err());
        assert!(refused.unwrap_err().message.contains("non-empty"));
        let wiped = migrate(&source, &current, &target, true).await.unwrap();
        assert_eq!(
            wiped.counts.iter().find(|c| c.table == "log_entries").unwrap().rows,
            2
        );
        // Target == current is refused outright.
        assert!(migrate(&source, &current, &current, true).await.is_err());
    }

    #[tokio::test]
    async fn migrate_refuses_unknown_tables_without_wipe() {
        let (source, current) = seeded_source().await;
        let (_url, target) = temp_sqlite("foreign");
        let pool = crate::db::connect_url(
            &target.url,
            Backend::Sqlite,
            false,
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        sqlx::query("CREATE TABLE somebody_elses (id INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        let err = migrate(&source, &current, &target, false).await.unwrap_err();
        assert!(err.message.contains("does not own"), "{}", err.message);
    }
    #[test]
    fn same_database_normalizes_aliases() {
        // Omitted :5432, host case, localhost spelling and blank
        // schema vs explicit public are all the same database.
        let current =
            target_from_url_schema("postgres://bandscope@LOCALHOST/app_dev", "").unwrap();
        let target = target_from_form(
            "postgres", "127.0.0.1", 5432, "app_dev", "someone_else", "p", "", "public",
        )
        .unwrap();
        assert!(same_database(&current, &target));
        // A different schema or database is a different target.
        let other_schema = target_from_form(
            "postgres", "localhost", 5432, "app_dev", "bandscope", "p", "", "bandscope",
        )
        .unwrap();
        assert!(!same_database(&current, &other_schema));
        let other_db = target_from_form(
            "postgres", "localhost", 5432, "other_db", "bandscope", "p", "", "",
        )
        .unwrap();
        assert!(!same_database(&current, &other_db));
        // SQLite: the same file spelled through `./` is the same.
        let (_url, sqlite_current) = temp_sqlite("alias");
        let path = std::path::Path::new(&sqlite_current.database);
        let alias = format!(
            "{}/ ./{}",
            path.parent().unwrap().display(),
            path.file_name().unwrap().to_string_lossy()
        )
        .replace("/ ./", "/./");
        let sqlite_target =
            target_from_form("sqlite", "", 0, "", "", "", &alias, "").unwrap();
        assert!(same_database(&sqlite_current, &sqlite_target));
        let (_url2, sqlite_other) = temp_sqlite("alias-other");
        assert!(!same_database(&sqlite_current, &sqlite_other));
    }

    #[tokio::test]
    async fn source_read_failure_never_wipes_target() {
        // Regression: migrate() used to wipe/refuse the target
        // BEFORE reading the source, so a source-read failure
        // after a confirmed wipe destroyed the target for
        // nothing — and, if the target aliased the source, the
        // only copy. The source is now read fully first.
        let (empty_url, empty_current) = temp_sqlite("broken-source");
        let empty = crate::db::connect_url(
            &empty_url,
            Backend::Sqlite,
            false, // no migrations: every source table is missing
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        let (_turl, target) = temp_sqlite("wipe-victim");
        let pool = crate::db::connect_url(
            &target.url,
            Backend::Sqlite,
            true,
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        sqlx::query("INSERT INTO clubs (slug, name, created_by_sub, created_at) VALUES ('keep', 'Keep me', 'sub-1', 1)").execute(&pool).await.unwrap();
        pool.close().await;

        let err = migrate(&empty, &empty_current, &target, true).await.unwrap_err();
        assert!(err.message.contains("reading source"), "{}", err.message);

        // The wipe never happened: sentinel row still there.
        let pool = crate::db::connect_url(
            &target.url,
            Backend::Sqlite,
            false,
            Duration::from_secs(5),
            "",
        )
        .await
        .unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clubs WHERE slug = 'keep'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(n, 1, "target must survive a source-read failure");
        pool.close().await;
    }

}
