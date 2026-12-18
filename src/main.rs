//! Bandscope API: spectrum allocations, SDR receiver presets, and a
//! station logbook. Rust (axum + sqlx/SQLite), following periodic-lab.
//!
//! Curated collections (allocations, receivers, meter bands, notable
//! frequencies) follow the overlay lifecycle in `overlay.rs`: the DB
//! is the working store, seed CSVs + gitignored `*-user.csv` overlays
//! are import/export artifacts moved deliberately from Settings/CLI.
//! Logbook rows are the user's own data, never touched by seeding.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, sqlite::SqlitePoolOptions};
use std::net::SocketAddr;
use tower_http::cors::CorsLayer;

mod overlay;

// ---------- models ----------

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct Allocation {
    id: i64,
    name: String,
    lane: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
    modes: String,
    description: String,
    region: String,
    source: String,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReceiverRange {
    label: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Receiver {
    id: i64,
    name: String,
    notes: String,
    ranges: Vec<ReceiverRange>,
    source: String,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct ShortwaveBand {
    id: i64,
    name: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
    mode: String,
    note: String,
    source: String,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct NotableFrequency {
    id: i64,
    slug: String,
    name: String,
    freq_hz: f64,
    mode: String,
    category: String,
    location: String,
    description: String,
    schedule: String,
    /// Approximate transmitter location (WGS84), when known.
    latitude: Option<f64>,
    longitude: Option<f64>,
    /// ISO yyyy-mm-dd when the station left the air; None while live.
    retired_as_of: Option<String>,
    /// 'seed' (from data/notable.csv) or 'user' (overlay/CRUD layer).
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct Mode {
    id: i64,
    slug: String,
    name: String,
    abbreviation: String,
    category: String,
    bandwidth: String,
    where_used: String,
    description: String,
    demodulator: String,
    notes: String,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct ExternalReference {
    id: i64,
    slug: String,
    title: String,
    publisher: String,
    url: String,
    authority: String,
    last_checked: String,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct Country {
    id: i64,
    code: String,
    name: String,
    region: String,
    regulator: String,
    reference_url: String,
    notes: String,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Deserialize)]
struct NotableInput {
    #[serde(default)]
    slug: Option<String>,
    name: String,
    freq_hz: f64,
    #[serde(default)]
    mode: String,
    category: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    schedule: String,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    retired_as_of: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NotableQuery {
    include_deleted: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct SettingsAction {
    #[serde(default)]
    collection: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    preview: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct LogEntry {
    id: i64,
    heard_at: String,
    freq_hz: f64,
    mode: String,
    station: String,
    rst: String,
    receiver: String,
    antenna: String,
    notes: String,
    /// Where the station is (or where it was heard), WGS84, optional.
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct LogInput {
    heard_at: String,
    freq_hz: f64,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    station: String,
    #[serde(default)]
    rst: String,
    #[serde(default)]
    receiver: String,
    #[serde(default)]
    antenna: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct LogQuery {
    q: Option<String>,
    mode: Option<String>,
    freq_min: Option<f64>,
    freq_max: Option<f64>,
}

// ---------- errors ----------

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        match e {
            sqlx::Error::RowNotFound => ApiError(StatusCode::NOT_FOUND, "not found".into()),
            other => ApiError(StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
        }
    }
}

type ApiResult<T> = Result<T, ApiError>;

// ---------- handlers ----------

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "service": "bandscope" }))
}

async fn list_allocations(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Allocation>>> {
    let rows = sqlx::query_as::<_, Allocation>(
        "SELECT id, name, lane, freq_low_hz, freq_high_hz, modes, description, region, source, deleted \
         FROM allocations WHERE deleted = 0 ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_receivers(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Receiver>>> {
    let rows = sqlx::query_as::<_, (i64, String, String, String, String, i64)>(
        "SELECT id, name, notes, ranges_json, source, deleted FROM receivers WHERE deleted = 0 ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    let receivers = rows
        .into_iter()
        .map(|(id, name, notes, ranges_json, source, deleted)| Receiver {
            id,
            name,
            notes,
            ranges: serde_json::from_str(&ranges_json).unwrap_or_default(),
            source,
            deleted,
        })
        .collect();
    Ok(Json(receivers))
}

async fn list_shortwave_bands(
    State(pool): State<SqlitePool>,
) -> ApiResult<Json<Vec<ShortwaveBand>>> {
    let rows = sqlx::query_as::<_, ShortwaveBand>(
        "SELECT id, name, freq_low_hz, freq_high_hz, mode, note, source, deleted \
         FROM shortwave_bands WHERE deleted = 0 ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_modes(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Mode>>> {
    let rows = sqlx::query_as::<_, Mode>(
        "SELECT id, slug, name, abbreviation, category, bandwidth, where_used, description, \
         demodulator, notes, source, locked, deleted FROM modes WHERE deleted = 0 \
         ORDER BY category, abbreviation",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_references(
    State(pool): State<SqlitePool>,
) -> ApiResult<Json<Vec<ExternalReference>>> {
    let rows = sqlx::query_as::<_, ExternalReference>(
        "SELECT id, slug, title, publisher, url, authority, last_checked, source, locked, deleted \
         FROM external_references WHERE deleted = 0 ORDER BY slug",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_countries(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Country>>> {
    let rows = sqlx::query_as::<_, Country>(
        "SELECT id, code, name, region, regulator, reference_url, notes, source, locked, deleted \
         FROM countries WHERE deleted = 0 ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

const NOTABLE_COLUMNS: &str = "id, slug, name, freq_hz, mode, category, location, description, \
    schedule, latitude, longitude, retired_as_of, source, locked, deleted";

async fn list_notable(
    State(pool): State<SqlitePool>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<NotableFrequency>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, NotableFrequency>(&format!(
        "SELECT {NOTABLE_COLUMNS} FROM notable_frequencies \
         WHERE (? = 1 OR deleted = 0) ORDER BY freq_hz"
    ))
    .bind(if include_deleted { 1_i64 } else { 0 })
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

fn slugify(name: &str, freq_hz: f64) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    format!("{}-{}", if slug.is_empty() { "station".into() } else { slug }, freq_hz as i64)
}

/// Coordinates are both-or-neither and in range; a lone latitude is
/// almost certainly a form mistake, not a place.
fn validate_coordinates(latitude: Option<f64>, longitude: Option<f64>) -> ApiResult<()> {
    match (latitude, longitude) {
        (None, None) => Ok(()),
        (Some(lat), Some(lon))
            if lat.is_finite() && lon.is_finite() && (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) =>
        {
            Ok(())
        }
        (Some(_), Some(_)) => Err(ApiError(
            StatusCode::BAD_REQUEST,
            "latitude must be -90..90 and longitude -180..180".into(),
        )),
        _ => Err(ApiError(
            StatusCode::BAD_REQUEST,
            "latitude and longitude must be given together".into(),
        )),
    }
}

/// ISO yyyy-mm-dd with a real calendar day (leap years honoured).
fn valid_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        s[0..4].parse::<i64>(),
        s[5..7].parse::<u32>(),
        s[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    d <= days[(m - 1) as usize]
}

fn validate_notable(input: &NotableInput) -> ApiResult<()> {
    if input.name.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "name is required".into()));
    }
    if !(input.freq_hz > 0.0) || !input.freq_hz.is_finite() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "freq_hz must be positive".into()));
    }
    if !["amateur", "time_space", "aviation_marine", "utility"].contains(&input.category.as_str()) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "unknown category".into()));
    }
    if let Some(date) = &input.retired_as_of {
        if !valid_iso_date(date) {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "retired_as_of must be an ISO date (yyyy-mm-dd) or null".into(),
            ));
        }
    }
    validate_coordinates(input.latitude, input.longitude)
}

async fn get_notable(pool: &SqlitePool, slug: &str) -> ApiResult<NotableFrequency> {
    Ok(sqlx::query_as::<_, NotableFrequency>(&format!(
        "SELECT {NOTABLE_COLUMNS} FROM notable_frequencies WHERE slug = ?"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

async fn create_notable(
    State(pool): State<SqlitePool>,
    Json(input): Json<NotableInput>,
) -> ApiResult<(StatusCode, Json<NotableFrequency>)> {
    validate_notable(&input)?;
    let slug = input
        .slug
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slugify(&input.name, input.freq_hz));
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM notable_frequencies WHERE slug = ?")
            .bind(&slug)
            .fetch_optional(&pool)
            .await?;
    if existing.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            format!("slug '{slug}' already exists (restore it if tombstoned)"),
        ));
    }
    sqlx::query(
        "INSERT INTO notable_frequencies \
           (slug, name, freq_hz, mode, category, location, description, schedule, latitude, longitude, retired_as_of, source, locked, deleted) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'user', 0, 0)",
    )
    .bind(&slug).bind(&input.name).bind(input.freq_hz).bind(&input.mode)
    .bind(&input.category).bind(&input.location).bind(&input.description).bind(&input.schedule)
    .bind(input.latitude).bind(input.longitude).bind(&input.retired_as_of)
    .execute(&pool).await?;
    Ok((StatusCode::CREATED, Json(get_notable(&pool, &slug).await?)))
}

async fn update_notable(
    State(pool): State<SqlitePool>,
    Path(slug): Path<String>,
    Json(input): Json<NotableInput>,
) -> ApiResult<Json<NotableFrequency>> {
    validate_notable(&input)?;
    // Slug is identity: immutable. Editing flips origin to the user
    // layer (copy-on-write) and un-tombstones.
    let result = sqlx::query(
        "UPDATE notable_frequencies SET name = ?, freq_hz = ?, mode = ?, category = ?, \
           location = ?, description = ?, schedule = ?, latitude = ?, longitude = ?, retired_as_of = ?, \
           source = 'user', deleted = 0 WHERE slug = ?",
    )
    .bind(&input.name).bind(input.freq_hz).bind(&input.mode).bind(&input.category)
    .bind(&input.location).bind(&input.description).bind(&input.schedule)
    .bind(input.latitude).bind(input.longitude).bind(&input.retired_as_of).bind(&slug)
    .execute(&pool).await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "notable frequency not found".into()));
    }
    Ok(Json(get_notable(&pool, &slug).await?))
}

async fn delete_notable(
    State(pool): State<SqlitePool>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let row = get_notable(&pool, &slug).await?;
    if row.deleted != 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    // If a seed row lurks beneath, deletion is a tombstone in the user
    // layer; a purely user-added row is simply removed.
    let def = overlay::collection("notable").unwrap();
    let seed = overlay::read_seed_rows(&overlay::data_dir(), def)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if seed.iter().any(|r| r.get("slug").map(|s| s.as_str()) == Some(slug.as_str())) {
        sqlx::query("UPDATE notable_frequencies SET deleted = 1, source = 'user' WHERE slug = ?")
            .bind(&slug).execute(&pool).await?;
    } else {
        sqlx::query("DELETE FROM notable_frequencies WHERE slug = ?")
            .bind(&slug).execute(&pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_notable(
    State(pool): State<SqlitePool>,
    Path(slug): Path<String>,
) -> ApiResult<Json<NotableFrequency>> {
    let result = sqlx::query(
        "UPDATE notable_frequencies SET deleted = 0, source = 'user' WHERE slug = ?",
    )
    .bind(&slug).execute(&pool).await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "notable frequency not found".into()));
    }
    Ok(Json(get_notable(&pool, &slug).await?))
}

// ---------- settings ----------

fn selected_collections(
    action: &SettingsAction,
) -> ApiResult<Vec<&'static overlay::CollectionDef>> {
    match &action.collection {
        None => Ok(overlay::COLLECTIONS.iter().collect()),
        Some(name) => overlay::collection(name)
            .map(|c| vec![c])
            .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, format!("unknown collection '{name}'"))),
    }
}

