//! Clubs (Phase B): Bandscope-local groups keyed on the Janus `sub`.
//!
//! Model (migration 014): a club has one owner (its creator, who
//! manages membership and cannot leave — delete the club instead),
//! members who are active or inactive, join requests the owner
//! approves/declines, a shared club logbook, and a per-club
//! `share_logbook` opt-in on each membership row (default off):
//! active members may read the personal logbook of any active member
//! who turned sharing on *for this club*.
//!
//! Visibility rules, enforced here (the UI only hides buttons):
//! - Club list/info/members: any logged-in user with a personal-layer
//!   role (discovery — you cannot ask to join a club you cannot see).
//!   The auth middleware already 401s anonymous callers in Janus mode.
//! - Creating a club needs the `edit` (or `admin`) app role.
//! - Join requests: any personal-layer role.
//! - Club logbook + shared personal logs: active members only.
//!   Non-members and inactive members get 404, not 403 — the log's
//!   existence is not theirs to confirm (same no-leak rule as
//!   personal log entries).
//! - Club log entries: active members read + add; you edit/delete
//!   your own; the owner edits/deletes any club entry.
//! - Membership events notify (src/notifications.rs): join requested
//!   -> owner; approved/declined -> requester; direct add, removal,
//!   deactivation, reactivation -> the affected member; a member
//!   leaving -> owner; club deleted -> its members. Share toggles
//!   never notify (a privacy choice is not broadcast). Self-actions
//!   never notify the actor.
//! - Standalone mode: every club endpoint answers 403
//!   "clubs require Janus mode" and the UI hides the nav item. A
//!   single local user has nobody to club with; faking it locally
//!   would be a second, divergent membership model.

use crate::auth::{AuthState, CurrentUser};
use crate::notifications::{actor_name, notify};
use crate::{ApiError, ApiResult, LOG_COLUMNS, LogEntry, LogInput, validate_log_input, valid_iso_date};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::Deserialize;
use crate::db::Pool;
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow)]
struct ClubRow {
    id: i64,
    slug: String,
    name: String,
    about: String,
    website_url: String,
    created_by_sub: String,
    created_at: i64,
}

#[derive(Debug, Clone, FromRow)]
struct MemberRow {
    user_sub: String,
    role: String,
    status: String,
    member_since: String,
    share_logbook: i64,
    joined_at: i64,
    username: Option<String>,
    display_name: Option<String>,
    colour: Option<String>,
}

const MEMBER_COLUMNS: &str = "m.user_sub, m.role, m.status, m.member_since, \
    m.share_logbook, m.joined_at, u.username, u.display_name, u.colour";

fn err(status: StatusCode, msg: &str) -> ApiError {
    ApiError(status, msg.to_string())
}

fn ensure_janus(state: &AuthState) -> ApiResult<()> {
    if state.is_janus() {
        Ok(())
    } else {
        Err(err(
            StatusCode::FORBIDDEN,
            "clubs require Janus mode (AUTH_MODE=janus); standalone is single-user",
        ))
    }
}

/// UTC calendar date (yyyy-mm-dd) for a unix timestamp — member_since
/// is a date a human reads ("member since 2026-12-19"), not an instant.
/// Civil-from-days algorithm (Howard Hinnant), no chrono dependency.
pub(crate) fn date_from_unix(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn today_utc() -> String {
    date_from_unix(crate::auth::now())
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // suppress leading dash
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "club".to_string() } else { out }
}

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
}

fn validate_club_fields(name: &str, website_url: &str) -> ApiResult<()> {
    if name.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "club name is required"));
    }
    let url = website_url.trim();
    if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "website_url must start with http:// or https://",
        ));
    }
    Ok(())
}

async fn club_by_slug(pool: &Pool, slug: &str) -> ApiResult<ClubRow> {
    sqlx::query_as::<_, ClubRow>(
        "SELECT id, slug, name, about, website_url, created_by_sub, created_at \
         FROM clubs WHERE slug = $1",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "club not found"))
}

async fn membership(pool: &Pool, club_id: i64, sub: &str) -> ApiResult<Option<MemberRow>> {
    Ok(sqlx::query_as::<_, MemberRow>(&format!(
        "SELECT {MEMBER_COLUMNS} FROM club_members m \
         LEFT JOIN app_users u ON u.sub = m.user_sub \
         WHERE m.club_id = $1 AND m.user_sub = $2"
    ))
    .bind(club_id)
    .bind(sub)
    .fetch_optional(pool)
    .await?)
}

async fn members_of(pool: &Pool, club_id: i64) -> ApiResult<Vec<MemberRow>> {
    Ok(sqlx::query_as::<_, MemberRow>(&format!(
        "SELECT {MEMBER_COLUMNS} FROM club_members m \
         LEFT JOIN app_users u ON u.sub = m.user_sub \
         WHERE m.club_id = $1 \
         ORDER BY CASE m.role WHEN 'owner' THEN 0 ELSE 1 END, m.member_since, m.user_sub"
    ))
    .bind(club_id)
    .fetch_all(pool)
    .await?)
}

fn require_owner(member: &Option<MemberRow>) -> ApiResult<()> {
    match member {
        Some(m) if m.role == "owner" => Ok(()),
        _ => Err(err(StatusCode::FORBIDDEN, "only the club owner can do that")),
    }
}

/// Active-member gate for club log / shared logs: 404 no-leak.
fn require_active_member(member: &Option<MemberRow>) -> ApiResult<&MemberRow> {
    match member {
        Some(m) if m.status == "active" => Ok(m),
        _ => Err(err(StatusCode::NOT_FOUND, "not found")),
    }
}

