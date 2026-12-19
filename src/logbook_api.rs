//! Logbook API (Phase C): `/api/v1/logbook` for ham station software.
//!
//! Authentication, in order:
//! - **Standalone mode: open**, like the rest of standalone. There is
//!   one local user and no Janus to mint keys; the docs say so loudly
//!   because exposing a standalone instance exposes this API too.
//! - **Bearer Janus API key** (`Authorization: Bearer janus_...`):
//!   verified by Janus introspection (see `auth.rs`), must belong to
//!   this app and its owner must hold the `api` role. Scopes ride on
//!   the ordinary app roles: `api` + `read`/`login` = GET only,
//!   `api` + `edit`/`admin` = write too. `api` alone = nothing.
//! - **Session cookie**: a logged-in browser user acts as themself —
//!   read/write their own logbook, no `api` role needed (same rule as
//!   the web logbook; CSRF header still required for writes, enforced
//!   by the auth middleware).
//!
//! Scope is the caller's **personal** logbook only (`club_id IS
//! NULL`). Club logbooks are not in the API yet — a club key would be
//! a different credential story, designed later if wanted.
//!
//! Rate limit: 120 requests/minute fixed window, 429 +
//! `Retry-After: 60` beyond it. Bearer requests are limited per API
//! key *and* per client IP (both checked before introspection, so
//! rotating bad keys from one address cannot amplify into Janus);
//! session requests per user, anonymous per client IP.
//! Introspection results are cached 60 s (see auth.rs), so a revoked
//! key may work for up to a minute — documented, deliberate.

use crate::auth::{AuthState, CurrentUser};
use crate::{
    ApiError, ApiResult, LOG_COLUMNS, LogEntry, LogInput, grid_to_latlon, log_to_adif, log_to_csv,
    validate_log_input, valid_iso_date,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use std::collections::HashSet;
use std::net::SocketAddr;

pub(crate) const RATE_LIMIT_PER_MINUTE: i64 = 120;

fn err(status: StatusCode, msg: &str) -> ApiError {
    ApiError(status, msg.to_string())
}

struct Caller {
    user: CurrentUser,
}

/// Trustworthy client IP for rate limiting. Behind the bundled
/// nginx, `X-Real-IP` is overwritten with `$remote_addr` and
/// `X-Forwarded-For` gets the real address *appended*
/// (`$proxy_add_x_forwarded_for`), so the last XFF hop is nginx's
/// word and earlier hops are client-supplied decoration. Prefer
/// X-Real-IP, else that last hop, else the TCP peer, else
/// "unknown" (tests / no connect info). Header values that do not
/// parse as an IP are ignored rather than used as bucket keys an
/// attacker could rotate at will.
// Handlers take the peer as Option<Extension<ConnectInfo<..>>>:
// axum 0.8 has no optional ConnectInfo extractor, and oneshot tests
// (and any non-connect-info serving) must still work.
fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let header_ip = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| v.parse::<std::net::IpAddr>().is_ok())
            .map(str::to_string)
    };
    if let Some(ip) = header_ip("x-real-ip") {
        return ip;
    }
    if let Some(last_hop) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').map(str::trim).find(|hop| !hop.is_empty()))
        .filter(|hop| hop.parse::<std::net::IpAddr>().is_ok())
    {
        return last_hop.to_string();
    }
    peer.map(|addr| addr.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Resolve who is calling and whether they may do this. `write`
/// distinguishes GET (read scope) from mutations (write scope) for
/// API keys; session users always read/write their own log.
async fn caller(
    state: &AuthState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    session_user: Option<CurrentUser>,
    write: bool,
) -> Result<Caller, Response> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // Rate-limit before introspection so a flood of bad keys cannot
    // make us hammer Janus. A per-key bucket alone does not do
    // that: rotating keys each get a fresh bucket, so bearer
    // requests also draw on a per-client-IP bucket, checked first.
    // The per-key bucket stays for one key used from many addresses.
    // Key material itself is never stored — only its hash, same as
    // the introspection cache.
    let too_many = || {
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "60")],
            Json(serde_json::json!({
                "error": format!("rate limit exceeded ({RATE_LIMIT_PER_MINUTE}/minute)")
            })),
        )
            .into_response()
    };
    if let Some(key) = &bearer {
        if !state.rate_limit_ok(
            &format!("ip:{}", client_ip(headers, peer)),
            RATE_LIMIT_PER_MINUTE,
        ) {
            return Err(too_many());
        }
        if !state.rate_limit_ok(
            &format!("key:{}", crate::auth::hash_token(key)),
            RATE_LIMIT_PER_MINUTE,
        ) {
            return Err(too_many());
        }
    } else {
        let limit_key = if let Some(u) = &session_user {
            format!("sub:{}", u.sub)
        } else {
            format!("ip:{}", client_ip(headers, peer))
        };
        if !state.rate_limit_ok(&limit_key, RATE_LIMIT_PER_MINUTE) {
            return Err(too_many());
        }
    }

    if !state.is_janus() {
        // Standalone: open, single local user (middleware inserted it).
        let user = session_user.unwrap_or_else(CurrentUser::local);
        return Ok(Caller { user });
    }
    if let Some(key) = bearer {
        let user = state.introspect_api_key(&key).await.map_err(|status| {
            let msg = match status {
                StatusCode::FORBIDDEN => "API key owner does not hold the api role for Bandscope",
                StatusCode::BAD_GATEWAY => "cannot verify API key with Janus right now",
                _ => "invalid or inactive API key",
            };
            (status, Json(serde_json::json!({ "error": msg }))).into_response()
        })?;
        if !user.can_read_via_api() {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "API key needs a read/login (or edit/admin) role as well as api"
                })),
            )
                .into_response());
        }
        if write && !user.can_write_via_api() {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "this API key is read-only (needs edit or admin role to write)"
                })),
            )
                .into_response());
        }
        return Ok(Caller { user });
    }
    match session_user {
        Some(user) if user.can_use_personal() => Ok(Caller { user }),
        Some(_) => Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "insufficient role" })),
        )
            .into_response()),
        None => Err((
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(serde_json::json!({
                "error": "login or a Janus API key (Authorization: Bearer janus_...) required"
            })),
        )
            .into_response()),
    }
}