fn internal<T>(r: anyhow::Result<T>) -> ApiResult<T> {
    r.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))
}

async fn settings_collections(
    State(pool): State<SqlitePool>,
) -> ApiResult<Json<Vec<overlay::CollectionStatus>>> {
    let dir = overlay::data_dir();
    let mut out = Vec::new();
    for def in overlay::COLLECTIONS {
        out.push(internal(overlay::status(&pool, &dir, def).await)?);
    }
    Ok(Json(out))
}

async fn settings_reload(
    State(pool): State<SqlitePool>,
    Json(action): Json<SettingsAction>,
) -> ApiResult<Json<serde_json::Value>> {
    let dir = overlay::data_dir();
    let preview = action.preview.unwrap_or(false);
    let mut results = Vec::new();
    for def in selected_collections(&action)? {
        let diff = if preview {
            internal(overlay::reload_preview(&pool, &dir, def).await)?
        } else {
            internal(overlay::reload(&pool, &dir, def).await)?
        };
        results.push(serde_json::json!({
            "collection": def.name, "preview": preview, "diff": diff,
        }));
    }
    Ok(Json(serde_json::json!({ "results": results })))
}

async fn settings_reset(
    State(pool): State<SqlitePool>,
    Json(action): Json<SettingsAction>,
) -> ApiResult<Json<serde_json::Value>> {
    let dir = overlay::data_dir();
    let mut results = Vec::new();
    for def in selected_collections(&action)? {
        let rows = internal(overlay::reset(&pool, &dir, def).await)?;
        results.push(serde_json::json!({ "collection": def.name, "rows": rows }));
    }
    Ok(Json(serde_json::json!({ "results": results })))
}