/// The club owner's sub (for notifications). Falls back to the
/// creator if the owner row is somehow missing.
async fn owner_sub(pool: &Pool, club: &ClubRow) -> ApiResult<String> {
    let owner: Option<String> = sqlx::query_scalar(
        "SELECT user_sub FROM club_members WHERE club_id = $1 AND role = 'owner'",
    )
    .bind(club.id)
    .fetch_optional(pool)
    .await?;
    Ok(owner.unwrap_or_else(|| club.created_by_sub.clone()))
}

fn club_link(club: &ClubRow) -> String {
    format!("/clubs/{}", club.slug)
}

fn member_json(m: &MemberRow, viewer: &CurrentUser, viewer_active: bool) -> serde_json::Value {
    // The share flag is club-internal: active members (and the member
    // themself) see it; a logged-in outsider browsing the club page
    // does not learn who shares their logbook.
    let show_share = viewer_active || viewer.sub == m.user_sub;
    serde_json::json!({
        "user_sub": m.user_sub,
        "username": m.username.clone().unwrap_or_default(),
        "display_name": m.display_name.clone().unwrap_or_default(),
        "colour": m.colour.clone().unwrap_or_else(|| "#22d3ee".into()),
        "role": m.role,
        "status": m.status,
        "member_since": m.member_since,
        "share_logbook": if show_share { serde_json::json!(m.share_logbook != 0) } else { serde_json::Value::Null },
        "joined_at": m.joined_at,
    })
}

fn club_json(club: &ClubRow) -> serde_json::Value {
    serde_json::json!({
        "id": club.id,
        "slug": club.slug,
        "name": club.name,
        "about": club.about,
        "website_url": club.website_url,
        "created_by_sub": club.created_by_sub,
        "created_at": club.created_at,
    })
}