// ---------- bands ----------

/// Amateur band edges (Hz) for the `band` filter and ADIF BAND
/// import/dedupe. Region 2 edges where they differ, matching the
/// allocations data's convention.
pub(crate) const BANDS: &[(&str, f64, f64)] = &[
    ("160m", 1_800_000.0, 2_000_000.0),
    ("80m", 3_500_000.0, 4_000_000.0),
    ("60m", 5_330_000.0, 5_410_000.0),
    ("40m", 7_000_000.0, 7_300_000.0),
    ("30m", 10_100_000.0, 10_150_000.0),
    ("20m", 14_000_000.0, 14_350_000.0),
    ("17m", 18_068_000.0, 18_168_000.0),
    ("15m", 21_000_000.0, 21_450_000.0),
    ("12m", 24_890_000.0, 24_990_000.0),
    ("10m", 28_000_000.0, 29_700_000.0),
    ("6m", 50_000_000.0, 54_000_000.0),
    ("2m", 144_000_000.0, 148_000_000.0),
    ("70cm", 420_000_000.0, 450_000_000.0),
];

pub(crate) fn band_range(band: &str) -> Option<(f64, f64)> {
    let normalized = band.trim().to_ascii_lowercase().replace(' ', "");
    BANDS
        .iter()
        .find(|(name, _, _)| *name == normalized)
        .map(|(_, lo, hi)| (*lo, *hi))
}

pub(crate) fn band_for_freq(freq_hz: f64) -> Option<&'static str> {
    BANDS
        .iter()
        .find(|(_, lo, hi)| freq_hz >= *lo && freq_hz <= *hi)
        .map(|(name, _, _)| *name)
}

// ---------- handlers ----------

#[derive(Debug, Deserialize)]
struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    band: Option<String>,
    mode: Option<String>,
    q: Option<String>,
}

async fn own_entries(state: &AuthState, sub: &str, ascending: bool) -> ApiResult<Vec<LogEntry>> {
    let order = if ascending { "ASC" } else { "DESC" };
    Ok(sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries \
         WHERE owner_sub = ? AND club_id IS NULL ORDER BY heard_at {order}, id {order}"
    ))
    .bind(sub)
    .fetch_all(&state.pool)
    .await?)
}

async fn list_entries(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    Query(query): Query<ListQuery>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        false,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let band = match &query.band {
        Some(b) if !b.trim().is_empty() => Some(band_range(b).ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                "unknown band (try 160m, 80m, 60m, 40m, 30m, 20m, 17m, 15m, 12m, 10m, 6m, 2m, 70cm)",
            )
        })?),
        _ => None,
    };
    let from = query.from.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let to = query.to.as_deref().map(str::trim).filter(|s| !s.is_empty());
    // A bare date for `to` means the whole day.
    let to_bound = to.map(|t| {
        if t.len() == 10 {
            format!("{t}T23:59:59.999Z")
        } else {
            t.to_string()
        }
    });
    let mode = query.mode.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    let q = query.q.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    let filtered: Vec<LogEntry> = own_entries(&state, &caller.user.sub, false)
        .await?
        .into_iter()
        .filter(|e| {
            from.is_none_or(|f| e.heard_at.as_str() >= f)
                && to_bound.as_deref().is_none_or(|t| e.heard_at.as_str() <= t)
                && band.is_none_or(|(lo, hi)| e.freq_hz >= lo && e.freq_hz <= hi)
                && (mode.is_empty() || e.mode.to_ascii_lowercase() == mode)
                && (q.is_empty() || e.station.to_ascii_lowercase().contains(&q))
        })
        .collect();
    let total = filtered.len();
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    let offset = query.offset.unwrap_or(0).max(0);
    let page: Vec<LogEntry> = filtered
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    Ok(Json(serde_json::json!({
        "entries": page, "total": total, "limit": limit, "offset": offset,
    }))
    .into_response())
}