async fn settings_export(
    State(pool): State<SqlitePool>,
    Json(action): Json<SettingsAction>,
) -> ApiResult<Json<serde_json::Value>> {
    let dir = overlay::data_dir();
    let mode = action.mode.as_deref().unwrap_or("overlay");
    if !["overlay", "seed"].contains(&mode) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "mode must be overlay|seed".into()));
    }
    let mut results = Vec::new();
    for def in selected_collections(&action)? {
        results.push(internal(overlay::export(&pool, &dir, def, mode).await)?);
    }
    Ok(Json(serde_json::json!({ "results": results })))
}

fn validate(input: &LogInput) -> ApiResult<()> {
    if input.heard_at.trim().is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "heard_at is required (RFC 3339, e.g. 2026-12-18T01:30:00Z)".into(),
        ));
    }
    if !(input.freq_hz > 0.0) || !input.freq_hz.is_finite() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "freq_hz must be a positive number".into(),
        ));
    }
    validate_coordinates(input.latitude, input.longitude)
}

const LOG_COLUMNS: &str =
    "id, heard_at, freq_hz, mode, station, rst, receiver, antenna, notes, latitude, longitude";

async fn list_log(
    State(pool): State<SqlitePool>,
    Query(query): Query<LogQuery>,
) -> ApiResult<Json<Vec<LogEntry>>> {
    // Fetch newest first, filter in Rust: the logbook is personal-scale
    // (thousands of rows at most) and this keeps the SQL trivially
    // portable to PostgreSQL later.
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries ORDER BY heard_at DESC, id DESC"
    ))
    .fetch_all(&pool)
    .await?;
    Ok(Json(filter_log(rows, &query)))
}