async fn club_detail(
    pool: &Pool,
    club: &ClubRow,
    viewer: &CurrentUser,
) -> ApiResult<serde_json::Value> {
    let members = members_of(pool, club.id).await?;
    let mine = members.iter().find(|m| m.user_sub == viewer.sub);
    let viewer_active = mine.is_some_and(|m| m.status == "active");
    let is_owner = mine.is_some_and(|m| m.role == "owner");
    let pending_mine: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM club_join_requests \
         WHERE club_id = $1 AND user_sub = $2 AND status = 'pending'",
    )
    .bind(club.id)
    .bind(&viewer.sub)
    .fetch_one(pool)
    .await?;
    let mut detail = club_json(club);
    detail["member_count"] = serde_json::json!(members.len());
    detail["active_member_count"] =
        serde_json::json!(members.iter().filter(|m| m.status == "active").count());
    detail["members"] = serde_json::json!(
        members
            .iter()
            .map(|m| member_json(m, viewer, viewer_active))
            .collect::<Vec<_>>()
    );
    detail["my_membership"] = match mine {
        Some(m) => member_json(m, viewer, true),
        None => serde_json::Value::Null,
    };
    detail["my_pending_request"] = serde_json::json!(pending_mine > 0);
    // Who is sharing their personal log with this club (active
    // members only — an inactive member's sharing pauses with them).
    detail["shared_logbooks"] = if viewer_active {
        serde_json::json!(
            members
                .iter()
                .filter(|m| m.status == "active" && m.share_logbook != 0)
                .map(|m| member_json(m, viewer, true))
                .collect::<Vec<_>>()
        )
    } else {
        serde_json::json!([])
    };
    if is_owner {
        let requests: Vec<(i64, String, String, i64, Option<String>, Option<String>)> =
            sqlx::query_as(
                "SELECT r.id, r.user_sub, r.message, r.created_at, u.username, u.display_name \
                 FROM club_join_requests r LEFT JOIN app_users u ON u.sub = r.user_sub \
                 WHERE r.club_id = $1 AND r.status = 'pending' ORDER BY r.created_at, r.id",
            )
            .bind(club.id)
            .fetch_all(pool)
            .await?;
        detail["join_requests"] = serde_json::json!(
            requests
                .into_iter()
                .map(|(id, user_sub, message, created_at, username, display_name)| {
                    serde_json::json!({
                        "id": id, "user_sub": user_sub, "message": message,
                        "created_at": created_at,
                        "username": username.unwrap_or_default(),
                        "display_name": display_name.unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>()
        );
    } else {
        detail["join_requests"] = serde_json::json!([]);
    }
    Ok(detail)
}

// ---------- club CRUD ----------

async fn list_clubs(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let clubs = sqlx::query_as::<_, ClubRow>(
        "SELECT id, slug, name, about, website_url, created_by_sub, created_at \
         FROM clubs ORDER BY name",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut out = Vec::new();
    for club in &clubs {
        let members = members_of(&state.pool, club.id).await?;
        let mine = members.iter().find(|m| m.user_sub == user.sub);
        let pending_mine: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM club_join_requests \
             WHERE club_id = $1 AND user_sub = $2 AND status = 'pending'",
        )
        .bind(club.id)
        .bind(&user.sub)
        .fetch_one(&state.pool)
        .await?;
        let mut v = club_json(club);
        v["member_count"] = serde_json::json!(members.len());
        v["active_member_count"] =
            serde_json::json!(members.iter().filter(|m| m.status == "active").count());
        v["my_role"] = serde_json::json!(mine.map(|m| m.role.clone()));
        v["my_status"] = serde_json::json!(mine.map(|m| m.status.clone()));
        v["my_pending_request"] = serde_json::json!(pending_mine > 0);
        out.push(v);
    }
    Ok(Json(serde_json::json!(out)))
}

#[derive(Debug, Deserialize)]
struct ClubInput {
    name: String,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    about: String,
    #[serde(default)]
    website_url: String,
}

async fn create_club(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Json(input): Json<ClubInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    ensure_janus(&state)?;
    if !user.can_edit() {
        return Err(err(
            StatusCode::FORBIDDEN,
            "creating a club needs the edit (or admin) role",
        ));
    }
    validate_club_fields(&input.name, &input.website_url)?;
    // Slug: explicit (validated, must be free) or derived from the
    // name with -2, -3, ... suffixes until free.
    let base = match &input.slug {
        Some(s) if !s.trim().is_empty() => {
            let s = s.trim().to_ascii_lowercase();
            if !valid_slug(&s) {
                return Err(err(
                    StatusCode::BAD_REQUEST,
                    "slug must be lowercase letters, digits and dashes",
                ));
            }
            s
        }
        _ => slugify(&input.name),
    };
    let mut slug = base.clone();
    for n in 2.. {
        let taken: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clubs WHERE slug = $1")
            .bind(&slug)
            .fetch_one(&state.pool)
            .await?;
        if taken == 0 {
            break;
        }
        if input.slug.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            return Err(err(StatusCode::CONFLICT, "that club slug is taken"));
        }
        slug = format!("{base}-{n}");
    }
    let t = crate::auth::now();
    let club_id: i64 = sqlx::query_scalar(
        "INSERT INTO clubs (slug, name, about, website_url, created_by_sub, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(&slug)
    .bind(input.name.trim())
    .bind(input.about.trim())
    .bind(input.website_url.trim())
    .bind(&user.sub)
    .bind(t)
    .fetch_one(&state.pool)
    .await?;
    sqlx::query(
        "INSERT INTO club_members (club_id, user_sub, role, status, member_since, \
         share_logbook, joined_at) VALUES ($1, $2, 'owner', 'active', $3, 0, $4)",
    )
    .bind(club_id)
    .bind(&user.sub)
    .bind(today_utc())
    .bind(t)
    .execute(&state.pool)
    .await?;
    let club = club_by_slug(&state.pool, &slug).await?;
    Ok((
        StatusCode::CREATED,
        Json(club_detail(&state.pool, &club, &user).await?),
    ))
}

async fn get_club(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    Ok(Json(club_detail(&state.pool, &club, &user).await?))
}

#[derive(Debug, Deserialize)]
struct ClubUpdate {
    name: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    website_url: String,
}

async fn update_club(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
    Json(input): Json<ClubUpdate>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    validate_club_fields(&input.name, &input.website_url)?;
    // Slug is immutable: it is in URLs people bookmark.
    sqlx::query("UPDATE clubs SET name = $1, about = $2, website_url = $3 WHERE id = $4")
        .bind(input.name.trim())
        .bind(input.about.trim())
        .bind(input.website_url.trim())
        .bind(club.id)
        .execute(&state.pool)
        .await?;
    let club = club_by_slug(&state.pool, &slug).await?;
    Ok(Json(club_detail(&state.pool, &club, &user).await?))
}

async fn delete_club(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    // Tell the members before the rows go; the notification's
    // club_id is SET NULL by the delete, title/body carry the name.
    for member in members_of(&state.pool, club.id).await? {
        notify(
            &state.pool,
            &member.user_sub,
            &user,
            "club_deleted",
            &format!("{} was deleted", club.name),
            &format!(
                "{} deleted the club {} and its club logbook. Your personal logbook is untouched.",
                actor_name(&user),
                club.name
            ),
            "/clubs",
            Some(club.id),
        )
        .await?;
    }
    // Deleting a club deletes its club logbook with it (the entries
    // were the club's, not personal rows in disguise — they do not
    // fall back into authors' personal logs). Personal logs and
    // share flags on other clubs are untouched.
    for sql in [
        "DELETE FROM log_entries WHERE club_id = $1",
        "DELETE FROM club_join_requests WHERE club_id = $1",
        "DELETE FROM club_members WHERE club_id = $1",
        "DELETE FROM clubs WHERE id = $1",
    ] {
        sqlx::query(sql).bind(club.id).execute(&state.pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------- join requests & membership ----------

#[derive(Debug, Deserialize)]
struct JoinRequestInput {
    #[serde(default)]
    message: String,
}

async fn create_join_request(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
    Json(input): Json<JoinRequestInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    ensure_janus(&state)?;
    // Any personal-layer role may ask (middleware enforces that much).
    let club = club_by_slug(&state.pool, &slug).await?;
    if membership(&state.pool, club.id, &user.sub).await?.is_some() {
        return Err(err(StatusCode::CONFLICT, "you are already a member of this club"));
    }
    let pending: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM club_join_requests \
         WHERE club_id = $1 AND user_sub = $2 AND status = 'pending'",
    )
    .bind(club.id)
    .bind(&user.sub)
    .fetch_one(&state.pool)
    .await?;
    if pending > 0 {
        return Err(err(
            StatusCode::CONFLICT,
            "you already have a pending request for this club",
        ));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO club_join_requests (club_id, user_sub, message, status, created_at) \
         VALUES ($1, $2, $3, 'pending', $4) RETURNING id",
    )
    .bind(club.id)
    .bind(&user.sub)
    .bind(input.message.trim())
    .bind(crate::auth::now())
    .fetch_one(&state.pool)
    .await?;
    let message = input.message.trim();
    let body = if message.is_empty() {
        format!("{} asked to join {}.", actor_name(&user), club.name)
    } else {
        let snippet: String = message.chars().take(200).collect();
        format!(
            "{} asked to join {}: \u{201c}{snippet}\u{201d}",
            actor_name(&user),
            club.name
        )
    };
    notify(
        &state.pool,
        &owner_sub(&state.pool, &club).await?,
        &user,
        "club_join_requested",
        &format!("Join request for {}", club.name),
        &body,
        &club_link(&club),
        Some(club.id),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "id": id, "status": "pending" })),
    ))
}

async fn decide_join_request(
    state: &AuthState,
    user: &CurrentUser,
    slug: &str,
    request_id: i64,
    approve: bool,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(state)?;
    let club = club_by_slug(&state.pool, slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    let request: Option<(String, String)> = sqlx::query_as(
        "SELECT user_sub, status FROM club_join_requests WHERE id = $1 AND club_id = $2",
    )
    .bind(request_id)
    .bind(club.id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((requester_sub, status)) = request else {
        return Err(err(StatusCode::NOT_FOUND, "join request not found"));
    };
    if status != "pending" {
        return Err(err(StatusCode::CONFLICT, "that request was already decided"));
    }
    let t = crate::auth::now();
    sqlx::query(
        "UPDATE club_join_requests SET status = $1, decided_at = $2, decided_by = $3 WHERE id = $4",
    )
    .bind(if approve { "approved" } else { "declined" })
    .bind(t)
    .bind(&user.sub)
    .bind(request_id)
    .execute(&state.pool)
    .await?;
    if approve && membership(&state.pool, club.id, &requester_sub).await?.is_none() {
        sqlx::query(
            "INSERT INTO club_members (club_id, user_sub, role, status, member_since, \
             share_logbook, joined_at) VALUES ($1, $2, 'member', 'active', $3, 0, $4)",
        )
        .bind(club.id)
        .bind(&requester_sub)
        .bind(today_utc())
        .bind(t)
        .execute(&state.pool)
        .await?;
    }
    let (kind, title, body) = if approve {
        (
            "club_join_approved",
            format!("Welcome to {}", club.name),
            format!(
                "{} approved your request to join {}.",
                actor_name(user),
                club.name
            ),
        )
    } else {
        (
            "club_join_declined",
            format!("Join request declined for {}", club.name),
            format!(
                "{} declined your request to join {}. You can ask again later.",
                actor_name(user),
                club.name
            ),
        )
    };
    notify(
        &state.pool,
        &requester_sub,
        user,
        kind,
        &title,
        &body,
        &club_link(&club),
        Some(club.id),
    )
    .await?;
    Ok(Json(club_detail(&state.pool, &club, user).await?))
}

async fn approve_join_request(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, id)): Path<(String, i64)>,
) -> ApiResult<Json<serde_json::Value>> {
    decide_join_request(&state, &user, &slug, id, true).await
}

async fn decline_join_request(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, id)): Path<(String, i64)>,
) -> ApiResult<Json<serde_json::Value>> {
    decide_join_request(&state, &user, &slug, id, false).await
}