async fn get_entry(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        false,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    // Another user's (or a club) entry is 404: no existence leak.
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries \
         WHERE id = ? AND owner_sub = ? AND club_id IS NULL"
    ))
    .bind(id)
    .bind(&caller.user.sub)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "log entry not found"))?;
    Ok(Json(row).into_response())
}

async fn insert_entry(state: &AuthState, sub: &str, input: &LogInput) -> ApiResult<i64> {
    validate_log_input(input)?;
    Ok(sqlx::query(
        "INSERT INTO log_entries (heard_at, freq_hz, mode, station, rst, receiver, antenna, \
         notes, latitude, longitude, owner_sub, author_sub) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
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
    .bind(sub)
    .bind(sub)
    .execute(&state.pool)
    .await?
    .last_insert_rowid())
}

async fn fetch_own(state: &AuthState, sub: &str, id: i64) -> ApiResult<LogEntry> {
    sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries \
         WHERE id = ? AND owner_sub = ? AND club_id IS NULL"
    ))
    .bind(id)
    .bind(sub)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "log entry not found"))
}

async fn create_entry(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    Json(input): Json<LogInput>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        true,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let id = insert_entry(&state, &caller.user.sub, &input).await?;
    let row = fetch_own(&state, &caller.user.sub, id).await?;
    Ok((StatusCode::CREATED, Json(row)).into_response())
}

async fn update_entry(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    Path(id): Path<i64>,
    Json(input): Json<LogInput>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        true,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    validate_log_input(&input)?;
    let result = sqlx::query(
        "UPDATE log_entries SET heard_at = ?, freq_hz = ?, mode = ?, station = ?, rst = ?, \
         receiver = ?, antenna = ?, notes = ?, latitude = ?, longitude = ? \
         WHERE id = ? AND owner_sub = ? AND club_id IS NULL",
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
    .bind(&caller.user.sub)
    .execute(&state.pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(err(StatusCode::NOT_FOUND, "log entry not found"));
    }
    Ok(Json(fetch_own(&state, &caller.user.sub, id).await?).into_response())
}

async fn delete_entry(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        true,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let result = sqlx::query(
        "DELETE FROM log_entries WHERE id = ? AND owner_sub = ? AND club_id IS NULL",
    )
    .bind(id)
    .bind(&caller.user.sub)
    .execute(&state.pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(err(StatusCode::NOT_FOUND, "log entry not found"));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn export_adi(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        false,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let rows = own_entries(&state, &caller.user.sub, true).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"bandscope-log.adi\"",
            ),
        ],
        log_to_adif(&rows),
    )
        .into_response())
}

async fn export_csv(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        false,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let rows = own_entries(&state, &caller.user.sub, true).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"bandscope-log.csv\"",
            ),
        ],
        log_to_csv(&rows),
    )
        .into_response())
}

// ---------- ADIF import ----------

/// Parse ADIF text into records of upper-cased field -> value.
/// Header fields (before <EOH>) are discarded. Field lengths are
/// honoured exactly, so values may contain '<' and '>'.
pub(crate) fn parse_adif_records(text: &str) -> Vec<std::collections::HashMap<String, String>> {
    let bytes = text.as_bytes();
    let mut records = Vec::new();
    let mut current = std::collections::HashMap::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(close) = text[i..].find('>') else { break };
        let tag = &text[i + 1..i + close];
        i += close + 1;
        let mut parts = tag.split(':');
        let name = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        match name.as_str() {
            "EOH" => current.clear(),
            "EOR" => {
                if !current.is_empty() {
                    records.push(std::mem::take(&mut current));
                }
            }
            "" => {}
            _ => {
                let len: usize = parts
                    .next()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
                let end = (i + len).min(bytes.len());
                let value = String::from_utf8_lossy(&bytes[i..end]).trim().to_string();
                current.insert(name, value);
                i = end;
            }
        }
    }
    records
}