fn filter_log(rows: Vec<LogEntry>, query: &LogQuery) -> Vec<LogEntry> {
    let q = query.q.as_deref().unwrap_or("").trim().to_lowercase();
    let mode = query.mode.as_deref().unwrap_or("").trim().to_lowercase();
    rows.into_iter()
        .filter(|e| {
            (q.is_empty()
                || e.station.to_lowercase().contains(&q)
                || e.notes.to_lowercase().contains(&q)
                || e.receiver.to_lowercase().contains(&q)
                || e.antenna.to_lowercase().contains(&q)
                || e.mode.to_lowercase().contains(&q))
                && (mode.is_empty() || e.mode.to_lowercase() == mode)
                && query.freq_min.is_none_or(|min| e.freq_hz >= min)
                && query.freq_max.is_none_or(|max| e.freq_hz <= max)
        })
        .collect()
}

async fn get_log(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
) -> ApiResult<Json<LogEntry>> {
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = ?"
    ))
    .bind(id)
    .fetch_one(&pool)
    .await?;
    Ok(Json(row))
}

async fn create_log(
    State(pool): State<SqlitePool>,
    Json(input): Json<LogInput>,
) -> ApiResult<(StatusCode, Json<LogEntry>)> {
    validate(&input)?;
    let id = sqlx::query(
        "INSERT INTO log_entries (heard_at, freq_hz, mode, station, rst, receiver, antenna, notes, latitude, longitude) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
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
    .execute(&pool)
    .await?
    .last_insert_rowid();
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = ?"
    ))
    .bind(id)
    .fetch_one(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(row)))
}

async fn update_log(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    Json(input): Json<LogInput>,
) -> ApiResult<Json<LogEntry>> {
    validate(&input)?;
    let result = sqlx::query(
        "UPDATE log_entries SET heard_at = ?, freq_hz = ?, mode = ?, station = ?, rst = ?, \
         receiver = ?, antenna = ?, notes = ?, latitude = ?, longitude = ? WHERE id = ?",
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
    .execute(&pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "log entry not found".into()));
    }
    get_log(State(pool), Path(id)).await
}

async fn delete_log(State(pool): State<SqlitePool>, Path(id): Path<i64>) -> ApiResult<StatusCode> {
    let result = sqlx::query("DELETE FROM log_entries WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "log entry not found".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn export_csv(State(pool): State<SqlitePool>) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries ORDER BY heard_at ASC, id ASC"
    ))
    .fetch_all(&pool)
    .await?;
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

async fn export_adif(State(pool): State<SqlitePool>) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries ORDER BY heard_at ASC, id ASC"
    ))
    .fetch_all(&pool)
    .await?;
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

// ---------- export formats ----------

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn log_to_csv(rows: &[LogEntry]) -> String {
    let mut out = String::from("id,heard_at,freq_hz,freq_mhz,mode,station,rst,receiver,antenna,notes,latitude,longitude\n");
    for e in rows {
        out.push_str(&format!(
            "{},{},{:.0},{:.6},{},{},{},{},{},{},{},{}\n",
            e.id,
            csv_field(&e.heard_at),
            e.freq_hz,
            e.freq_hz / 1e6,
            csv_field(&e.mode),
            csv_field(&e.station),
            csv_field(&e.rst),
            csv_field(&e.receiver),
            csv_field(&e.antenna),
            csv_field(&e.notes),
            e.latitude.map(|v| v.to_string()).unwrap_or_default(),
            e.longitude.map(|v| v.to_string()).unwrap_or_default(),
        ));
    }
    out
}

fn adif_field(name: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!("<{name}:{}>{value} ", value.len())
    }
}

/// Split an RFC 3339 timestamp into ADIF QSO_DATE (YYYYMMDD) and
/// TIME_ON (HHMMSS), as written (no timezone conversion: the logbook
/// stores what the user entered, normally UTC).
fn adif_date_time(heard_at: &str) -> (String, String) {
    let digits: String = heard_at.chars().filter(|c| c.is_ascii_digit()).collect();
    let date = digits.get(0..8).unwrap_or("").to_string();
    let time = digits.get(8..14).unwrap_or("").to_string();
    (date, time)
}