/// Picker source for "add member": everyone who has ever logged in
/// to Bandscope (app_users). Logged-in callers only (middleware).
async fn list_club_users(
    State(state): State<AuthState>,
    axum::Extension(_user): axum::Extension<CurrentUser>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT sub, username, display_name, colour FROM app_users ORDER BY username",
    )
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(serde_json::json!(
        rows.into_iter()
            .map(|(sub, username, display_name, colour)| serde_json::json!({
                "sub": sub, "username": username,
                "display_name": display_name, "colour": colour,
            }))
            .collect::<Vec<_>>()
    )))
}

#[derive(Debug, Deserialize)]
struct AddMemberInput {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    user_sub: Option<String>,
    #[serde(default)]
    member_since: Option<String>,
}

async fn add_member(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
    Json(input): Json<AddMemberInput>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    let target_sub: Option<String> = match (&input.user_sub, &input.username) {
        (Some(sub), _) if !sub.trim().is_empty() => {
            sqlx::query_scalar("SELECT sub FROM app_users WHERE sub = $1")
                .bind(sub.trim())
                .fetch_optional(&state.pool)
                .await?
        }
        (_, Some(username)) if !username.trim().is_empty() => {
            sqlx::query_scalar("SELECT sub FROM app_users WHERE lower(username) = lower($1)")
                .bind(username.trim())
                .fetch_optional(&state.pool)
                .await?
        }
        _ => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "give a username (from the picker) or user_sub",
            ))
        }
    };
    let Some(target_sub) = target_sub else {
        return Err(err(
            StatusCode::NOT_FOUND,
            "no Bandscope user with that username (they must log in once first)",
        ));
    };
    if membership(&state.pool, club.id, &target_sub).await?.is_some() {
        return Err(err(StatusCode::CONFLICT, "already a member of this club"));
    }
    let member_since = match &input.member_since {
        Some(d) if !d.trim().is_empty() => {
            if !valid_iso_date(d.trim()) {
                return Err(err(
                    StatusCode::BAD_REQUEST,
                    "member_since must be a date like 2026-12-19",
                ));
            }
            d.trim().to_string()
        }
        _ => today_utc(),
    };
    let t = crate::auth::now();
    sqlx::query(
        "INSERT INTO club_members (club_id, user_sub, role, status, member_since, \
         share_logbook, joined_at) VALUES ($1, $2, 'member', 'active', $3, 0, $4)",
    )
    .bind(club.id)
    .bind(&target_sub)
    .bind(&member_since)
    .bind(t)
    .execute(&state.pool)
    .await?;
    // A direct add supersedes any pending join request from this
    // user: mark it approved (same end state as the approve path,
    // with the owner as decider) instead of leaving a pending ghost
    // in the owner's list that would also block them asking again
    // if they are later removed.
    sqlx::query(
        "UPDATE club_join_requests SET status = 'approved', decided_at = $1,          decided_by = $2 WHERE club_id = $3 AND user_sub = $4 AND status = 'pending'",
    )
    .bind(t)
    .bind(&user.sub)
    .bind(club.id)
    .bind(&target_sub)
    .execute(&state.pool)
    .await?;
    notify(
        &state.pool,
        &target_sub,
        &user,
        "club_member_added",
        &format!("You were added to {}", club.name),
        &format!("{} added you to {}.", actor_name(&user), club.name),
        &club_link(&club),
        Some(club.id),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(club_detail(&state.pool, &club, &user).await?),
    ))
}