/// One ADIF record -> log input, or why not. CALL, QSO_DATE and
/// FREQ (MHz) or BAND are required; TIME_ON defaults to midnight;
/// GRIDSQUARE becomes coordinates; our own export's
/// "[rx: ...] [ant: ...]" comment suffixes parse back out.
pub(crate) fn adif_record_to_input(
    record: &std::collections::HashMap<String, String>,
) -> Result<LogInput, String> {
    let get = |k: &str| record.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
    let station = get("CALL").ok_or("missing CALL")?.to_string();
    let date = get("QSO_DATE").ok_or("missing QSO_DATE")?;
    if date.len() != 8 || !date.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("bad QSO_DATE '{date}' (want YYYYMMDD)"));
    }
    let iso_date = format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8]);
    if !valid_iso_date(&iso_date) {
        return Err(format!("bad QSO_DATE '{date}' (not a real date)"));
    }
    let time_raw = get("TIME_ON").unwrap_or("000000");
    let time_digits: String = time_raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let time = match time_digits.len() {
        4 => format!("{time_digits}00"),
        6 => time_digits,
        _ => return Err(format!("bad TIME_ON '{time_raw}' (want HHMM or HHMMSS)")),
    };
    let (hh, mm, ss) = (
        time[0..2].parse::<u32>().unwrap_or(99),
        time[2..4].parse::<u32>().unwrap_or(99),
        time[4..6].parse::<u32>().unwrap_or(99),
    );
    if hh > 23 || mm > 59 || ss > 60 {
        return Err(format!("bad TIME_ON '{time_raw}' (out of range)"));
    }
    let freq_hz = match get("FREQ") {
        Some(f) => {
            let mhz: f64 = f.parse().map_err(|_| format!("bad FREQ '{f}' (MHz)"))?;
            if !(mhz > 0.0) || !mhz.is_finite() {
                return Err(format!("bad FREQ '{f}' (MHz)"));
            }
            mhz * 1e6
        }
        None => match get("BAND").and_then(band_range) {
            // Band-only records land mid-band; the exact frequency
            // was never recorded and we do not invent precision
            // beyond "somewhere in this band" (documented).
            Some((lo, hi)) => (lo + hi) / 2.0,
            None => return Err("missing FREQ (MHz) and usable BAND".to_string()),
        },
    };
    let mut notes = get("COMMENT").or_else(|| get("NOTES")).unwrap_or("").to_string();
    let mut receiver = String::new();
    let mut antenna = String::new();
    // Antenna suffix is last in our export format; strip it
    // first, then the receiver suffix becomes last.
    for (marker, target) in [("[ant: ", &mut antenna), ("[rx: ", &mut receiver)] {
        if let Some(start) = notes.rfind(marker) {
            if notes.ends_with(']') {
                *target = notes[start + marker.len()..notes.len() - 1].to_string();
                notes.truncate(start);
                notes = notes.trim_end().to_string();
            }
        }
    }
    let (latitude, longitude) = match get("GRIDSQUARE").and_then(grid_to_latlon) {
        Some((lat, lon)) => (Some(lat), Some(lon)),
        None => (None, None),
    };
    Ok(LogInput {
        heard_at: format!(
            "{iso_date}T{:02}:{:02}:{:02}Z",
            hh,
            mm,
            ss.min(59)
        ),
        freq_hz,
        mode: get("MODE").unwrap_or("").to_string(),
        station,
        rst: get("RST_RCVD").or_else(|| get("RST_SENT")).unwrap_or("").to_string(),
        receiver,
        antenna,
        notes,
        latitude,
        longitude,
    })
}

/// Dedupe identity: callsign + datetime (to the second, as written)
/// + band + mode. Frequency outside every known band falls back to
/// the rounded kHz so two different SWL frequencies do not collide.
pub(crate) fn dedupe_key(station: &str, heard_at: &str, freq_hz: f64, mode: &str) -> String {
    let digits: String = heard_at.chars().filter(|c| c.is_ascii_digit()).collect();
    let datetime = format!("{:0<14}", &digits[..digits.len().min(14)]);
    let band = band_for_freq(freq_hz)
        .map(|b| b.to_string())
        .unwrap_or_else(|| format!("{}kHz", (freq_hz / 1000.0).round() as i64));
    format!(
        "{}|{}|{}|{}",
        station.trim().to_ascii_uppercase(),
        datetime,
        band,
        mode.trim().to_ascii_uppercase()
    )
}

async fn import_adi(
    State(state): State<AuthState>,
    headers: HeaderMap,
    peer: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    session: Option<axum::Extension<CurrentUser>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caller = match caller(
        &state,
        &headers,
        peer.map(|c| c.0.0),
        session.map(|e| e.0),
        true,
    )
    .await
    {
        Ok(c) => c,
        Err(resp) => return Ok(resp),
    };
    let text = String::from_utf8_lossy(&body).to_string();
    // Raw ADIF text is the contract; a JSON {"adif": "..."} body is
    // accepted too because some clients find that easier.
    let text = if text.trim_start().starts_with('{') {
        serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["adif"].as_str().map(String::from))
            .unwrap_or(text)
    } else {
        text
    };
    let records = parse_adif_records(&text);
    if records.is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "no ADIF records found (want <CALL:n>...<EOR> records)",
        ));
    }
    let mut seen: HashSet<String> = own_entries(&state, &caller.user.sub, true)
        .await?
        .iter()
        .map(|e| dedupe_key(&e.station, &e.heard_at, e.freq_hz, &e.mode))
        .collect();
    let (mut imported, mut skipped) = (0i64, 0i64);
    let mut errors: Vec<String> = Vec::new();
    for (index, record) in records.iter().enumerate() {
        match adif_record_to_input(record) {
            Ok(input) => {
                let key = dedupe_key(&input.station, &input.heard_at, input.freq_hz, &input.mode);
                if seen.contains(&key) {
                    skipped += 1;
                    continue;
                }
                match insert_entry(&state, &caller.user.sub, &input).await {
                    Ok(_) => {
                        seen.insert(key);
                        imported += 1;
                    }
                    Err(e) => errors.push(format!("record {}: {}", index + 1, e.1)),
                }
            }
            Err(reason) => errors.push(format!("record {}: {reason}", index + 1)),
        }
    }
    Ok(Json(serde_json::json!({
        "imported": imported,
        "skipped": skipped,
        "skipped_duplicates": skipped,
        "errors": errors,
    }))
    .into_response())
}