/// Maidenhead locator (6 characters, e.g. FN25ch for Ottawa) from
/// WGS84 coordinates — the grid square ADIF logbooks speak.
fn maidenhead(latitude: f64, longitude: f64) -> String {
    let lon = longitude + 180.0;
    let lat = latitude + 90.0;
    let field_lon = (lon / 20.0) as usize;
    let field_lat = (lat / 10.0) as usize;
    let square_lon = ((lon % 20.0) / 2.0) as usize;
    let square_lat = (lat % 10.0) as usize;
    let sub_lon = ((lon % 2.0) * 12.0) as usize;
    let sub_lat = ((lat % 1.0) * 24.0) as usize;
    let upper = |i: usize| (b'A' + i.min(17) as u8) as char;
    let lower = |i: usize| (b'a' + i.min(23) as u8) as char;
    format!(
        "{}{}{}{}{}{}",
        upper(field_lon),
        upper(field_lat),
        square_lon.min(9),
        square_lat.min(9),
        lower(sub_lon),
        lower(sub_lat)
    )
}

fn log_to_adif(rows: &[LogEntry]) -> String {
    let mut out = String::from(
        "Bandscope logbook export\n<ADIF_VER:5>3.1.0 <PROGRAMID:9>Bandscope <EOH>\n",
    );
    for e in rows {
        let (date, time) = adif_date_time(&e.heard_at);
        let mut comment = e.notes.clone();
        if !e.receiver.is_empty() {
            comment.push_str(&format!(" [rx: {}]", e.receiver));
        }
        if !e.antenna.is_empty() {
            comment.push_str(&format!(" [ant: {}]", e.antenna));
        }
        out.push_str(&adif_field("CALL", &e.station));
        out.push_str(&adif_field("QSO_DATE", &date));
        out.push_str(&adif_field("TIME_ON", &time));
        out.push_str(&adif_field("FREQ", &format!("{:.6}", e.freq_hz / 1e6)));
        out.push_str(&adif_field("MODE", &e.mode.to_uppercase()));
        out.push_str(&adif_field("RST_RCVD", &e.rst));
        if let (Some(lat), Some(lon)) = (e.latitude, e.longitude) {
            out.push_str(&adif_field("GRIDSQUARE", &maidenhead(lat, lon)));
        }
        out.push_str(&adif_field("COMMENT", comment.trim()));
        out.push_str("<EOR>\n");
    }
    out
}

// ---------- CLI + main ----------

async fn connect() -> anyhow::Result<SqlitePool> {
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "sqlite://bandscope.db?mode=rwc".to_string());
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

fn print_diff(name: &str, diff: &overlay::Diff) {
    println!(
        "{name}: {} added, {} updated, {} removed, {} unchanged",
        diff.added.len(),
        diff.updated.len(),
        diff.removed.len(),
        diff.unchanged
    );
    for key in &diff.added { println!("  + {key}"); }
    for key in &diff.updated { println!("  ~ {key}"); }
    for key in &diff.removed { println!("  - {key}"); }
}