async fn remove_member(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, target_sub)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    let Some(target) = membership(&state.pool, club.id, &target_sub).await? else {
        return Err(err(StatusCode::NOT_FOUND, "not a member of this club"));
    };
    if target.role == "owner" {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "the owner cannot be removed; delete the club instead",
        ));
    }
    // Their club log entries stay (author_sub records who logged
    // them); their personal log is untouched.
    sqlx::query("DELETE FROM club_members WHERE club_id = $1 AND user_sub = $2")
        .bind(club.id)
        .bind(&target_sub)
        .execute(&state.pool)
        .await?;
    notify(
        &state.pool,
        &target_sub,
        &user,
        "club_member_removed",
        &format!("You were removed from {}", club.name),
        &format!(
            "{} removed you from {}. Your personal logbook is untouched.",
            actor_name(&user),
            club.name
        ),
        &club_link(&club),
        Some(club.id),
    )
    .await?;
    Ok(Json(club_detail(&state.pool, &club, &user).await?))
}

#[derive(Debug, Deserialize)]
struct MemberStatusInput {
    status: String,
}

async fn set_member_status(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, target_sub)): Path<(String, String)>,
    Json(input): Json<MemberStatusInput>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    if !["active", "inactive"].contains(&input.status.as_str()) {
        return Err(err(StatusCode::BAD_REQUEST, "status must be active or inactive"));
    }
    let club = club_by_slug(&state.pool, &slug).await?;
    require_owner(&membership(&state.pool, club.id, &user.sub).await?)?;
    let Some(target) = membership(&state.pool, club.id, &target_sub).await? else {
        return Err(err(StatusCode::NOT_FOUND, "not a member of this club"));
    };
    if target.role == "owner" {
        return Err(err(StatusCode::BAD_REQUEST, "the owner stays active"));
    }
    sqlx::query("UPDATE club_members SET status = $1 WHERE club_id = $2 AND user_sub = $3")
        .bind(&input.status)
        .bind(club.id)
        .bind(&target_sub)
        .execute(&state.pool)
        .await?;
    if target.status != input.status {
        let (kind, title, body) = if input.status == "inactive" {
            (
                "club_member_deactivated",
                format!("Your {} membership is inactive", club.name),
                format!(
                    "{} set your {} membership inactive. Club logbook and shared-log access pause; your personal logbook is untouched.",
                    actor_name(&user),
                    club.name
                ),
            )
        } else {
            (
                "club_member_reactivated",
                format!("Your {} membership is active again", club.name),
                format!(
                    "{} reactivated your {} membership.",
                    actor_name(&user),
                    club.name
                ),
            )
        };
        notify(
            &state.pool,
            &target_sub,
            &user,
            kind,
            &title,
            &body,
            &club_link(&club),
            Some(club.id),
        )
        .await?;
    }
    Ok(Json(club_detail(&state.pool, &club, &user).await?))
}

async fn leave_club(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    let Some(mine) = membership(&state.pool, club.id, &user.sub).await? else {
        return Err(err(StatusCode::NOT_FOUND, "you are not a member of this club"));
    };
    if mine.role == "owner" {
        return Err(err(
            StatusCode::FORBIDDEN,
            "the owner cannot leave; delete the club instead",
        ));
    }
    sqlx::query("DELETE FROM club_members WHERE club_id = $1 AND user_sub = $2")
        .bind(club.id)
        .bind(&user.sub)
        .execute(&state.pool)
        .await?;
    notify(
        &state.pool,
        &owner_sub(&state.pool, &club).await?,
        &user,
        "club_member_left",
        &format!("A member left {}", club.name),
        &format!("{} left {}.", actor_name(&user), club.name),
        &club_link(&club),
        Some(club.id),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct ShareInput {
    share_logbook: bool,
}

async fn set_share(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
    Json(input): Json<ShareInput>,
) -> ApiResult<Json<serde_json::Value>> {
    ensure_janus(&state)?;
    let club = club_by_slug(&state.pool, &slug).await?;
    if membership(&state.pool, club.id, &user.sub).await?.is_none() {
        return Err(err(StatusCode::NOT_FOUND, "you are not a member of this club"));
    }
    sqlx::query(
        "UPDATE club_members SET share_logbook = $1 WHERE club_id = $2 AND user_sub = $3",
    )
    .bind(input.share_logbook as i64)
    .bind(club.id)
    .bind(&user.sub)
    .execute(&state.pool)
    .await?;
    Ok(Json(club_detail(&state.pool, &club, &user).await?))
}

// ---------- club logbook + shared personal logs ----------

/// Log entries with author identity attached for display.
async fn enrich_authors(
    pool: &Pool,
    entries: Vec<LogEntry>,
) -> ApiResult<Vec<serde_json::Value>> {
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let (username, display_name) = match &e.author_sub {
            Some(sub) => {
                let row: Option<(String, String)> = sqlx::query_as(
                    "SELECT username, display_name FROM app_users WHERE sub = $1",
                )
                .bind(sub)
                .fetch_optional(pool)
                .await?;
                row.unwrap_or_default()
            }
            None => (String::new(), String::new()),
        };
        let mut v = serde_json::to_value(&e).unwrap_or(serde_json::Value::Null);
        v["author_username"] = serde_json::json!(username);
        v["author_display_name"] = serde_json::json!(display_name);
        out.push(v);
    }
    Ok(out)
}

async fn active_club(
    state: &AuthState,
    user: &CurrentUser,
    slug: &str,
) -> ApiResult<(ClubRow, MemberRow)> {
    ensure_janus(state)?;
    let club = club_by_slug(&state.pool, slug).await?;
    let mine = membership(&state.pool, club.id, &user.sub).await?;
    let mine = require_active_member(&mine)?.clone();
    Ok((club, mine))
}

async fn list_club_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let (club, _) = active_club(&state, &user, &slug).await?;
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE club_id = $1 \
         ORDER BY heard_at DESC, id DESC"
    ))
    .bind(club.id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(serde_json::json!(enrich_authors(&state.pool, rows).await?)))
}