pub fn logbook_api_routes() -> Router<AuthState> {
    Router::new()
        .route("/api/v1/logbook", get(list_entries).post(create_entry))
        .route("/api/v1/logbook/export.adi", get(export_adi))
        .route("/api/v1/logbook/export.csv", get(export_csv))
        .route("/api/v1/logbook/import.adi", post(import_adi))
        .route(
            "/api/v1/logbook/{id}",
            get(get_entry).put(update_entry).delete(delete_entry),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthMode;
    use crate::tests::{add_session, auth_test_app, auth_test_app_with_internal, call, call_raw};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn adif_parse_and_dedupe_keys() {
        let adi = "header junk <ADIF_VER:5>3.1.0 <EOH>\n\
                   <CALL:6>VE3ABC <QSO_DATE:8>20261218 <TIME_ON:4>0130 <FREQ:8>7.074000 \
                   <MODE:3>FT8 <RST_RCVD:3>-12 <GRIDSQUARE:6>FN25ch \
                   <COMMENT:26>loud [rx: RTL] [ant: wire] <EOR>\n\
                   <call:3>WWV <qso_date:8>20261219 <band:3>40M <mode:2>CW <EOR>\n\
                   <QSO_DATE:8>20261219 <EOR>";
        let records = parse_adif_records(adi);
        assert_eq!(records.len(), 3);
        let first = adif_record_to_input(&records[0]).unwrap();
        assert_eq!(first.station, "VE3ABC");
        assert_eq!(first.heard_at, "2026-12-18T01:30:00Z");
        assert!((first.freq_hz - 7_074_000.0).abs() < 1.0);
        assert_eq!(first.notes, "loud");
        assert_eq!(first.receiver, "RTL");
        assert_eq!(first.antenna, "wire");
        assert!(first.latitude.is_some());
        let second = adif_record_to_input(&records[1]).unwrap();
        assert_eq!(band_for_freq(second.freq_hz), Some("40m"));
        assert!(adif_record_to_input(&records[2]).is_err()); // no CALL
        // Dedupe: same call/time/band/mode, different in-band freq.
        assert_eq!(
            dedupe_key("ve3abc", "2026-12-18T01:30:00.000Z", 7_074_000.0, "ft8"),
            dedupe_key("VE3ABC", "2026-12-18T01:30:00Z", 7_100_000.0, "FT8")
        );
        assert_ne!(
            dedupe_key("VE3ABC", "2026-12-18T01:30:00Z", 7_074_000.0, "FT8"),
            dedupe_key("VE3ABC", "2026-12-18T01:31:00Z", 7_074_000.0, "FT8")
        );
        assert_eq!(band_range("40M"), Some((7_000_000.0, 7_300_000.0)));
        assert!(band_range("banana").is_none());
    }

    /// Tiny mock Janus introspection server: answers by token value,
    /// refuses requests without Basic client auth, counts calls so
    /// the 60 s cache is observable.
    async fn mock_janus() -> (String, std::sync::Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let count = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let counter = counter.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    // Read headers, then the content-length body.
                    let mut body_start = None;
                    let mut content_length = 0usize;
                    loop {
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&buf).to_string();
                        if body_start.is_none() {
                            if let Some(pos) = text.find("\r\n\r\n") {
                                body_start = Some(pos + 4);
                                for line in text[..pos].lines() {
                                    if let Some(v) =
                                        line.to_ascii_lowercase().strip_prefix("content-length:")
                                    {
                                        content_length = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                        if let Some(start) = body_start {
                            if buf.len() >= start + content_length {
                                break;
                            }
                        }
                    }
                    counter.fetch_add(1, Ordering::SeqCst);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    let (status, payload) =
                        if !text.to_ascii_lowercase().contains("authorization: basic ") {
                            (401, serde_json::json!({"error": "invalid_client"}))
                        } else if text.contains("token=janus_read_secret") {
                            (200, serde_json::json!({"active": true, "sub": "api-reader",
                                "username": "apireader", "client_id": "bandscope",
                                "roles": ["api", "login", "read"], "token_type": "api_key"}))
                        } else if text.contains("token=janus_write_secret") {
                            (200, serde_json::json!({"active": true, "sub": "api-writer",
                                "username": "apiwriter", "client_id": "bandscope",
                                "roles": ["api", "login", "read", "edit"],
                                "token_type": "api_key"}))
                        } else if text.contains("token=janus_wrongapp_secret") {
                            (200, serde_json::json!({"active": true, "sub": "api-reader",
                                "username": "apireader", "client_id": "otherapp",
                                "roles": ["api", "read"], "token_type": "api_key"}))
                        } else if text.contains("token=janus_noapi_secret") {
                            (200, serde_json::json!({"active": true, "sub": "api-reader",
                                "username": "apireader", "client_id": "bandscope",
                                "roles": ["login", "read"], "token_type": "api_key"}))
                        } else if text.contains("token=janus_apionly_secret") {
                            (200, serde_json::json!({"active": true, "sub": "api-reader",
                                "username": "apireader", "client_id": "bandscope",
                                "roles": ["api"], "token_type": "api_key"}))
                        } else {
                            (200, serde_json::json!({"active": false}))
                        };
                    let body = payload.to_string();
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}"), count)
    }

    #[test]
    fn client_ip_trusts_only_nginxs_word() {
        let headers = |pairs: &[(&str, &str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(
                    axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    v.parse().unwrap(),
                );
            }
            h
        };
        let peer: SocketAddr = "192.0.2.9:1234".parse().unwrap();
        // X-Real-IP (nginx overwrites it) wins over everything.
        assert_eq!(
            client_ip(
                &headers(&[("x-real-ip", "203.0.113.7"),
                           ("x-forwarded-for", "198.51.100.1, 203.0.113.8")]),
                Some(peer)
            ),
            "203.0.113.7"
        );
        // No X-Real-IP: last XFF hop is the one nginx appended;
        // earlier hops are client-supplied and must not let a
        // flooder rotate buckets.
        assert_eq!(
            client_ip(
                &headers(&[("x-forwarded-for", "198.51.100.1, 198.51.100.2, 203.0.113.8")]),
                Some(peer)
            ),
            "203.0.113.8"
        );
        assert_eq!(
            client_ip(&headers(&[("x-forwarded-for", "203.0.113.8")]), None),
            "203.0.113.8"
        );
        // Garbage header values are not bucket keys: fall through.
        assert_eq!(
            client_ip(
                &headers(&[("x-real-ip", "not-an-ip"),
                           ("x-forwarded-for", "198.51.100.1, also-not")]),
                Some(peer)
            ),
            "192.0.2.9"
        );
        assert_eq!(client_ip(&headers(&[]), Some(peer)), "192.0.2.9");
        assert_eq!(client_ip(&headers(&[]), None), "unknown");
        // IPv6 survives.
        assert_eq!(
            client_ip(&headers(&[("x-real-ip", "2001:db8::1")]), None),
            "2001:db8::1"
        );
    }

    /// Bad-key floods must not amplify into Janus: rotating keys
    /// from one IP hit the per-IP bucket, and one key from many IPs
    /// hits the per-key bucket — both before introspection, so the
    /// mock Janus sees exactly RATE_LIMIT_PER_MINUTE calls.
    #[tokio::test]
    async fn bad_key_flood_is_capped_before_introspection() {
        let (janus_url, introspections) = mock_janus().await;
        let limit = RATE_LIMIT_PER_MINUTE as usize;
        // (rotate keys?, header builder per attempt index)
        for rotate_keys in [true, false] {
            // Retry if the fixed window rolls mid-flood (buckets
            // legitimately reset then); collected, not asserted,
            // until a single-window attempt completes.
            for _attempt in 0..3 {
                let pool = sqlx::sqlite::SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect("sqlite::memory:")
                    .await
                    .unwrap();
                let state = AuthState::new(
                    pool,
                    crate::auth::AuthConfig {
                        mode: AuthMode::Janus,
                        issuer_url: "http://janus.test".into(),
                        internal_url: janus_url.clone(),
                        client_id: "bandscope".into(),
                        client_secret: "x".into(),
                        public_url: "http://localhost:8080".into(),
                        cookie_secure: false,
                    },
                );
                let window = crate::auth::now() / 60;
                let before = introspections.load(Ordering::SeqCst);
                let mut statuses = Vec::new();
                for i in 0..=limit {
                    let mut h = HeaderMap::new();
                    let key = if rotate_keys {
                        format!("Bearer janus_bad_{i}")
                    } else {
                        "Bearer janus_bad_same".to_string()
                    };
                    h.insert(header::AUTHORIZATION, key.parse().unwrap());
                    if rotate_keys {
                        // Same real IP; spoofed XFF prefix rotates.
                        h.insert("x-real-ip", "203.0.113.7".parse().unwrap());
                        h.insert(
                            "x-forwarded-for",
                            format!("198.51.100.{}, 203.0.113.7", i % 250)
                                .parse()
                                .unwrap(),
                        );
                    } else {
                        h.insert(
                            "x-real-ip",
                            format!("203.0.{}.7", i % 250).parse().unwrap(),
                        );
                    }
                    let status = match caller(&state, &h, None, None, false).await {
                        Ok(_) => StatusCode::OK,
                        Err(resp) => resp.status(),
                    };
                    statuses.push(status);
                }
                if crate::auth::now() / 60 != window {
                    continue;
                }
                assert!(
                    statuses[..limit]
                        .iter()
                        .all(|st| *st == StatusCode::UNAUTHORIZED),
                    "rotate_keys={rotate_keys}: {statuses:?}"
                );
                assert_eq!(
                    statuses[limit],
                    StatusCode::TOO_MANY_REQUESTS,
                    "rotate_keys={rotate_keys}"
                );
                assert_eq!(
                    introspections.load(Ordering::SeqCst) - before,
                    limit,
                    "rotate_keys={rotate_keys}: introspection amplified past the cap"
                );
                if rotate_keys {
                    // A different client IP is not collateral damage.
                    let mut h = HeaderMap::new();
                    h.insert(
                        header::AUTHORIZATION,
                        "Bearer janus_bad_other_ip".parse().unwrap(),
                    );
                    h.insert("x-real-ip", "203.0.113.8".parse().unwrap());
                    let status = match caller(&state, &h, None, None, false).await {
                        Ok(_) => StatusCode::OK,
                        Err(resp) => resp.status(),
                    };
                    assert_eq!(status, StatusCode::UNAUTHORIZED);
                }
                break;
            }
        }
    }

    fn bearer(key: &str) -> [(&str, &str); 1] {
        // Leak is fine in tests; keeps the header tuple simple.
        [("authorization", Box::leak(format!("Bearer {key}").into_boxed_str()) as &str)]
    }

    #[tokio::test]
    async fn api_key_auth_scopes_and_crud() {
        let (janus_url, introspections) = mock_janus().await;
        let (app, pool) = auth_test_app_with_internal(AuthMode::Janus, &janus_url).await;
        let session_reader = add_session(&pool, "sess-sub", &["login", "read"]).await;
        let api_only_session = add_session(&pool, "apionly-sub", &["api"]).await;
        // Seed: reader entry, writer entry, writer club entry (excluded).
        sqlx::query("INSERT INTO clubs (slug, name, created_by_sub, created_at) \
                     VALUES ('c1', 'C1', 'api-writer', 0)")
            .execute(&pool).await.unwrap();
        for (owner, station, club) in [
            ("api-reader", "VE3READ", None),
            ("api-writer", "VE3WRITE", None),
            ("api-writer", "VE3CLUBONLY", Some(1i64)),
        ] {
            sqlx::query("INSERT INTO log_entries (heard_at, freq_hz, mode, station, \
                         owner_sub, author_sub, club_id) \
                         VALUES ('2026-12-18T01:30:00Z', 7074000, 'FT8', ?, ?, ?, ?)")
                .bind(station).bind(owner).bind(owner).bind(club)
                .execute(&pool).await.unwrap();
        }

        // Anonymous / bad key / wrong app: 401. No api role / api-only: 403.
        assert_eq!(call(&app, "GET", "/api/v1/logbook", None, false, None).await.0,
                   StatusCode::UNAUTHORIZED);
        for (key, want) in [
            ("janus_nope_secret", StatusCode::UNAUTHORIZED),
            ("janus_wrongapp_secret", StatusCode::UNAUTHORIZED),
            ("not-a-janus-key", StatusCode::UNAUTHORIZED),
            ("janus_noapi_secret", StatusCode::FORBIDDEN),
            ("janus_apionly_secret", StatusCode::FORBIDDEN),
        ] {
            let (status, _) = call_raw(&app, "GET", "/api/v1/logbook", None, false,
                                       Some(&bearer(key)), None, false).await;
            assert_eq!(status, want, "{key}");
        }

        // Read key: own personal entries only, GET only.
        let (status, body) = call_raw(&app, "GET", "/api/v1/logbook", None, false,
                                      Some(&bearer("janus_read_secret")), None, false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("VE3READ") && !body.contains("VE3WRITE"), "{body}");
        assert!(body.contains("\"total\":1"), "{body}");
        let new_entry = serde_json::json!({"heard_at":"2026-12-19T02:00:00Z",
            "freq_hz":14074000,"mode":"FT8","station":"VE3NEW"});
        let (status, _) = call_raw(&app, "POST", "/api/v1/logbook", None, false,
            Some(&bearer("janus_read_secret")), Some(new_entry.to_string()), true).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        // Cache: the read key was introspected once despite two calls.
        let before = introspections.load(Ordering::SeqCst);
        let _ = call_raw(&app, "GET", "/api/v1/logbook", None, false,
                         Some(&bearer("janus_read_secret")), None, false).await;
        assert_eq!(introspections.load(Ordering::SeqCst), before, "cache hit expected");

        // Write key: CRUD + filters + pagination; club entry invisible.
        let (status, body) = call_raw(&app, "POST", "/api/v1/logbook", None, false,
            Some(&bearer("janus_write_secret")), Some(new_entry.to_string()), true).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let new_id: i64 = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_i64().unwrap();
        let (status, body) = call_raw(&app, "GET",
            "/api/v1/logbook?band=20m&mode=ft8&q=ve3new&from=2026-12-19&to=2026-12-19",
            None, false, Some(&bearer("janus_write_secret")), None, false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("VE3NEW") && body.contains("\"total\":1"), "{body}");
        let (status, body) = call_raw(&app, "GET", "/api/v1/logbook?limit=1&offset=1",
            None, false, Some(&bearer("janus_write_secret")), None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"total\":2") && !body.contains("VE3CLUBONLY"), "{body}");
        assert_eq!(call_raw(&app, "GET", "/api/v1/logbook?band=banana", None, false,
                            Some(&bearer("janus_write_secret")), None, false).await.0,
                   StatusCode::BAD_REQUEST);
        // Reader cannot fetch writer's entry by id.
        assert_eq!(call_raw(&app, "GET", &format!("/api/v1/logbook/{new_id}"), None, false,
                            Some(&bearer("janus_read_secret")), None, false).await.0,
                   StatusCode::NOT_FOUND);
        let updated = serde_json::json!({"heard_at":"2026-12-19T02:00:00Z",
            "freq_hz":14074000,"mode":"FT8","station":"VE3NEW2"});
        assert_eq!(call_raw(&app, "PUT", &format!("/api/v1/logbook/{new_id}"), None, false,
                            Some(&bearer("janus_write_secret")),
                            Some(updated.to_string()), true).await.0, StatusCode::OK);
        assert_eq!(call_raw(&app, "DELETE", &format!("/api/v1/logbook/{new_id}"), None, false,
                            Some(&bearer("janus_write_secret")), None, false).await.0,
                   StatusCode::NO_CONTENT);

        // Session cookie: read-role user writes own log, no api role
        // needed; api-only session is refused.
        assert_eq!(call(&app, "POST", "/api/v1/logbook", Some(&session_reader), true,
                        Some(new_entry.clone())).await.0, StatusCode::CREATED);
        assert_eq!(call(&app, "GET", "/api/v1/logbook", Some(&api_only_session), false, None)
                   .await.0, StatusCode::FORBIDDEN);

        // ADIF roundtrip: export writer, import as reader (1 new),
        // import again (all duplicates), plus one broken record.
        let (status, adi) = call_raw(&app, "GET", "/api/v1/logbook/export.adi", None, false,
                                     Some(&bearer("janus_write_secret")), None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(adi.contains("<CALL:8>VE3WRITE") && !adi.contains("VE3CLUBONLY"), "{adi}");
        let import_headers = [
            ("authorization", "Bearer janus_write_secret"),
            ("content-type", "text/plain"),
        ];
        // Writer re-importing own export: everything duplicates. (Use
        // write key; read key import is a write and must 403.)
        assert_eq!(call_raw(&app, "POST", "/api/v1/logbook/import.adi", None, false,
                            Some(&[("authorization", "Bearer janus_read_secret")]),
                            Some(adi.clone()), false).await.0, StatusCode::FORBIDDEN);
        let (status, body) = call_raw(&app, "POST", "/api/v1/logbook/import.adi", None, false,
                                      Some(&import_headers), Some(adi.clone()), false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"imported\":0"), "{body}");
        let with_new = format!(
            "{adi}<CALL:6>VE3XYZ <QSO_DATE:8>20261220 <TIME_ON:6>120000 \
             <FREQ:8>14.07400 <MODE:3>FT8 <EOR>\n<QSO_DATE:8>20261220 <EOR>\n"
        );
        let (status, body) = call_raw(&app, "POST", "/api/v1/logbook/import.adi", None, false,
                                      Some(&import_headers), Some(with_new), false).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let report: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(report["imported"], 1, "{body}");
        assert_eq!(report["errors"].as_array().unwrap().len(), 1, "{body}");
        // CSV export shape.
        let (status, csv) = call_raw(&app, "GET", "/api/v1/logbook/export.csv", None, false,
                                     Some(&bearer("janus_write_secret")), None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(csv.starts_with("id,heard_at,") && csv.contains("VE3XYZ"), "{csv}");
    }

    #[tokio::test]
    async fn standalone_logbook_api_open() {
        let (app, _pool) = auth_test_app(AuthMode::Standalone).await;
        let (status, body) = call(&app, "GET", "/api/v1/logbook", None, false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(call(&app, "POST", "/api/v1/logbook", None, false,
                        Some(serde_json::json!({"heard_at":"2026-12-19T02:00:00Z",
                            "freq_hz":7074000,"station":"VE3LOCAL"}))).await.0,
                   StatusCode::CREATED);
        assert_eq!(call(&app, "GET", "/api/v1/logbook/export.adi", None, false, None).await.0,
                   StatusCode::OK);
    }
}