/// Hand-rolled parsing, matching the existing style: four verbs, no
/// nested flags worth a dependency. (Periodic Lab may choose clap;
/// Bandscope's surface is small enough to stay explicit.)
async fn run_cli(args: &[String]) -> anyhow::Result<i32> {
    let pool = connect().await?;
    let dir = overlay::data_dir();
    let only = args.iter().find_map(|a| a.strip_prefix("--only="));
    let defs: Vec<&overlay::CollectionDef> = match only {
        Some(name) => vec![overlay::collection(name)
            .ok_or_else(|| anyhow::anyhow!("unknown collection '{name}'"))?],
        None => overlay::COLLECTIONS.iter().collect(),
    };
    match args[0].as_str() {
        "seed" => {
            // Explicit reload: seed + overlay files into the DB.
            for def in defs {
                let diff = overlay::reload(&pool, &dir, def).await?;
                print_diff(def.name, &diff);
            }
            Ok(0)
        }
        "check" => {
            let mut changed = 0;
            for def in defs {
                let diff = overlay::check_diff(&pool, &dir, def).await?;
                changed += diff.changed();
                print_diff(def.name, &diff);
            }
            Ok(if changed == 0 { 0 } else { 1 })
        }
        "export" => {
            let mode = if args.iter().any(|a| a == "--seed") { "seed" } else { "overlay" };
            for def in defs {
                let r = overlay::export(&pool, &dir, def, mode).await?;
                println!("{}: wrote {} rows to {}", r.collection, r.rows_written, r.path);
            }
            Ok(0)
        }
        "apply-overlay" => {
            for def in defs {
                let r = overlay::apply_overlay(&pool, &dir, def).await?;
                println!(
                    "{}: flattened overlay into {} ({} rows); overlay file removed",
                    r.collection, r.path, r.rows_written
                );
            }
            Ok(0)
        }
        "help" | "--help" | "-h" => {
            println!("usage: bandscope [seed|check|export [--overlay|--seed]|apply-overlay] [--only=<collection>]");
            println!("       bandscope            serve the API");
            Ok(0)
        }
        other => anyhow::bail!("unknown command '{other}' (try: seed, check, export, apply-overlay, help)"),
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(run_cli(&args).await?);
    }
    let bind_addr: SocketAddr = std::env::var("BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:3000".to_string())
        .parse()?;
    let pool = connect().await?;
    // First run only: empty tables load seed + overlay. After that the
    // DB is the working store; reload/export are explicit Settings/CLI
    // actions, never a startup side effect.
    let loaded = overlay::seed_if_empty(&pool, &overlay::data_dir()).await?;
    if loaded.is_empty() {
        println!("existing database; seed data not reloaded (use Settings or `bandscope seed`)");
    } else {
        println!("first run: loaded {}", loaded.join(", "));
    }

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/allocations", get(list_allocations))
        .route("/api/receivers", get(list_receivers))
        .route("/api/shortwave-bands", get(list_shortwave_bands))
        .route("/api/modes", get(list_modes))
        .route("/api/references", get(list_references))
        .route("/api/countries", get(list_countries))
        .route("/api/notable", get(list_notable).post(create_notable))
        .route(
            "/api/notable/{slug}",
            put(update_notable).delete(delete_notable),
        )
        .route("/api/notable/{slug}/restore", post(restore_notable))
        .route("/api/settings/collections", get(settings_collections))
        .route("/api/settings/reload", post(settings_reload))
        .route("/api/settings/reset", post(settings_reset))
        .route("/api/settings/export", post(settings_export))
        .route("/api/log", get(list_log).post(create_log))
        .route("/api/log/export.csv", get(export_csv))
        .route("/api/log/export.adi", get(export_adif))
        .route(
            "/api/log/{id}",
            get(get_log).put(update_log).delete(delete_log),
        )
        .layer(CorsLayer::permissive())
        .with_state(pool);

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    println!("bandscope api listening on http://{bind_addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

// ---------- tests ----------

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> LogEntry {
        LogEntry {
            id: 1,
            heard_at: "2026-12-18T01:30:45Z".into(),
            freq_hz: 7_074_000.0,
            mode: "FT8".into(),
            station: "VE3ABC".into(),
            rst: "-12".into(),
            receiver: "RTL-SDR Blog V4".into(),
            antenna: "long wire".into(),
            notes: "calling CQ, \"loud\"".into(),
            latitude: Some(45.295),
            longitude: Some(-75.758),
        }
    }

    #[test]
    fn csv_escapes_and_formats() {
        let csv = log_to_csv(&[entry()]);
        assert!(csv.starts_with("id,heard_at,"));
        assert!(csv.contains("7074000,7.074000,FT8,VE3ABC"));
        assert!(csv.contains("\"calling CQ, \"\"loud\"\"\",45.295,-75.758"));
    }

    #[test]
    fn coordinate_validation_and_maidenhead() {
        assert!(validate_coordinates(None, None).is_ok());
        assert!(validate_coordinates(Some(45.295), Some(-75.758)).is_ok());
        assert!(validate_coordinates(Some(45.295), None).is_err());
        assert!(validate_coordinates(Some(91.0), Some(0.0)).is_err());
        assert!(validate_coordinates(Some(0.0), Some(-181.0)).is_err());
        assert_eq!(maidenhead(45.295, -75.758), "FN25ch"); // Ottawa (CHU)
        assert_eq!(maidenhead(40.68, -105.04), "DN70lq"); // Fort Collins (WWV)
        assert_eq!(maidenhead(-33.87, 151.21), "QF56od"); // Sydney
    }

    #[test]
    fn adif_fields() {
        let adi = log_to_adif(&[entry()]);
        assert!(adi.contains("<EOH>"));
        assert!(adi.contains("<CALL:6>VE3ABC"));
        assert!(adi.contains("<QSO_DATE:8>20261218"));
        assert!(adi.contains("<TIME_ON:6>013045"));
        assert!(adi.contains("<FREQ:8>7.074000"));
        assert!(adi.contains("<MODE:3>FT8"));
        assert!(adi.contains("<GRIDSQUARE:6>FN25ch"));
        assert!(adi.contains("<EOR>"));
    }

    #[test]
    fn bundled_data_parses_and_is_sane() {
        let alloc_def = overlay::collection("allocations").unwrap();
        let allocations = overlay::parse_csv(alloc_def.embedded, alloc_def).unwrap();
        assert!(allocations.len() >= 60);
        for a in &allocations {
            let lo: f64 = a["freq_low_hz"].parse().unwrap();
            let hi: f64 = a["freq_high_hz"].parse().unwrap();
            assert!(lo > 0.0 && hi > lo, "{}", a["name"]);
            assert!(
                ["amateur", "broadcast", "aviation_marine", "time_space", "utility"]
                    .contains(&a["lane"].as_str()),
                "{}",
                a["name"]
            );
        }
        let recv_def = overlay::collection("receivers").unwrap();
        let receivers = overlay::parse_csv(recv_def.embedded, recv_def).unwrap();
        assert!(!receivers.is_empty());
        for r in &receivers {
            let ranges: Vec<ReceiverRange> = serde_json::from_str(&r["ranges_json"]).unwrap();
            assert!(!ranges.is_empty(), "{}", r["name"]);
        }
    }

    #[test]
    fn guide_data_parses_and_is_sane() {
        let band_def = overlay::collection("shortwave_bands").unwrap();
        let bands = overlay::parse_csv(band_def.embedded, band_def).unwrap();
        assert_eq!(bands.len(), 13); // 120m..11m including 75m
        let alloc_def = overlay::collection("allocations").unwrap();
        let allocations = overlay::parse_csv(alloc_def.embedded, alloc_def).unwrap();
        for b in &bands {
            assert!(!b["note"].is_empty(), "{}", b["name"]);
            let alloc = allocations
                .iter()
                .find(|a| {
                    a["lane"] == "broadcast"
                        && a["freq_low_hz"] == b["freq_low_hz"]
                        && a["freq_high_hz"] == b["freq_high_hz"]
                })
                .unwrap_or_else(|| panic!("no matching broadcast allocation for {}", b["name"]));
            assert!(
                alloc["name"].starts_with(&b["name"].replace('m', " m")),
                "{} vs {}",
                b["name"],
                alloc["name"]
            );
        }
        let notable_def = overlay::collection("notable").unwrap();
        let notable = overlay::parse_csv(notable_def.embedded, notable_def).unwrap();
        assert!(notable.len() >= 24);
        for n in &notable {
            assert!(n["freq_hz"].parse::<f64>().unwrap() > 0.0, "{}", n["slug"]);
            assert!(
                ["amateur", "time_space", "aviation_marine", "utility"]
                    .contains(&n["category"].as_str()),
                "{}",
                n["slug"]
            );
            assert!(!n["description"].is_empty(), "{}", n["slug"]);
            match (n["latitude"].parse::<f64>(), n["longitude"].parse::<f64>()) {
                (Ok(lat), Ok(lon)) => {
                    assert!((-90.0..=90.0).contains(&lat), "{}", n["slug"]);
                    assert!((-180.0..=180.0).contains(&lon), "{}", n["slug"]);
                }
                (Err(_), Err(_)) => assert!(n["latitude"].is_empty() && n["longitude"].is_empty(), "{}", n["slug"]),
                _ => panic!("half a coordinate for {}", n["slug"]),
            }
        }
        let pinned = notable.iter().filter(|n| !n["latitude"].is_empty()).count();
        assert_eq!(pinned, 10, "seed transmitter pins");
    }

    #[tokio::test]
    async fn overlay_lifecycle_first_run_export_reload_apply() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let dir = std::env::temp_dir().join(format!("bandscope-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Seed files on disk (copies of embedded) so export/apply write here.
        for def in overlay::COLLECTIONS {
            std::fs::write(dir.join(def.file), def.embedded).unwrap();
        }
        let notable = overlay::collection("notable").unwrap();

        // First run loads everything.
        let loaded = overlay::seed_if_empty(&pool, &dir).await.unwrap();
        assert_eq!(loaded.len(), 7);
        let rows = overlay::read_db_rows(&pool, notable).await.unwrap();
        assert_eq!(rows.len(), 34);

        // Edit a seed row in the DB (copy-on-write: source=user) and
        // tombstone another; startup seeding must NOT reload/clobber.
        sqlx::query("UPDATE notable_frequencies SET name = 'CHU edited', source = 'user' WHERE slug = 'chu-time-signal-7850000'")
            .execute(&pool).await.unwrap();
        sqlx::query("UPDATE notable_frequencies SET deleted = 1, source = 'user' WHERE slug = 'wwvb-atomic-time-standard-60000'")
            .execute(&pool).await.unwrap();
        assert!(overlay::seed_if_empty(&pool, &dir).await.unwrap().is_empty());
        let status = overlay::status(&pool, &dir, notable).await.unwrap();
        assert!(status.dirty);
        assert_eq!(status.differing_rows, 2);
        assert_eq!(status.tombstoned, 1);

        // Export overlay: exactly the edited row + tombstone.
        let r = overlay::export(&pool, &dir, notable, "overlay").await.unwrap();
        assert_eq!(r.rows_written, 2);
        let overlay_text = std::fs::read_to_string(dir.join("notable-user.csv")).unwrap();
        assert!(overlay_text.contains("CHU edited"));
        assert!(overlay_text.contains("_deleted"));
        assert!(!overlay::status(&pool, &dir, notable).await.unwrap().dirty);

        // Reset to seed, then reload: overlay reapplies edit+tombstone.
        overlay::reset(&pool, &dir, notable).await.unwrap();
        let rows = overlay::read_db_rows(&pool, notable).await.unwrap();
        assert!(rows.iter().all(|r| r["_deleted"] == "0"));
        let diff = overlay::reload(&pool, &dir, notable).await.unwrap();
        assert_eq!(diff.changed(), 2);
        let rows = overlay::read_db_rows(&pool, notable).await.unwrap();
        assert!(rows.iter().any(|r| r["name"] == "CHU edited"));
        assert!(rows.iter().any(|r| r["slug"] == "wwvb-atomic-time-standard-60000" && r["_deleted"] == "1"));

        // Apply-overlay flattens: seed file gains edit, loses WWVB,
        // overlay file gone, DB all seed-origin.
        let r = overlay::apply_overlay(&pool, &dir, notable).await.unwrap();
        assert_eq!(r.rows_written, 33);
        assert!(!dir.join("notable-user.csv").exists());
        let seed_text = std::fs::read_to_string(dir.join("notable.csv")).unwrap();
        assert!(seed_text.contains("CHU edited"));
        assert!(!seed_text.contains("wwvb-atomic-time-standard-60000"));
        let rows = overlay::read_db_rows(&pool, notable).await.unwrap();
        assert_eq!(rows.len(), 33);
        assert!(rows.iter().all(|r| r["_source"] == "seed" && r["_deleted"] == "0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modes_and_references_seed_sane() {
        let mode_def = overlay::collection("modes").unwrap();
        let modes = overlay::parse_csv(mode_def.embedded, mode_def).unwrap();
        assert!(modes.len() >= 20);
        for m in &modes {
            assert!(["voice", "cw", "digital", "data"].contains(&m["category"].as_str()), "{}", m["slug"]);
            assert!(!m["description"].is_empty() && !m["demodulator"].is_empty(), "{}", m["slug"]);
        }
        assert!(modes.iter().any(|m| m["slug"] == "ft8"));
        let ref_def = overlay::collection("references").unwrap();
        let refs = overlay::parse_csv(ref_def.embedded, ref_def).unwrap();
        assert_eq!(refs.len(), 4);
        assert!(refs.iter().all(|r| r["url"].starts_with("https://")));
        let country_def = overlay::collection("countries").unwrap();
        let countries = overlay::parse_csv(country_def.embedded, country_def).unwrap();
        assert_eq!(countries.len(), 12);
        for c in &countries {
            assert_eq!(c["code"].len(), 2, "{}", c["code"]);
            assert!(["1", "2", "3"].contains(&c["region"].as_str()), "{}", c["code"]);
            assert!(!c["regulator"].is_empty() && !c["notes"].is_empty(), "{}", c["code"]);
            assert!(c["reference_url"].is_empty() || c["reference_url"].starts_with("https://"));
        }
        let ca = countries.iter().find(|c| c["code"] == "CA").unwrap();
        assert_eq!(ca["region"], "2");
    }

    #[test]
    fn retired_date_validation_and_chu_seed() {
        assert!(valid_iso_date("2026-06-22"));
        assert!(valid_iso_date("2024-02-29"));
        assert!(!valid_iso_date("2026-02-29"));
        assert!(!valid_iso_date("2026-13-01"));
        assert!(!valid_iso_date("22-06-2026"));
        assert!(!valid_iso_date("2026-6-22"));
        let def = overlay::collection("notable").unwrap();
        let rows = overlay::parse_csv(def.embedded, def).unwrap();
        let chu: Vec<_> = rows.iter().filter(|r| r["slug"].starts_with("chu-")).collect();
        assert_eq!(chu.len(), 3);
        assert!(chu.iter().all(|r| r["retired_as_of"] == "2026-06-22"));
        assert_eq!(rows.iter().filter(|r| !r["retired_as_of"].is_empty()).count(), 3);
    }

    #[test]
    fn filter_matches() {
        let query = LogQuery {
            q: Some("ve3".into()),
            mode: Some("ft8".into()),
            freq_min: Some(7_000_000.0),
            freq_max: Some(7_300_000.0),
        };
        assert_eq!(filter_log(vec![entry()], &query).len(), 1);
        let query = LogQuery {
            q: None,
            mode: Some("CW".into()),
            freq_min: None,
            freq_max: None,
        };
        assert_eq!(filter_log(vec![entry()], &query).len(), 0);
    }
}