async fn create_club_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
    Json(input): Json<LogInput>,
) -> ApiResult<Response> {
    let (club, _) = active_club(&state, &user, &slug).await?;
    validate_log_input(&input)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO log_entries (heard_at, freq_hz, mode, station, rst, receiver, antenna, \
         notes, latitude, longitude, owner_sub, author_sub, club_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) RETURNING id",
    )
    .bind(&input.heard_at)
    .bind(input.freq_hz)
    .bind(&input.mode)
    .bind(&input.station)
    .bind(&input.rst)
    .bind(&input.receiver)
    .bind(&input.antenna)
    .bind(&input.notes)
    .bind(input.latitude)
    .bind(input.longitude)
    .bind(&user.sub) // owner_sub = author (see migration 014 note)
    .bind(&user.sub)
    .bind(club.id)
    .fetch_one(&state.pool)
    .await?;
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = $1 AND club_id = $2"
    ))
    .bind(id)
    .bind(club.id)
    .fetch_one(&state.pool)
    .await?;
    let enriched = enrich_authors(&state.pool, vec![row]).await?;
    Ok((StatusCode::CREATED, Json(enriched.into_iter().next().unwrap())).into_response())
}

async fn club_log_entry(
    state: &AuthState,
    club: &ClubRow,
    id: i64,
) -> ApiResult<LogEntry> {
    sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = $1 AND club_id = $2"
    ))
    .bind(id)
    .bind(club.id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "log entry not found"))
}

fn require_can_modify(entry: &LogEntry, user: &CurrentUser, mine: &MemberRow) -> ApiResult<()> {
    if mine.role == "owner" || entry.author_sub.as_deref() == Some(user.sub.as_str()) {
        Ok(())
    } else {
        // Members can see the entry exists, so 403 (not 404) is honest.
        Err(err(
            StatusCode::FORBIDDEN,
            "you can only edit your own club entries (the owner can edit any)",
        ))
    }
}

async fn get_club_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, id)): Path<(String, i64)>,
) -> ApiResult<Json<serde_json::Value>> {
    let (club, _) = active_club(&state, &user, &slug).await?;
    let row = club_log_entry(&state, &club, id).await?;
    let enriched = enrich_authors(&state.pool, vec![row]).await?;
    Ok(Json(enriched.into_iter().next().unwrap()))
}

async fn update_club_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, id)): Path<(String, i64)>,
    Json(input): Json<LogInput>,
) -> ApiResult<Json<serde_json::Value>> {
    let (club, mine) = active_club(&state, &user, &slug).await?;
    let entry = club_log_entry(&state, &club, id).await?;
    require_can_modify(&entry, &user, &mine)?;
    validate_log_input(&input)?;
    sqlx::query(
        "UPDATE log_entries SET heard_at = $1, freq_hz = $2, mode = $3, station = $4, rst = $5, \
         receiver = $6, antenna = $7, notes = $8, latitude = $9, longitude = $10 \
         WHERE id = $11 AND club_id = $12",
    )
    .bind(&input.heard_at)
    .bind(input.freq_hz)
    .bind(&input.mode)
    .bind(&input.station)
    .bind(&input.rst)
    .bind(&input.receiver)
    .bind(&input.antenna)
    .bind(&input.notes)
    .bind(input.latitude)
    .bind(input.longitude)
    .bind(id)
    .bind(club.id)
    .execute(&state.pool)
    .await?;
    let row = club_log_entry(&state, &club, id).await?;
    let enriched = enrich_authors(&state.pool, vec![row]).await?;
    Ok(Json(enriched.into_iter().next().unwrap()))
}

async fn delete_club_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, id)): Path<(String, i64)>,
) -> ApiResult<StatusCode> {
    let (club, mine) = active_club(&state, &user, &slug).await?;
    let entry = club_log_entry(&state, &club, id).await?;
    require_can_modify(&entry, &user, &mine)?;
    sqlx::query("DELETE FROM log_entries WHERE id = $1 AND club_id = $2")
        .bind(id)
        .bind(club.id)
        .execute(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_shared(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let (club, _) = active_club(&state, &user, &slug).await?;
    let members = members_of(&state.pool, club.id).await?;
    Ok(Json(serde_json::json!(
        members
            .iter()
            .filter(|m| m.status == "active" && m.share_logbook != 0)
            .map(|m| member_json(m, &user, true))
            .collect::<Vec<_>>()
    )))
}

async fn shared_log(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Path((slug, target_sub)): Path<(String, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    let (club, _) = active_club(&state, &user, &slug).await?;
    // Target must be an active member sharing with this club; every
    // other case (not a member, inactive, share off) is the same 404.
    let target = membership(&state.pool, club.id, &target_sub).await?;
    match &target {
        Some(m) if m.status == "active" && m.share_logbook != 0 => {}
        _ => return Err(err(StatusCode::NOT_FOUND, "not found")),
    }
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries \
         WHERE owner_sub = $1 AND club_id IS NULL ORDER BY heard_at DESC, id DESC"
    ))
    .bind(&target_sub)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(serde_json::json!(enrich_authors(&state.pool, rows).await?)))
}

pub fn club_routes() -> Router<AuthState> {
    Router::new()
        .route("/api/clubs", get(list_clubs).post(create_club))
        .route("/api/club-users", get(list_club_users))
        .route(
            "/api/clubs/{slug}",
            get(get_club).put(update_club).delete(delete_club),
        )
        .route("/api/clubs/{slug}/join-requests", post(create_join_request))
        .route(
            "/api/clubs/{slug}/join-requests/{id}/approve",
            post(approve_join_request),
        )
        .route(
            "/api/clubs/{slug}/join-requests/{id}/decline",
            post(decline_join_request),
        )
        .route("/api/clubs/{slug}/members", post(add_member))
        .route(
            "/api/clubs/{slug}/members/{sub}",
            put(set_member_status).delete(remove_member),
        )
        .route("/api/clubs/{slug}/leave", post(leave_club))
        .route("/api/clubs/{slug}/share", put(set_share))
        .route(
            "/api/clubs/{slug}/log",
            get(list_club_log).post(create_club_log),
        )
        .route(
            "/api/clubs/{slug}/log/{id}",
            get(get_club_log).put(update_club_log).delete(delete_club_log),
        )
        .route("/api/clubs/{slug}/shared", get(list_shared))
        .route("/api/clubs/{slug}/shared/{sub}/log", get(shared_log))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthMode;
    use crate::tests::{add_session, auth_test_app, call};

    #[test]
    fn date_from_unix_known_days() {
        assert_eq!(date_from_unix(0), "1970-01-01");
        assert_eq!(date_from_unix(1_700_000_000), "2023-11-14");
        assert_eq!(date_from_unix(951_782_400), "2000-02-29"); // leap day
        assert_eq!(slugify("Ottawa Amateur Radio Club!"), "ottawa-amateur-radio-club");
        assert_eq!(slugify("  VE3 -- Test  "), "ve3-test");
        assert_eq!(slugify("!!!"), "club");
        assert!(valid_slug("ve3-test-2"));
        assert!(!valid_slug("-ve3"));
        assert!(!valid_slug("VE3"));
    }

    fn entry_json(station: &str) -> serde_json::Value {
        serde_json::json!({"heard_at":"2026-12-19T01:00:00Z","freq_hz":7074000,
                           "mode":"FT8","station":station})
    }

    #[tokio::test]
    async fn club_authz_matrix_and_join_flow() {
        let (app, pool) = auth_test_app(AuthMode::Janus).await;
        let owner = add_session(&pool, "owner-sub", &["login", "read", "edit", "admin"]).await;
        let member = add_session(&pool, "member-sub", &["login", "read"]).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let outsider = add_session(&pool, "outsider-sub", &["login", "read"]).await;
        // Personal entries for owner + member (shared-log checks).
        for (sub, station) in [("owner-sub", "VE3OWN"), ("member-sub", "VE3MEM")] {
            sqlx::query(
                "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub, author_sub) \
                 VALUES ('2026-12-19T00:00:00Z', 7074000, $1, $2, $3)",
            )
            .bind(station).bind(sub).bind(sub)
            .execute(&pool).await.unwrap();
        }

        // Anonymous: everything club-shaped is 401 in Janus mode.
        for (m, uri) in [("GET", "/api/clubs"), ("GET", "/api/clubs/ve3-test"),
                         ("POST", "/api/clubs"), ("GET", "/api/club-users")] {
            assert_eq!(call(&app, m, uri, None, false, None).await.0,
                       StatusCode::UNAUTHORIZED, "{m} {uri}");
        }
        // Read-only user cannot create a club; editor/owner can.
        assert_eq!(
            call(&app, "POST", "/api/clubs", Some(&reader), true,
                 Some(serde_json::json!({"name":"Nope Club"}))).await.0,
            StatusCode::FORBIDDEN);
        let (status, body) = call(&app, "POST", "/api/clubs", Some(&owner), true,
            Some(serde_json::json!({"name":"VE3 Test Club","about":"Hello!",
                                    "website_url":"https://example.org"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(body.contains("\"slug\":\"ve3-test-club\""), "{body}");
        assert!(body.contains("\"role\":\"owner\""), "{body}");
        let slug = "ve3-test-club";

        // Discovery: any logged-in user sees info + members, but not
        // the club log or shared logs (404 no-leak), nor share flags.
        let (status, body) = call(&app, "GET", &format!("/api/clubs/{slug}"),
                                  Some(&outsider), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Hello!") && body.contains("\"share_logbook\":null"), "{body}");
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/log"),
                        Some(&outsider), false, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/shared/owner-sub/log"),
                        Some(&outsider), false, None).await.0, StatusCode::NOT_FOUND);
        // Non-owner cannot manage.
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}"), Some(&outsider), true,
                        Some(serde_json::json!({"name":"Hijack"}))).await.0,
                   StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/members"),
                        Some(&outsider), true,
                        Some(serde_json::json!({"username":"member-sub"}))).await.0,
                   StatusCode::FORBIDDEN);

        // Join flow: member requests, duplicate 409, non-owner cannot
        // approve, owner approves; reader requests and is declined,
        // then may ask again.
        let (status, body) = call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
            Some(&member), true, Some(serde_json::json!({"message":"please"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let req_id: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
                        Some(&member), true, Some(serde_json::json!({}))).await.0,
                   StatusCode::CONFLICT);
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{req_id}/approve"),
                        Some(&member), true, None).await.0, StatusCode::FORBIDDEN);
        // Owner sees the pending request in club detail.
        let (_, body) = call(&app, "GET", &format!("/api/clubs/{slug}"),
                             Some(&owner), false, None).await;
        assert!(body.contains("please"), "{body}");
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{req_id}/approve"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        // Already a member: join request conflicts.
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
                        Some(&member), true, Some(serde_json::json!({}))).await.0,
                   StatusCode::CONFLICT);
        let (_, body) = call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
            Some(&reader), true, Some(serde_json::json!({"message":"me too"}))).await;
        let reader_req: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{reader_req}/decline"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
                        Some(&reader), true, Some(serde_json::json!({"message":"again"})))
                   .await.0, StatusCode::CREATED);

        // Club log: active member adds; owner adds; member edits own,
        // not owner's; owner edits member's; club rows stay out of
        // personal logs.
        let (status, body) = call(&app, "POST", &format!("/api/clubs/{slug}/log"),
            Some(&member), true, Some(entry_json("VE3CLUB"))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let member_entry: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        let (_, body) = call(&app, "POST", &format!("/api/clubs/{slug}/log"),
            Some(&owner), true, Some(entry_json("VE3OWNERLOG"))).await;
        let owner_entry: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        let (status, body) = call(&app, "GET", &format!("/api/clubs/{slug}/log"),
                                  Some(&member), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("VE3CLUB") && body.contains("VE3OWNERLOG"), "{body}");
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/log/{owner_entry}"),
                        Some(&member), true, Some(entry_json("VE3HACK"))).await.0,
                   StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "DELETE", &format!("/api/clubs/{slug}/log/{owner_entry}"),
                        Some(&member), true, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/log/{member_entry}"),
                        Some(&owner), true, Some(entry_json("VE3CLUB2"))).await.0,
                   StatusCode::OK);
        let (_, body) = call(&app, "GET", "/api/log", Some(&member), false, None).await;
        assert!(body.contains("VE3MEM") && !body.contains("VE3CLUB"), "{body}");

        // Shared personal log: off by default (404), owner turns it
        // on for this club, member reads it read-only.
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/shared/owner-sub/log"),
                        Some(&member), false, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/share"),
                        Some(&owner), true,
                        Some(serde_json::json!({"share_logbook": true}))).await.0,
                   StatusCode::OK);
        let (status, body) = call(&app, "GET",
            &format!("/api/clubs/{slug}/shared/owner-sub/log"),
            Some(&member), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("VE3OWN") && !body.contains("VE3OWNERLOG"), "{body}");
        // Member's own log is not shared until they opt in.
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/shared/member-sub/log"),
                        Some(&owner), false, None).await.0, StatusCode::NOT_FOUND);
        // Non-member cannot toggle share.
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/share"),
                        Some(&outsider), true,
                        Some(serde_json::json!({"share_logbook": true}))).await.0,
                   StatusCode::NOT_FOUND);

        // Inactive member loses club log + shared views; personal log
        // untouched; their sharing (if on) pauses too.
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/share"),
                        Some(&member), true,
                        Some(serde_json::json!({"share_logbook": true}))).await.0,
                   StatusCode::OK);
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/members/member-sub"),
                        Some(&owner), true,
                        Some(serde_json::json!({"status":"inactive"}))).await.0,
                   StatusCode::OK);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/log"),
                        Some(&member), false, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/shared/owner-sub/log"),
                        Some(&member), false, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/shared/member-sub/log"),
                        Some(&owner), false, None).await.0, StatusCode::NOT_FOUND);
        let (status, body) = call(&app, "GET", "/api/log", Some(&member), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("VE3MEM"), "{body}");
        // Reactivate, then owner adds reader directly via the picker,
        // removes them; owner cannot leave/be removed.
        assert_eq!(call(&app, "PUT", &format!("/api/clubs/{slug}/members/member-sub"),
                        Some(&owner), true,
                        Some(serde_json::json!({"status":"active"}))).await.0,
                   StatusCode::OK);
        let (status, body) = call(&app, "GET", "/api/club-users", Some(&owner), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("reader-sub"), "{body}");
        // Reader still has the pending "again" request from above.
        // The picker sends user_sub (not username), and a direct add
        // clears that pending request instead of leaving a ghost.
        let (status, body) = call(&app, "POST", &format!("/api/clubs/{slug}/members"),
                        Some(&owner), true,
                        Some(serde_json::json!({"user_sub":"reader-sub"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(!body.contains("again"), "pending request not cleared: {body}");
        assert!(body.contains("\"join_requests\":[]"), "{body}");
        assert_eq!(call(&app, "DELETE", &format!("/api/clubs/{slug}/members/reader-sub"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        // Removed again, reader may ask again — no stale pending
        // request blocks them (it would 409 if the add had not
        // cleared it). Owner declines to leave state tidy.
        let (status, body) = call(&app, "POST", &format!("/api/clubs/{slug}/join-requests"),
            Some(&reader), true, Some(serde_json::json!({"message":"third time"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let req_id: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        assert_eq!(call(&app, "POST",
                        &format!("/api/clubs/{slug}/join-requests/{req_id}/decline"),
                        Some(&owner), true, None).await.0, StatusCode::OK);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/log"),
                        Some(&reader), false, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/leave"),
                        Some(&owner), true, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "DELETE", &format!("/api/clubs/{slug}/members/owner-sub"),
                        Some(&owner), true, None).await.0, StatusCode::BAD_REQUEST);
        // Member leaves; club log access ends.
        assert_eq!(call(&app, "POST", &format!("/api/clubs/{slug}/leave"),
                        Some(&member), true, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}/log"),
                        Some(&member), false, None).await.0, StatusCode::NOT_FOUND);
        // Multiple clubs + slug collision suffix.
        let (status, body) = call(&app, "POST", "/api/clubs", Some(&owner), true,
            Some(serde_json::json!({"name":"VE3 Test Club"}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(body.contains("\"slug\":\"ve3-test-club-2\""), "{body}");
        // Owner deletes second club; first club + personal logs remain.
        assert_eq!(call(&app, "DELETE", "/api/clubs/ve3-test-club-2",
                        Some(&owner), true, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(call(&app, "GET", &format!("/api/clubs/{slug}"),
                        Some(&owner), false, None).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn standalone_clubs_disabled() {
        let (app, _pool) = auth_test_app(AuthMode::Standalone).await;
        for (m, uri) in [("GET", "/api/clubs"), ("POST", "/api/clubs"),
                         ("GET", "/api/clubs/anything"), ("GET", "/api/club-users")] {
            let (status, body) = call(&app, m, uri, None, false, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{m} {uri}");
            assert!(body.contains("clubs require Janus mode"), "{body}");
        }
        // The single local user is otherwise unaffected.
        assert_eq!(call(&app, "GET", "/api/log", None, false, None).await.0, StatusCode::OK);
    }
}
