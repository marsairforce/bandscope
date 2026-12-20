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
use db::Pool;
use sqlx::FromRow;
use std::net::SocketAddr;
use tower_http::cors::CorsLayer;

mod auth;
mod backend;
mod db;
mod clubs;
mod logbook_api;
mod notifications;
mod overlay;
mod propagation;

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
    /// Rule-of-thumb character: poor | fair | good | excellent.
    day_rating: String,
    night_rating: String,
    propagation_note: String,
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
    category: String,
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

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct GlossaryTerm {
    id: i64,
    slug: String,
    term: String,
    category: String,
    definition: String,
    /// Semicolon-separated slugs of related terms.
    see_also: String,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Deserialize)]
struct GlossaryInput {
    #[serde(default)]
    slug: Option<String>,
    term: String,
    #[serde(default = "default_glossary_category")]
    category: String,
    #[serde(default)]
    definition: String,
    #[serde(default)]
    see_also: String,
}

fn default_glossary_category() -> String {
    "radio-basics".to_string()
}

const GLOSSARY_CATEGORIES: &[&str] = &[
    "radio-basics",
    "modes-signals",
    "antennas-propagation",
    "digital-software",
    "geography",
];

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct CodeEntry {
    id: i64,
    slug: String,
    /// phonetic | morse | qcode | numeric | tencode
    kind: String,
    code: String,
    meaning: String,
    detail: String,
    sort_order: i64,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Deserialize)]
struct CodeInput {
    #[serde(default)]
    slug: Option<String>,
    kind: String,
    code: String,
    #[serde(default)]
    meaning: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    sort_order: i64,
}

const CODE_KINDS: &[&str] = &["phonetic", "morse", "qcode", "numeric", "tencode"];

#[derive(Debug, Deserialize)]
struct ReferenceInput {
    #[serde(default)]
    slug: Option<String>,
    title: String,
    #[serde(default)]
    publisher: String,
    url: String,
    #[serde(default)]
    authority: String,
    #[serde(default)]
    last_checked: String,
    #[serde(default = "default_reference_category")]
    category: String,
}

fn default_reference_category() -> String {
    "regulators".to_string()
}

const REFERENCE_CATEGORIES: &[&str] =
    &["callsign", "regulators", "propagation", "listening", "software"];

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
pub(crate) struct LogEntry {
    pub(crate) id: i64,
    pub(crate) heard_at: String,
    pub(crate) freq_hz: f64,
    pub(crate) mode: String,
    pub(crate) station: String,
    pub(crate) rst: String,
    pub(crate) receiver: String,
    pub(crate) antenna: String,
    pub(crate) notes: String,
    /// Where the station is (or where it was heard), WGS84, optional.
    pub(crate) latitude: Option<f64>,
    pub(crate) longitude: Option<f64>,
    /// Phase B: None = personal entry, Some = club logbook entry.
    pub(crate) club_id: Option<i64>,
    /// Who logged it (== owner_sub; kept explicit for club logs,
    /// where the author is the interesting fact).
    pub(crate) author_sub: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LogInput {
    pub(crate) heard_at: String,
    pub(crate) freq_hz: f64,
    #[serde(default)]
    pub(crate) mode: String,
    #[serde(default)]
    pub(crate) station: String,
    #[serde(default)]
    pub(crate) rst: String,
    #[serde(default)]
    pub(crate) receiver: String,
    #[serde(default)]
    pub(crate) antenna: String,
    #[serde(default)]
    pub(crate) notes: String,
    #[serde(default)]
    pub(crate) latitude: Option<f64>,
    #[serde(default)]
    pub(crate) longitude: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct LogQuery {
    q: Option<String>,
    mode: Option<String>,
    freq_min: Option<f64>,
    freq_max: Option<f64>,
}

// ---------- errors ----------

pub(crate) struct ApiError(pub(crate) StatusCode, pub(crate) String);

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

pub(crate) type ApiResult<T> = Result<T, ApiError>;

// ---------- handlers ----------

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "service": "bandscope" }))
}

async fn list_allocations(State(pool): State<Pool>) -> ApiResult<Json<Vec<Allocation>>> {
    let rows = sqlx::query_as::<_, Allocation>(
        "SELECT id, name, lane, freq_low_hz, freq_high_hz, modes, description, region, source, deleted \
         FROM allocations WHERE deleted = 0 ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_receivers(State(pool): State<Pool>) -> ApiResult<Json<Vec<Receiver>>> {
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
    State(pool): State<Pool>,
) -> ApiResult<Json<Vec<ShortwaveBand>>> {
    let rows = sqlx::query_as::<_, ShortwaveBand>(
        "SELECT id, name, freq_low_hz, freq_high_hz, mode, note, day_rating, night_rating, \
         propagation_note, source, deleted FROM shortwave_bands WHERE deleted = 0 ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn propagation_report() -> Json<propagation::PropagationReport> {
    Json(propagation::report(&overlay::data_dir()).await)
}

#[derive(Debug, Deserialize)]
struct SolarQuery {
    latitude: f64,
    longitude: f64,
    at_unix: Option<i64>,
}

async fn propagation_solar(
    Query(query): Query<SolarQuery>,
) -> ApiResult<Json<propagation::SolarState>> {
    validate_coordinates(Some(query.latitude), Some(query.longitude))?;
    let at = query.at_unix.unwrap_or_else(overlay::now_unix);
    Ok(Json(propagation::solar_state(
        at,
        query.latitude,
        query.longitude,
    )))
}

async fn list_modes(State(pool): State<Pool>) -> ApiResult<Json<Vec<Mode>>> {
    let rows = sqlx::query_as::<_, Mode>(
        "SELECT id, slug, name, abbreviation, category, bandwidth, where_used, description, \
         demodulator, notes, source, locked, deleted FROM modes WHERE deleted = 0 \
         ORDER BY category, abbreviation",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

const REFERENCE_COLUMNS: &str = "id, slug, title, publisher, url, authority, last_checked, \
    category, source, locked, deleted";

async fn list_references(
    State(pool): State<Pool>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<ExternalReference>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, ExternalReference>(&format!(
        "SELECT {REFERENCE_COLUMNS} FROM external_references \
         WHERE ($1 = 1 OR deleted = 0) ORDER BY category, title"
    ))
    .bind(if include_deleted { 1_i64 } else { 0 })
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

fn validate_reference(input: &ReferenceInput) -> ApiResult<()> {
    if input.title.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "title is required".into()));
    }
    if !input.url.starts_with("https://") && !input.url.starts_with("http://") {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "url must start with https:// (or http://)".into(),
        ));
    }
    if !REFERENCE_CATEGORIES.contains(&input.category.as_str()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!(
                "category must be one of: {}",
                REFERENCE_CATEGORIES.join(", ")
            ),
        ));
    }
    Ok(())
}

async fn get_reference(pool: &Pool, slug: &str) -> ApiResult<ExternalReference> {
    Ok(sqlx::query_as::<_, ExternalReference>(&format!(
        "SELECT {REFERENCE_COLUMNS} FROM external_references WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

async fn create_reference(
    State(pool): State<Pool>,
    Json(input): Json<ReferenceInput>,
) -> ApiResult<(StatusCode, Json<ExternalReference>)> {
    validate_reference(&input)?;
    let slug = input
        .slug
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| glossary_slug(&input.title));
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM external_references WHERE slug = $1")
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
        "INSERT INTO external_references \
         (slug, title, publisher, url, authority, last_checked, category, source, locked, deleted) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'user', 0, 0)",
    )
    .bind(&slug)
    .bind(&input.title)
    .bind(&input.publisher)
    .bind(&input.url)
    .bind(&input.authority)
    .bind(&input.last_checked)
    .bind(&input.category)
    .execute(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(get_reference(&pool, &slug).await?)))
}

async fn update_reference(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
    Json(input): Json<ReferenceInput>,
) -> ApiResult<Json<ExternalReference>> {
    validate_reference(&input)?;
    let result = sqlx::query(
        "UPDATE external_references SET title = $1, publisher = $2, url = $3, authority = $4, \
           last_checked = $5, category = $6, source = 'user', deleted = 0 WHERE slug = $7",
    )
    .bind(&input.title)
    .bind(&input.publisher)
    .bind(&input.url)
    .bind(&input.authority)
    .bind(&input.last_checked)
    .bind(&input.category)
    .bind(&slug)
    .execute(&pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "reference not found".into()));
    }
    Ok(Json(get_reference(&pool, &slug).await?))
}

async fn delete_reference(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let row = get_reference(&pool, &slug).await?;
    if row.deleted != 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let def = overlay::collection("references").unwrap();
    let seed = overlay::read_seed_rows(&overlay::data_dir(), def)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if seed.iter().any(|r| r.get("slug").map(|s| s.as_str()) == Some(slug.as_str())) {
        sqlx::query("UPDATE external_references SET deleted = 1, source = 'user' WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    } else {
        sqlx::query("DELETE FROM external_references WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_reference(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<Json<ExternalReference>> {
    let result =
        sqlx::query("UPDATE external_references SET deleted = 0, source = 'user' WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "reference not found".into()));
    }
    Ok(Json(get_reference(&pool, &slug).await?))
}

async fn list_countries(State(pool): State<Pool>) -> ApiResult<Json<Vec<Country>>> {
    let rows = sqlx::query_as::<_, Country>(
        "SELECT id, code, name, region, regulator, reference_url, notes, source, locked, deleted \
         FROM countries WHERE deleted = 0 ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

const GLOSSARY_COLUMNS: &str =
    "id, slug, term, category, definition, see_also, source, locked, deleted";

async fn list_glossary(
    State(pool): State<Pool>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<GlossaryTerm>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, GlossaryTerm>(&format!(
        "SELECT {GLOSSARY_COLUMNS} FROM glossary \
         WHERE ($1 = 1 OR deleted = 0) ORDER BY lower(term)"
    ))
    .bind(if include_deleted { 1_i64 } else { 0 })
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

fn glossary_slug(term: &str) -> String {
    let mut slug = String::new();
    for c in term.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() { "term".to_string() } else { slug }
}

fn validate_glossary(input: &GlossaryInput) -> ApiResult<()> {
    if input.term.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "term is required".into()));
    }
    if input.definition.trim().is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "definition is required".into(),
        ));
    }
    if !GLOSSARY_CATEGORIES.contains(&input.category.as_str()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!(
                "category must be one of: {}",
                GLOSSARY_CATEGORIES.join(", ")
            ),
        ));
    }
    Ok(())
}

async fn get_glossary(pool: &Pool, slug: &str) -> ApiResult<GlossaryTerm> {
    Ok(sqlx::query_as::<_, GlossaryTerm>(&format!(
        "SELECT {GLOSSARY_COLUMNS} FROM glossary WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

async fn create_glossary(
    State(pool): State<Pool>,
    Json(input): Json<GlossaryInput>,
) -> ApiResult<(StatusCode, Json<GlossaryTerm>)> {
    validate_glossary(&input)?;
    let slug = input
        .slug
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| glossary_slug(&input.term));
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM glossary WHERE slug = $1")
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
        "INSERT INTO glossary (slug, term, category, definition, see_also, source, locked, deleted) \
         VALUES ($1, $2, $3, $4, $5, 'user', 0, 0)",
    )
    .bind(&slug)
    .bind(&input.term)
    .bind(&input.category)
    .bind(&input.definition)
    .bind(&input.see_also)
    .execute(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(get_glossary(&pool, &slug).await?)))
}

async fn update_glossary(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
    Json(input): Json<GlossaryInput>,
) -> ApiResult<Json<GlossaryTerm>> {
    validate_glossary(&input)?;
    // Slug is identity (deep links point at it): immutable. Editing a
    // seed term flips origin to the user layer, seed row untouched.
    let result = sqlx::query(
        "UPDATE glossary SET term = $1, category = $2, definition = $3, see_also = $4, \
           source = 'user', deleted = 0 WHERE slug = $5",
    )
    .bind(&input.term)
    .bind(&input.category)
    .bind(&input.definition)
    .bind(&input.see_also)
    .bind(&slug)
    .execute(&pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "glossary term not found".into()));
    }
    Ok(Json(get_glossary(&pool, &slug).await?))
}

async fn delete_glossary(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let row = get_glossary(&pool, &slug).await?;
    if row.deleted != 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let def = overlay::collection("glossary").unwrap();
    let seed = overlay::read_seed_rows(&overlay::data_dir(), def)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if seed.iter().any(|r| r.get("slug").map(|s| s.as_str()) == Some(slug.as_str())) {
        sqlx::query("UPDATE glossary SET deleted = 1, source = 'user' WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    } else {
        sqlx::query("DELETE FROM glossary WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_glossary(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<Json<GlossaryTerm>> {
    let result = sqlx::query("UPDATE glossary SET deleted = 0, source = 'user' WHERE slug = $1")
        .bind(&slug)
        .execute(&pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "glossary term not found".into()));
    }
    Ok(Json(get_glossary(&pool, &slug).await?))
}

const CODE_COLUMNS: &str =
    "id, slug, kind, code, meaning, detail, sort_order, source, locked, deleted";

async fn list_codes(
    State(pool): State<Pool>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<CodeEntry>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, CodeEntry>(&format!(
        "SELECT {CODE_COLUMNS} FROM codes \
         WHERE ($1 = 1 OR deleted = 0) ORDER BY kind, sort_order, code"
    ))
    .bind(if include_deleted { 1_i64 } else { 0 })
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

fn validate_code(input: &CodeInput) -> ApiResult<()> {
    if input.code.trim().is_empty() || input.meaning.trim().is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "code and meaning are required".into(),
        ));
    }
    if !CODE_KINDS.contains(&input.kind.as_str()) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("kind must be one of: {}", CODE_KINDS.join(", ")),
        ));
    }
    Ok(())
}

async fn get_code(pool: &Pool, slug: &str) -> ApiResult<CodeEntry> {
    Ok(sqlx::query_as::<_, CodeEntry>(&format!(
        "SELECT {CODE_COLUMNS} FROM codes WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

async fn create_code(
    State(pool): State<Pool>,
    Json(input): Json<CodeInput>,
) -> ApiResult<(StatusCode, Json<CodeEntry>)> {
    validate_code(&input)?;
    let slug = input
        .slug
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| glossary_slug(&format!("{}-{}", input.kind, input.code)));
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM codes WHERE slug = $1")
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
        "INSERT INTO codes (slug, kind, code, meaning, detail, sort_order, source, locked, deleted) \
         VALUES ($1, $2, $3, $4, $5, $6, 'user', 0, 0)",
    )
    .bind(&slug)
    .bind(&input.kind)
    .bind(&input.code)
    .bind(&input.meaning)
    .bind(&input.detail)
    .bind(input.sort_order)
    .execute(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(get_code(&pool, &slug).await?)))
}

async fn update_code(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
    Json(input): Json<CodeInput>,
) -> ApiResult<Json<CodeEntry>> {
    validate_code(&input)?;
    let result = sqlx::query(
        "UPDATE codes SET kind = $1, code = $2, meaning = $3, detail = $4, sort_order = $5, \
           source = 'user', deleted = 0 WHERE slug = $6",
    )
    .bind(&input.kind)
    .bind(&input.code)
    .bind(&input.meaning)
    .bind(&input.detail)
    .bind(input.sort_order)
    .bind(&slug)
    .execute(&pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "code entry not found".into()));
    }
    Ok(Json(get_code(&pool, &slug).await?))
}

async fn delete_code(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let row = get_code(&pool, &slug).await?;
    if row.deleted != 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let def = overlay::collection("codes").unwrap();
    let seed = overlay::read_seed_rows(&overlay::data_dir(), def)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if seed.iter().any(|r| r.get("slug").map(|s| s.as_str()) == Some(slug.as_str())) {
        sqlx::query("UPDATE codes SET deleted = 1, source = 'user' WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    } else {
        sqlx::query("DELETE FROM codes WHERE slug = $1")
            .bind(&slug)
            .execute(&pool)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_code(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<Json<CodeEntry>> {
    let result = sqlx::query("UPDATE codes SET deleted = 0, source = 'user' WHERE slug = $1")
        .bind(&slug)
        .execute(&pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "code entry not found".into()));
    }
    Ok(Json(get_code(&pool, &slug).await?))
}

/// Morse timing, PARIS standard: one unit = 1200 / WPM milliseconds.
/// The frontend player mirrors this; kept here as the tested spec.
#[allow(dead_code)]
fn morse_unit_ms(wpm: f64) -> f64 {
    1200.0 / wpm
}

/// Total units to send `text` given a char -> dit/dah map: dit=1,
/// dah=3, intra-character gap=1, letter gap=3, word gap=7.
#[allow(dead_code)]
fn morse_units(text: &str, map: &std::collections::HashMap<char, &str>) -> Option<u64> {
    let mut total = 0u64;
    let mut first_word = true;
    for word in text.to_uppercase().split_whitespace() {
        if !first_word {
            total += 7;
        }
        first_word = false;
        for (i, ch) in word.chars().enumerate() {
            if i > 0 {
                total += 3;
            }
            let code = map.get(&ch)?;
            for (j, el) in code.chars().enumerate() {
                if j > 0 {
                    total += 1;
                }
                total += if el == '-' { 3 } else { 1 };
            }
        }
    }
    Some(total)
}

const NOTABLE_COLUMNS: &str = "id, slug, name, freq_hz, mode, category, location, description, \
    schedule, latitude, longitude, retired_as_of, source, locked, deleted";

async fn list_notable(
    State(pool): State<Pool>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<NotableFrequency>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, NotableFrequency>(&format!(
        "SELECT {NOTABLE_COLUMNS} FROM notable_frequencies \
         WHERE ($1 = 1 OR deleted = 0) ORDER BY freq_hz"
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
pub(crate) fn valid_iso_date(s: &str) -> bool {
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

async fn get_notable(pool: &Pool, slug: &str) -> ApiResult<NotableFrequency> {
    Ok(sqlx::query_as::<_, NotableFrequency>(&format!(
        "SELECT {NOTABLE_COLUMNS} FROM notable_frequencies WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

async fn create_notable(
    State(pool): State<Pool>,
    Json(input): Json<NotableInput>,
) -> ApiResult<(StatusCode, Json<NotableFrequency>)> {
    validate_notable(&input)?;
    let slug = input
        .slug
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slugify(&input.name, input.freq_hz));
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM notable_frequencies WHERE slug = $1")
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
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'user', 0, 0)",
    )
    .bind(&slug).bind(&input.name).bind(input.freq_hz).bind(&input.mode)
    .bind(&input.category).bind(&input.location).bind(&input.description).bind(&input.schedule)
    .bind(input.latitude).bind(input.longitude).bind(&input.retired_as_of)
    .execute(&pool).await?;
    Ok((StatusCode::CREATED, Json(get_notable(&pool, &slug).await?)))
}

async fn update_notable(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
    Json(input): Json<NotableInput>,
) -> ApiResult<Json<NotableFrequency>> {
    validate_notable(&input)?;
    // Slug is identity: immutable. Editing flips origin to the user
    // layer (copy-on-write) and un-tombstones.
    let result = sqlx::query(
        "UPDATE notable_frequencies SET name = $1, freq_hz = $2, mode = $3, category = $4, \
           location = $5, description = $6, schedule = $7, latitude = $8, longitude = $9, retired_as_of = $10, \
           source = 'user', deleted = 0 WHERE slug = $11",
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
    State(pool): State<Pool>,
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
        sqlx::query("UPDATE notable_frequencies SET deleted = 1, source = 'user' WHERE slug = $1")
            .bind(&slug).execute(&pool).await?;
    } else {
        sqlx::query("DELETE FROM notable_frequencies WHERE slug = $1")
            .bind(&slug).execute(&pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_notable(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<Json<NotableFrequency>> {
    let result = sqlx::query(
        "UPDATE notable_frequencies SET deleted = 0, source = 'user' WHERE slug = $1",
    )
    .bind(&slug).execute(&pool).await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "notable frequency not found".into()));
    }
    Ok(Json(get_notable(&pool, &slug).await?))
}


// ---------- home location + repeaters ----------
//
// Repeaters are user-layer only: directory data (RepeaterBook) may
// not be bundled or redistributed, so the seed CSV is header-only and
// rows arrive by CRUD, CSV/CHIRP import, or `fetch repeaters` with
// the user's own token into the gitignored overlay. Coordinates are
// kept for distance/bearing from home; repeaters deliberately get no
// map pins (VHF is local scale; the world map would just clutter).

/// A home location, personal or instance-default. `source` says
/// which layer answered ("personal" | "default") so the UI can
/// label an inherited fallback honestly instead of pretending the
/// viewer set it. `is_public` is only meaningful on the default:
/// an admin opt-in to show that reference point to anonymous
/// visitors (guide solar, regions pin). Personal homes are never
/// public.
#[derive(Debug, Clone, Serialize)]
struct HomeLocation {
    label: String,
    latitude: f64,
    longitude: f64,
    grid: String,
    source: String,
    is_public: bool,
}

#[derive(Debug, Deserialize)]
struct HomeInput {
    #[serde(default)]
    label: String,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    /// Maidenhead locator alternative to lat/lon (centre is used).
    #[serde(default)]
    grid: Option<String>,
    /// Instance-default only: publish as an anonymous reference
    /// point. Ignored for personal homes.
    #[serde(default)]
    is_public: bool,
}

/// Personal home + instance default + the effective answer.
/// Effective = personal when set, else the default, else none.
/// A fresh user therefore inherits the default display without
/// owning a copy of it; clearing the personal home falls back
/// again instead of losing "local" entirely.
#[derive(Debug, Clone, Serialize)]
struct MyHomeState {
    personal: Option<HomeLocation>,
    default: Option<HomeLocation>,
    effective: Option<HomeLocation>,
    source: Option<String>,
}

fn home_from_row(
    label: String,
    latitude: f64,
    longitude: f64,
    source: &str,
    is_public: bool,
) -> HomeLocation {
    HomeLocation {
        grid: maidenhead(latitude, longitude),
        label,
        latitude,
        longitude,
        source: source.to_string(),
        is_public,
    }
}

async fn get_default_home(pool: &Pool) -> ApiResult<Option<HomeLocation>> {
    let row = sqlx::query_as::<_, (String, f64, f64, i64)>(
        "SELECT label, latitude, longitude, public_reference FROM home_location WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(label, latitude, longitude, public)| {
        home_from_row(label, latitude, longitude, "default", public != 0)
    }))
}

async fn get_personal_home(pool: &Pool, sub: &str) -> ApiResult<Option<HomeLocation>> {
    let row = sqlx::query_as::<_, (String, f64, f64)>(
        "SELECT label, latitude, longitude FROM user_home_locations WHERE user_sub = $1",
    )
    .bind(sub)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(label, latitude, longitude)| {
        home_from_row(label, latitude, longitude, "personal", false)
    }))
}

async fn my_home_state(pool: &Pool, user: &auth::CurrentUser) -> ApiResult<MyHomeState> {
    let personal = get_personal_home(pool, &user.sub).await?;
    let default = get_default_home(pool).await?;
    let effective = personal.clone().or_else(|| default.clone());
    let source = effective.as_ref().map(|h| h.source.clone());
    Ok(MyHomeState { personal, default, effective, source })
}

/// The viewer's effective home: personal, else instance default.
/// Anonymous viewers get the default only when an admin marked it
/// a public reference point — an existing private home must not
/// become public merely because it was renamed "default".
async fn effective_home(
    pool: &Pool,
    user: Option<&auth::CurrentUser>,
) -> ApiResult<Option<HomeLocation>> {
    match user {
        Some(user) if user.can_use_personal() => {
            Ok(my_home_state(pool, user).await?.effective)
        }
        _ => Ok(get_default_home(pool).await?.filter(|h| h.is_public)),
    }
}

fn parse_home_input(input: &HomeInput) -> ApiResult<(String, f64, f64)> {
    let grid = input.grid.as_deref().map(str::trim).filter(|g| !g.is_empty());
    let (latitude, longitude) = match (input.latitude, input.longitude, grid) {
        (Some(lat), Some(lon), g) => {
            if let Some(g) = g {
                grid_to_latlon(g).ok_or_else(|| {
                    ApiError(StatusCode::BAD_REQUEST, format!("invalid Maidenhead grid '{g}'"))
                })?;
            }
            validate_coordinates(Some(lat), Some(lon))?;
            (lat, lon)
        }
        (None, None, Some(g)) => grid_to_latlon(g).ok_or_else(|| {
            ApiError(StatusCode::BAD_REQUEST, format!("invalid Maidenhead grid '{g}'"))
        })?,
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "give latitude+longitude, or a Maidenhead grid".into(),
            ));
        }
    };
    Ok((input.label.trim().to_string(), latitude, longitude))
}

/// GET /api/settings/home — the instance default. Personal-layer
/// users may read the fallback they inherit; anonymous visitors
/// (and api-only accounts) see it only when it is a public
/// reference point, otherwise `null` (anonymous) / 403 (api-only).
async fn home_location(
    State(pool): State<Pool>,
    user: Option<axum::Extension<auth::CurrentUser>>,
) -> ApiResult<Json<Option<HomeLocation>>> {
    let default = get_default_home(&pool).await?;
    match user {
        Some(axum::Extension(user)) if user.can_use_personal() => Ok(Json(default)),
        Some(_) => match default {
            Some(h) if h.is_public => Ok(Json(Some(h))),
            _ => Err(ApiError(StatusCode::FORBIDDEN, "insufficient role".into())),
        },
        None => Ok(Json(default.filter(|h| h.is_public))),
    }
}

/// PUT /api/settings/home — admin sets the instance default.
async fn set_home_location(
    State(pool): State<Pool>,
    Json(input): Json<HomeInput>,
) -> ApiResult<Json<HomeLocation>> {
    let (label, latitude, longitude) = parse_home_input(&input)?;
    sqlx::query(
        "INSERT INTO home_location (id, label, latitude, longitude, public_reference) \
         VALUES (1, $1, $2, $3, $4) \
         ON CONFLICT(id) DO UPDATE SET label = excluded.label, \
           latitude = excluded.latitude, longitude = excluded.longitude, \
           public_reference = excluded.public_reference",
    )
    .bind(&label)
    .bind(latitude)
    .bind(longitude)
    .bind(if input.is_public { 1_i64 } else { 0 })
    .execute(&pool)
    .await?;
    Ok(Json(get_default_home(&pool).await?.unwrap()))
}

async fn clear_home_location(State(pool): State<Pool>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM home_location WHERE id = 1")
        .execute(&pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- my home location (personal layer) ----------

async fn my_home(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
) -> ApiResult<Json<MyHomeState>> {
    Ok(Json(my_home_state(&pool, &user).await?))
}

async fn set_my_home(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Json(input): Json<HomeInput>,
) -> ApiResult<Json<MyHomeState>> {
    let (label, latitude, longitude) = parse_home_input(&input)?;
    sqlx::query(
        "INSERT INTO user_home_locations (user_sub, label, latitude, longitude, updated_at) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT(user_sub) DO UPDATE SET label = excluded.label, \
           latitude = excluded.latitude, longitude = excluded.longitude, \
           updated_at = excluded.updated_at",
    )
    .bind(&user.sub)
    .bind(&label)
    .bind(latitude)
    .bind(longitude)
    .bind(overlay::now_unix())
    .execute(&pool)
    .await?;
    Ok(Json(my_home_state(&pool, &user).await?))
}

async fn clear_my_home(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
) -> ApiResult<Json<MyHomeState>> {
    sqlx::query("DELETE FROM user_home_locations WHERE user_sub = $1")
        .bind(&user.sub)
        .execute(&pool)
        .await?;
    // Answer with the new state: effective now falls back to the
    // instance default (or none), which the UI displays as such.
    Ok(Json(my_home_state(&pool, &user).await?))
}

/// Centre of a Maidenhead locator (4 or 6 chars), WGS84 degrees.
pub(crate) fn grid_to_latlon(grid: &str) -> Option<(f64, f64)> {
    let g: Vec<char> = grid.trim().to_ascii_uppercase().chars().collect();
    if g.len() != 4 && g.len() != 6 {
        return None;
    }
    let field = |c: char| ('A'..='R').contains(&c).then_some(c as i32 - 'A' as i32);
    let digit = |c: char| c.to_digit(10).map(|d| d as i32);
    let mut lon = -180.0 + field(g[0])? as f64 * 20.0 + digit(g[2])? as f64 * 2.0;
    let mut lat = -90.0 + field(g[1])? as f64 * 10.0 + digit(g[3])? as f64;
    if g.len() == 6 {
        let sub = |c: char| ('A'..='X').contains(&c).then_some(c as i32 - 'A' as i32);
        lon += sub(g[4])? as f64 * (5.0 / 60.0) + 2.5 / 60.0;
        lat += sub(g[5])? as f64 * (2.5 / 60.0) + 1.25 / 60.0;
    } else {
        lon += 1.0;
        lat += 0.5;
    }
    Some((lat, lon))
}

/// Great-circle distance, km (haversine, mean Earth radius).
fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0088;
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().asin()
}

/// Initial great-circle bearing, degrees clockwise from north.
fn bearing_deg(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dl = (lon2 - lon1).to_radians();
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (y.atan2(x).to_degrees() + 360.0) % 360.0
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct RepeaterRow {
    id: i64,
    slug: String,
    callsign: String,
    output_freq_hz: f64,
    offset_hz: f64,
    tone_hz: Option<f64>,
    mode: String,
    city: String,
    province_state: String,
    country: String,
    latitude: Option<f64>,
    longitude: Option<f64>,
    sponsor: String,
    notes: String,
    retired_as_of: Option<String>,
    source: String,
    locked: i64,
    deleted: i64,
}

#[derive(Debug, Clone, Serialize)]
struct Repeater {
    #[serde(flatten)]
    row: RepeaterRow,
    input_freq_hz: f64,
    distance_km: Option<f64>,
    bearing_deg: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
struct RepeaterInput {
    #[serde(default)]
    slug: Option<String>,
    callsign: String,
    output_freq_hz: f64,
    #[serde(default)]
    offset_hz: f64,
    #[serde(default)]
    tone_hz: Option<f64>,
    #[serde(default = "default_repeater_mode")]
    mode: String,
    #[serde(default)]
    city: String,
    #[serde(default)]
    province_state: String,
    #[serde(default)]
    country: String,
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    sponsor: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    retired_as_of: Option<String>,
}

fn default_repeater_mode() -> String {
    "FM".into()
}

fn validate_repeater(input: &RepeaterInput) -> ApiResult<()> {
    if input.callsign.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "callsign is required".into()));
    }
    if !(input.output_freq_hz > 0.0) || !input.output_freq_hz.is_finite() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "output_freq_hz must be positive".into()));
    }
    if !input.offset_hz.is_finite() || input.output_freq_hz + input.offset_hz <= 0.0 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "offset_hz must keep input frequency positive".into()));
    }
    if let Some(tone) = input.tone_hz {
        if !tone.is_finite() || !(50.0..=300.0).contains(&tone) {
            return Err(ApiError(StatusCode::BAD_REQUEST, "tone_hz must be a CTCSS tone (50-300 Hz) or null".into()));
        }
    }
    if let Some(date) = &input.retired_as_of {
        if !valid_iso_date(date) {
            return Err(ApiError(StatusCode::BAD_REQUEST, "retired_as_of must be yyyy-mm-dd or null".into()));
        }
    }
    validate_coordinates(input.latitude, input.longitude)
}

const REPEATER_COLUMNS: &str = "id, slug, callsign, output_freq_hz, offset_hz, tone_hz, mode, \
    city, province_state, country, latitude, longitude, sponsor, notes, retired_as_of, \
    source, locked, deleted";

fn repeater_slug(input: &RepeaterInput) -> String {
    input
        .slug
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slugify(&input.callsign, input.output_freq_hz))
}

async fn get_repeater_row(pool: &Pool, slug: &str) -> ApiResult<RepeaterRow> {
    Ok(sqlx::query_as::<_, RepeaterRow>(&format!(
        "SELECT {REPEATER_COLUMNS} FROM repeaters WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_one(pool)
    .await?)
}

fn decorate_repeater(row: RepeaterRow, home: &Option<HomeLocation>) -> Repeater {
    let (distance_km, bearing) = match (home, row.latitude, row.longitude) {
        (Some(h), Some(lat), Some(lon)) => (
            Some(haversine_km(h.latitude, h.longitude, lat, lon)),
            Some(bearing_deg(h.latitude, h.longitude, lat, lon)),
        ),
        _ => (None, None),
    };
    Repeater {
        input_freq_hz: row.output_freq_hz + row.offset_hz,
        distance_km,
        bearing_deg: bearing,
        row,
    }
}

async fn list_repeaters(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Query(query): Query<NotableQuery>,
) -> ApiResult<Json<Vec<Repeater>>> {
    let include_deleted = query.include_deleted.unwrap_or(0) != 0;
    let rows = sqlx::query_as::<_, RepeaterRow>(&format!(
        "SELECT {REPEATER_COLUMNS} FROM repeaters WHERE ($1 = 1 OR deleted = 0) \
         ORDER BY output_freq_hz, callsign"
    ))
    .bind(if include_deleted { 1_i64 } else { 0 })
    .fetch_all(&pool)
    .await?;
    let home = effective_home(&pool, Some(&user)).await?;
    let mut out: Vec<Repeater> = rows.into_iter().map(|r| decorate_repeater(r, &home)).collect();
    if home.is_some() {
        // Nearest first; repeaters without coordinates sink to the end.
        out.sort_by(|a, b| match (a.distance_km, b.distance_km) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.row.output_freq_hz.partial_cmp(&b.row.output_freq_hz).unwrap_or(std::cmp::Ordering::Equal),
        });
    }
    Ok(Json(out))
}

/// Insert or replace by slug in the user layer. Returns true if new.
async fn upsert_repeater(pool: &Pool, input: &RepeaterInput) -> ApiResult<bool> {
    validate_repeater(input)?;
    let slug = repeater_slug(input);
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM repeaters WHERE slug = $1")
        .bind(&slug)
        .fetch_optional(pool)
        .await?;
    sqlx::query(
        "INSERT INTO repeaters (slug, callsign, output_freq_hz, offset_hz, tone_hz, mode, city, \
           province_state, country, latitude, longitude, sponsor, notes, retired_as_of, source, locked, deleted) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, 'user', 0, 0) \
         ON CONFLICT(slug) DO UPDATE SET callsign = excluded.callsign, \
           output_freq_hz = excluded.output_freq_hz, offset_hz = excluded.offset_hz, \
           tone_hz = excluded.tone_hz, mode = excluded.mode, city = excluded.city, \
           province_state = excluded.province_state, country = excluded.country, \
           latitude = excluded.latitude, longitude = excluded.longitude, \
           sponsor = excluded.sponsor, notes = excluded.notes, \
           retired_as_of = excluded.retired_as_of, source = 'user', deleted = 0",
    )
    .bind(&slug).bind(input.callsign.trim()).bind(input.output_freq_hz).bind(input.offset_hz)
    .bind(input.tone_hz).bind(if input.mode.trim().is_empty() { "FM" } else { input.mode.trim() })
    .bind(&input.city).bind(&input.province_state).bind(&input.country)
    .bind(input.latitude).bind(input.longitude).bind(&input.sponsor).bind(&input.notes)
    .bind(&input.retired_as_of)
    .execute(pool)
    .await?;
    Ok(existing.is_none())
}

async fn create_repeater(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Json(input): Json<RepeaterInput>,
) -> ApiResult<(StatusCode, Json<Repeater>)> {
    validate_repeater(&input)?;
    let slug = repeater_slug(&input);
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM repeaters WHERE slug = $1")
        .bind(&slug)
        .fetch_optional(&pool)
        .await?;
    if existing.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, format!("slug '{slug}' already exists (restore it if tombstoned)")));
    }
    upsert_repeater(&pool, &input).await?;
    let home = effective_home(&pool, Some(&user)).await?;
    Ok((StatusCode::CREATED, Json(decorate_repeater(get_repeater_row(&pool, &slug).await?, &home))))
}

async fn update_repeater(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Path(slug): Path<String>,
    Json(mut input): Json<RepeaterInput>,
) -> ApiResult<Json<Repeater>> {
    input.slug = Some(slug.clone());
    validate_repeater(&input)?;
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM repeaters WHERE slug = $1")
        .bind(&slug)
        .fetch_optional(&pool)
        .await?;
    if exists.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "repeater not found".into()));
    }
    upsert_repeater(&pool, &input).await?;
    let home = effective_home(&pool, Some(&user)).await?;
    Ok(Json(decorate_repeater(get_repeater_row(&pool, &slug).await?, &home)))
}

async fn delete_repeater(
    State(pool): State<Pool>,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let row = get_repeater_row(&pool, &slug).await?;
    if row.deleted != 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let def = overlay::collection("repeaters").unwrap();
    let seed = overlay::read_seed_rows(&overlay::data_dir(), def)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if seed.iter().any(|r| r.get("slug").map(|s| s.as_str()) == Some(slug.as_str())) {
        sqlx::query("UPDATE repeaters SET deleted = 1, source = 'user' WHERE slug = $1")
            .bind(&slug).execute(&pool).await?;
    } else {
        sqlx::query("DELETE FROM repeaters WHERE slug = $1")
            .bind(&slug).execute(&pool).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_repeater(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Path(slug): Path<String>,
) -> ApiResult<Json<Repeater>> {
    let result = sqlx::query("UPDATE repeaters SET deleted = 0, source = 'user' WHERE slug = $1")
        .bind(&slug).execute(&pool).await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "repeater not found".into()));
    }
    let home = effective_home(&pool, Some(&user)).await?;
    Ok(Json(decorate_repeater(get_repeater_row(&pool, &slug).await?, &home)))
}

// ---------- repeater import / export ----------

#[derive(Debug, Deserialize)]
struct ImportInput {
    csv: String,
}

#[derive(Debug, Serialize)]
struct ImportResult {
    format: String,
    added: usize,
    updated: usize,
    skipped: usize,
    errors: Vec<String>,
}

fn header_map(header: &[String]) -> std::collections::BTreeMap<String, usize> {
    header
        .iter()
        .enumerate()
        .map(|(i, h)| (h.trim().to_lowercase(), i))
        .collect()
}

fn cell<'a>(record: &'a [String], map: &std::collections::BTreeMap<String, usize>, names: &[&str]) -> &'a str {
    for name in names {
        if let Some(&i) = map.get(*name) {
            if let Some(v) = record.get(i) {
                return v.trim();
            }
        }
    }
    ""
}

fn parse_opt_f64(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() { None } else { s.parse().ok() }
}

/// Parse either Bandscope repeater CSV or CHIRP CSV (detected by
/// header). Returns (format, inputs, skipped, errors).
fn parse_repeater_csv(text: &str) -> (String, Vec<RepeaterInput>, usize, Vec<String>) {
    let mut errors = Vec::new();
    let records = match overlay::parse_csv_records(text) {
        Ok(r) => r,
        Err(e) => return ("unknown".into(), Vec::new(), 0, vec![e.to_string()]),
    };
    let mut iter = records.into_iter().filter(|r| !(r.len() == 1 && (r[0].trim().is_empty() || r[0].starts_with('#'))));
    let Some(header) = iter.next() else {
        return ("unknown".into(), Vec::new(), 0, vec!["empty CSV".into()]);
    };
    let map = header_map(&header);
    let is_chirp = map.contains_key("frequency") && map.contains_key("duplex");
    let format = if is_chirp { "chirp" } else { "bandscope" }.to_string();
    let mut inputs = Vec::new();
    let mut skipped = 0usize;
    for (n, record) in iter.enumerate() {
        let line = n + 2;
        if record.iter().all(|c| c.trim().is_empty()) {
            skipped += 1;
            continue;
        }
        if cell(&record, &map, &["_deleted"]) == "1" {
            skipped += 1;
            continue;
        }
        let input = if is_chirp {
            let freq_mhz = parse_opt_f64(cell(&record, &map, &["frequency"])).unwrap_or(0.0);
            let duplex = cell(&record, &map, &["duplex"]);
            let offset_mhz = parse_opt_f64(cell(&record, &map, &["offset"])).unwrap_or(0.0);
            let offset_hz = match duplex {
                "+" => offset_mhz * 1e6,
                "-" => -offset_mhz * 1e6,
                // CHIRP "split": Offset column holds the TX frequency.
                "split" => (offset_mhz - freq_mhz) * 1e6,
                _ => 0.0,
            };
            let tone_kind = cell(&record, &map, &["tone"]);
            let tone_hz = if tone_kind.eq_ignore_ascii_case("tone") || tone_kind.eq_ignore_ascii_case("tsql") {
                parse_opt_f64(cell(&record, &map, &["rtonefreq", "ctonefreq"])).filter(|t| *t > 0.0)
            } else {
                None
            };
            let mode = match cell(&record, &map, &["mode"]).to_uppercase().as_str() {
                "DV" => "D-STAR".to_string(),
                "DN" => "C4FM".to_string(),
                "" => "FM".to_string(),
                other => other.to_string(),
            };
            RepeaterInput {
                slug: None,
                callsign: cell(&record, &map, &["name"]).to_string(),
                output_freq_hz: freq_mhz * 1e6,
                offset_hz,
                tone_hz,
                mode,
                city: String::new(),
                province_state: String::new(),
                country: String::new(),
                latitude: parse_opt_f64(cell(&record, &map, &["latitude", "lat"])),
                longitude: parse_opt_f64(cell(&record, &map, &["longitude", "lon", "long"])),
                sponsor: String::new(),
                notes: cell(&record, &map, &["comment"]).to_string(),
                retired_as_of: None,
            }
        } else {
            let output_freq_hz = parse_opt_f64(cell(&record, &map, &["output_freq_hz"]))
                .or_else(|| parse_opt_f64(cell(&record, &map, &["output_mhz", "frequency_mhz", "frequency"])).map(|mhz| mhz * 1e6))
                .unwrap_or(0.0);
            let offset_hz = parse_opt_f64(cell(&record, &map, &["offset_hz"]))
                .or_else(|| parse_opt_f64(cell(&record, &map, &["offset_mhz"])).map(|mhz| mhz * 1e6))
                .unwrap_or(0.0);
            RepeaterInput {
                slug: {
                    let s = cell(&record, &map, &["slug"]);
                    if s.is_empty() { None } else { Some(s.to_string()) }
                },
                callsign: cell(&record, &map, &["callsign", "call", "name"]).to_string(),
                output_freq_hz,
                offset_hz,
                tone_hz: parse_opt_f64(cell(&record, &map, &["tone_hz", "tone", "pl", "ctcss"])).filter(|t| *t > 0.0),
                mode: {
                    let m = cell(&record, &map, &["mode"]);
                    if m.is_empty() { "FM".into() } else { m.to_string() }
                },
                city: cell(&record, &map, &["city", "location"]).to_string(),
                province_state: cell(&record, &map, &["province_state", "province", "state"]).to_string(),
                country: cell(&record, &map, &["country"]).to_string(),
                latitude: parse_opt_f64(cell(&record, &map, &["latitude", "lat"])),
                longitude: parse_opt_f64(cell(&record, &map, &["longitude", "lon", "long"])),
                sponsor: cell(&record, &map, &["sponsor"]).to_string(),
                notes: cell(&record, &map, &["notes", "comment"]).to_string(),
                retired_as_of: {
                    let s = cell(&record, &map, &["retired_as_of"]);
                    if s.is_empty() { None } else { Some(s.to_string()) }
                },
            }
        };
        match validate_repeater(&input) {
            Ok(()) => inputs.push(input),
            Err(e) => {
                skipped += 1;
                if errors.len() < 20 {
                    errors.push(format!("row {line}: {}", e.1));
                }
            }
        }
    }
    (format, inputs, skipped, errors)
}

async fn import_repeaters(
    State(pool): State<Pool>,
    Json(input): Json<ImportInput>,
) -> ApiResult<Json<ImportResult>> {
    let (format, inputs, mut skipped, errors) = parse_repeater_csv(&input.csv);
    let (mut added, mut updated) = (0usize, 0usize);
    for repeater in &inputs {
        match upsert_repeater(&pool, repeater).await {
            Ok(true) => added += 1,
            Ok(false) => updated += 1,
            Err(_) => skipped += 1,
        }
    }
    Ok(Json(ImportResult { format, added, updated, skipped, errors }))
}

const CHIRP_HEADER: &str = "Location,Name,Frequency,Duplex,Offset,Tone,rToneFreq,cToneFreq,DtcsCode,DtcsPolarity,RxDtcsCode,CrossMode,Mode,TStep,Skip,Power,Comment,URCALL,RPT1CALL,RPT2CALL,DVCODE";

fn chirp_mode(mode: &str) -> String {
    match mode.trim().to_uppercase().as_str() {
        "D-STAR" | "DSTAR" => "DV".into(),
        "C4FM" | "FUSION" | "YSF" => "DN".into(),
        "NFM" => "NFM".into(),
        "AM" => "AM".into(),
        _ => "FM".into(),
    }
}

fn repeaters_to_chirp(rows: &[RepeaterRow]) -> String {
    let mut out = String::from(CHIRP_HEADER);
    out.push('\n');
    for (i, r) in rows.iter().enumerate() {
        let duplex = if r.offset_hz > 0.0 { "+" } else if r.offset_hz < 0.0 { "-" } else { "" };
        let (tone_kind, tone) = match r.tone_hz {
            Some(t) => ("Tone", t),
            None => ("", 88.5),
        };
        let comment = [r.city.clone(), r.province_state.clone(), r.notes.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "{},{},{:.6},{},{:.6},{},{:.1},{:.1},023,NN,023,Tone->Tone,{},5.00,,5.0W,{},,,,\n",
            i,
            csv_field(&r.callsign),
            r.output_freq_hz / 1e6,
            duplex,
            r.offset_hz.abs() / 1e6,
            tone_kind,
            tone,
            tone,
            chirp_mode(&r.mode),
            csv_field(&comment),
        ));
    }
    out
}

#[derive(Debug, Deserialize)]
struct RepeaterExportQuery {
    format: Option<String>,
    slugs: Option<String>,
}

async fn export_repeaters(
    State(pool): State<Pool>,
    Query(query): Query<RepeaterExportQuery>,
) -> ApiResult<Response> {
    let format = query.format.as_deref().unwrap_or("chirp");
    let wanted: Vec<String> = query
        .slugs
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let rows = sqlx::query_as::<_, RepeaterRow>(&format!(
        "SELECT {REPEATER_COLUMNS} FROM repeaters WHERE deleted = 0 ORDER BY output_freq_hz, callsign"
    ))
    .fetch_all(&pool)
    .await?;
    let rows: Vec<RepeaterRow> = if wanted.is_empty() {
        rows
    } else {
        // Preserve the caller's (filtered/sorted) order.
        wanted
            .iter()
            .filter_map(|slug| rows.iter().find(|r| &r.slug == slug).cloned())
            .collect()
    };
    let (filename, body) = match format {
        "chirp" => ("bandscope-repeaters-chirp.csv", repeaters_to_chirp(&rows)),
        "csv" | "bandscope" => {
            let def = overlay::collection("repeaters").unwrap();
            let db_rows = internal(overlay::read_db_rows(&pool, def).await)?;
            let slug_set: std::collections::BTreeSet<&str> =
                rows.iter().map(|r| r.slug.as_str()).collect();
            let selected: Vec<overlay::Row> = db_rows
                .into_iter()
                .filter(|r| slug_set.contains(r.get("slug").map(|s| s.as_str()).unwrap_or("")))
                .collect();
            ("bandscope-repeaters.csv", overlay::write_csv(def, &selected, false))
        }
        other => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                format!("unknown format '{other}' (chirp|csv)"),
            ));
        }
    };
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        body,
    )
        .into_response())
}

// ---------- fetch repeaters (RepeaterBook, user's own token) ----------

fn rb_field<'a>(obj: &'a serde_json::Map<String, serde_json::Value>, names: &[&str]) -> &'a str {
    for name in names {
        for (k, v) in obj {
            if k.eq_ignore_ascii_case(name) {
                if let Some(s) = v.as_str() {
                    return s.trim();
                }
            }
        }
    }
    ""
}

fn rb_yes(obj: &serde_json::Map<String, serde_json::Value>, names: &[&str]) -> bool {
    matches!(
        rb_field(obj, names).to_lowercase().as_str(),
        "yes" | "true" | "1" | "y"
    )
}

/// Parse a RepeaterBook Export API response. Tolerant about field
/// naming; rows that fail validation are skipped and counted.
fn parse_repeaterbook_json(
    text: &str,
    country: &str,
    province_state: &str,
) -> anyhow::Result<(Vec<RepeaterInput>, usize)> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let results = value
        .get("results")
        .and_then(|r| r.as_array())
        .or_else(|| value.as_array())
        .ok_or_else(|| anyhow::anyhow!("unexpected RepeaterBook response (no results array)"))?;
    let mut inputs = Vec::new();
    let mut skipped = 0usize;
    for item in results {
        let Some(obj) = item.as_object() else {
            skipped += 1;
            continue;
        };
        let output_mhz = parse_opt_f64(rb_field(obj, &["Frequency", "frequency"])).unwrap_or(0.0);
        let input_mhz = parse_opt_f64(rb_field(obj, &["Input Freq", "input_freq", "Input"]));
        let mut modes: Vec<&str> = Vec::new();
        if rb_yes(obj, &["FM Analog", "fm_analog"]) { modes.push("FM"); }
        if rb_yes(obj, &["DMR"]) { modes.push("DMR"); }
        if rb_yes(obj, &["D-Star", "DStar", "dstar"]) { modes.push("D-STAR"); }
        if rb_yes(obj, &["Yaesu System Fusion", "Fusion", "C4FM"]) { modes.push("C4FM"); }
        if rb_yes(obj, &["NXDN"]) { modes.push("NXDN"); }
        if modes.is_empty() { modes.push("FM"); }
        let mut notes = Vec::new();
        let status = rb_field(obj, &["Operational Status", "status"]);
        if !status.is_empty() && !status.eq_ignore_ascii_case("on-air") {
            notes.push(format!("status: {status}"));
        }
        let use_ = rb_field(obj, &["Use", "use"]);
        if !use_.is_empty() {
            notes.push(format!("use: {use_}"));
        }
        let county = rb_field(obj, &["County", "county"]);
        if !county.is_empty() {
            notes.push(county.to_string());
        }
        let lat = parse_opt_f64(rb_field(obj, &["Lat", "Latitude", "lat"]));
        let lon = parse_opt_f64(rb_field(obj, &["Long", "Longitude", "lon", "lng"]));
        let (latitude, longitude) = match (lat, lon) {
            (Some(a), Some(o)) if a != 0.0 || o != 0.0 => (Some(a), Some(o)),
            _ => (None, None),
        };
        let input = RepeaterInput {
            slug: None,
            callsign: rb_field(obj, &["Call", "callsign", "Callsign"]).to_string(),
            output_freq_hz: output_mhz * 1e6,
            offset_hz: input_mhz.map(|i| (i - output_mhz) * 1e6).unwrap_or(0.0),
            tone_hz: parse_opt_f64(rb_field(obj, &["PL", "Tone", "CTCSS"]))
                .filter(|t| *t > 0.0),
            mode: modes.join("/"),
            city: rb_field(obj, &["Location", "city", "City"]).to_string(),
            province_state: {
                let s = rb_field(obj, &["State", "Province", "province_state"]);
                if s.is_empty() { province_state.to_string() } else { s.to_string() }
            },
            country: country.to_string(),
            latitude,
            longitude,
            sponsor: rb_field(obj, &["Sponsor", "sponsor"]).to_string(),
            notes: notes.join("; "),
            retired_as_of: None,
        };
        if validate_repeater(&input).is_ok() {
            inputs.push(input);
        } else {
            skipped += 1;
        }
    }
    Ok((inputs, skipped))
}

fn repeater_input_to_row(input: &RepeaterInput) -> overlay::Row {
    let num = |v: f64| overlay::format_num(v);
    let opt = |v: Option<f64>| v.map(num).unwrap_or_default();
    std::collections::BTreeMap::from([
        ("slug".into(), repeater_slug(input)),
        ("callsign".into(), input.callsign.trim().to_string()),
        ("output_freq_hz".into(), num(input.output_freq_hz)),
        ("offset_hz".into(), num(input.offset_hz)),
        ("tone_hz".into(), opt(input.tone_hz)),
        ("mode".into(), input.mode.clone()),
        ("city".into(), input.city.clone()),
        ("province_state".into(), input.province_state.clone()),
        ("country".into(), input.country.clone()),
        ("latitude".into(), opt(input.latitude)),
        ("longitude".into(), opt(input.longitude)),
        ("sponsor".into(), input.sponsor.clone()),
        ("notes".into(), input.notes.clone()),
        ("retired_as_of".into(), input.retired_as_of.clone().unwrap_or_default()),
        ("_source".into(), "user".into()),
        ("_deleted".into(), "0".into()),
    ])
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn fetch_repeaters_cli(pool: &Pool, args: &[String]) -> anyhow::Result<i32> {
    let flag = |name: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(&format!("--{name}=")))
            .map(|s| s.to_string())
    };
    let country = flag("country").unwrap_or_else(|| "Canada".into());
    let province_state = flag("state").or_else(|| flag("province")).unwrap_or_default();
    let token = std::env::var("REPEATERBOOK_TOKEN").unwrap_or_default();
    if token.trim().is_empty() {
        println!("fetch repeaters needs your own RepeaterBook API token.");
        println!("RepeaterBook data may not be bundled or redistributed, so Bandscope");
        println!("fetches with your token into your gitignored overlay file only.");
        println!();
        println!("  1. Create a free account at https://www.repeaterbook.com");
        println!("  2. Request API access: https://www.repeaterbook.com/api/token_request.php");
        println!("  3. Generate a token for an approved application, then:");
        println!("       REPEATERBOOK_TOKEN=<token> bandscope fetch repeaters --country=Canada --state=Ontario");
        return Ok(2);
    }
    let mut url = format!(
        "https://www.repeaterbook.com/api/export.php?country={}",
        percent_encode(&country)
    );
    if !province_state.is_empty() {
        url.push_str(&format!("&state={}", percent_encode(&province_state)));
    }
    let client = reqwest::Client::new();
    let response = client
        .get(&url)
        .header("X-RB-App-Token", token.trim())
        .header(reqwest::header::USER_AGENT, "bandscope (personal repeater reference)")
        .send()
        .await?;
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        anyhow::bail!(
            "RepeaterBook export failed: HTTP {status}: {}",
            text.chars().take(300).collect::<String>()
        );
    }
    let (inputs, skipped) = parse_repeaterbook_json(&text, &country, &province_state)?;
    let (mut added, mut updated) = (0usize, 0usize);
    for input in &inputs {
        match upsert_repeater(pool, input).await {
            Ok(true) => added += 1,
            Ok(false) => updated += 1,
            Err(e) => anyhow::bail!("storing fetched repeater: {}", e.1),
        }
    }
    // Persist into the overlay file (merged with what's already
    // there; fetched rows win, tombstones for other slugs survive).
    let def = overlay::collection("repeaters").unwrap();
    let dir = overlay::data_dir();
    let mut by_slug: std::collections::BTreeMap<String, overlay::Row> =
        overlay::read_overlay_rows(&dir, def)?
            .into_iter()
            .map(|r| (r.get("slug").cloned().unwrap_or_default(), r))
            .collect();
    for input in &inputs {
        let row = repeater_input_to_row(input);
        by_slug.insert(row["slug"].clone(), row);
    }
    let rows: Vec<overlay::Row> = by_slug.into_values().collect();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(overlay::overlay_file(def));
    std::fs::write(&path, overlay::write_csv(def, &rows, true))?;
    println!(
        "fetched {} repeaters for {}{}: {} added, {} updated, {} skipped",
        inputs.len(),
        country,
        if province_state.is_empty() { String::new() } else { format!(" / {province_state}") },
        added,
        updated,
        skipped
    );
    println!("database updated; overlay written to {} ({} rows, gitignored)", path.display(), rows.len());
    Ok(0)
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
    State(pool): State<Pool>,
) -> ApiResult<Json<Vec<overlay::CollectionStatus>>> {
    let dir = overlay::data_dir();
    let mut out = Vec::new();
    for def in overlay::COLLECTIONS {
        out.push(internal(overlay::status(&pool, &dir, def).await)?);
    }
    Ok(Json(out))
}

async fn settings_reload(
    State(pool): State<Pool>,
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
    State(pool): State<Pool>,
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
    State(pool): State<Pool>,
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

pub(crate) fn validate_log_input(input: &LogInput) -> ApiResult<()> {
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

pub(crate) const LOG_COLUMNS: &str = "id, heard_at, freq_hz, mode, station, rst, receiver,     antenna, notes, latitude, longitude, club_id, author_sub";

async fn list_log(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Query(query): Query<LogQuery>,
) -> ApiResult<Json<Vec<LogEntry>>> {
    // Fetch newest first, filter in Rust: the logbook is personal-scale
    // (thousands of rows at most) and this keeps the SQL trivially
    // portable to PostgreSQL later.
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE owner_sub = $1 AND club_id IS NULL \
         ORDER BY heard_at DESC, id DESC"
    ))
    .bind(&user.sub)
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
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Path(id): Path<i64>,
) -> ApiResult<Json<LogEntry>> {
    // Another user's entry is a 404, not a 403: no existence leak.
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = $1 AND owner_sub = $2 AND club_id IS NULL"
    ))
    .bind(id)
    .bind(&user.sub)
    .fetch_one(&pool)
    .await?;
    Ok(Json(row))
}

async fn create_log(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Json(input): Json<LogInput>,
) -> ApiResult<(StatusCode, Json<LogEntry>)> {
    validate_log_input(&input)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO log_entries (heard_at, freq_hz, mode, station, rst, receiver, antenna, notes, latitude, longitude, owner_sub, author_sub) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING id",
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
    .bind(&user.sub)
    .bind(&user.sub)
    .fetch_one(&pool)
    .await?;
    let row = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE id = $1 AND owner_sub = $2 AND club_id IS NULL"
    ))
    .bind(id)
    .bind(&user.sub)
    .fetch_one(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(row)))
}

async fn update_log(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Path(id): Path<i64>,
    Json(input): Json<LogInput>,
) -> ApiResult<Json<LogEntry>> {
    validate_log_input(&input)?;
    let result = sqlx::query(
        "UPDATE log_entries SET heard_at = $1, freq_hz = $2, mode = $3, station = $4, rst = $5, \
         receiver = $6, antenna = $7, notes = $8, latitude = $9, longitude = $10 WHERE id = $11 AND owner_sub = $12 AND club_id IS NULL",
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
    .bind(&user.sub)
    .execute(&pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "log entry not found".into()));
    }
    get_log(State(pool), axum::Extension(user), Path(id)).await
}

async fn delete_log(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let result = sqlx::query("DELETE FROM log_entries WHERE id = $1 AND owner_sub = $2 AND club_id IS NULL")
        .bind(id)
        .bind(&user.sub)
        .execute(&pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "log entry not found".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn export_csv(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE owner_sub = $1 AND club_id IS NULL ORDER BY heard_at ASC, id ASC"
    ))
    .bind(&user.sub)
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

async fn export_adif(
    State(pool): State<Pool>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, LogEntry>(&format!(
        "SELECT {LOG_COLUMNS} FROM log_entries WHERE owner_sub = $1 AND club_id IS NULL ORDER BY heard_at ASC, id ASC"
    ))
    .bind(&user.sub)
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

pub(crate) fn log_to_csv(rows: &[LogEntry]) -> String {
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

pub(crate) fn log_to_adif(rows: &[LogEntry]) -> String {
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

async fn connect() -> anyhow::Result<Pool> {
    db::connect(&db::DbConfig::from_env()).await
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


fn parse_to_url(args: &[String]) -> anyhow::Result<String> {
    let mut url = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" => {
                url = args.get(i + 1).cloned();
                i += 2;
            }
            "--schema" => i += 2,
            "--wipe" | "--verbose" => i += 1,
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }
    url.ok_or_else(|| {
        anyhow::anyhow!("usage: bandscope test-db|migrate-db --to <url> [--schema <name>] [--wipe] [--verbose]")
    })
}

fn parse_schema(args: &[String]) -> String {
    args.windows(2)
        .find(|w| w[0] == "--schema")
        .map(|w| w[1].clone())
        .unwrap_or_default()
}

async fn test_db_cli(args: &[String]) -> anyhow::Result<i32> {
    let verbose = args.iter().any(|a| a == "--verbose");
    let target = backend::target_from_url_schema(&parse_to_url(args)?, &parse_schema(args))?;
    match backend::test_connect(&target).await {
        Ok(()) => {
            println!("connection OK: {}", target.display);
            Ok(0)
        }
        Err(e) => {
            eprintln!("connection FAILED: {} ({})", target.display, e.message);
            if verbose {
                // Sanitized when categorized: no password, no
                // credential-bearing URL.
                eprintln!("detail: {}", e.detail);
            }
            Ok(1)
        }
    }
}

async fn migrate_db_cli(args: &[String]) -> anyhow::Result<i32> {
    let wipe = args.iter().any(|a| a == "--wipe");
    let verbose = args.iter().any(|a| a == "--verbose");
    let target = backend::target_from_url_schema(&parse_to_url(args)?, &parse_schema(args))?;
    let config = db::DbConfig::from_env();
    let current = backend::target_from_url_schema(&config.database_url, &config.db_schema)?;
    eprintln!(
        "migrating {} -> {}{}",
        current.display,
        target.display,
        if wipe { " (WIPE target first)" } else { "" }
    );
    eprintln!("note: stop the Bandscope server first; the CLI cannot pause a running server.");
    let pool = db::connect(&config).await?;
    match backend::migrate(&pool, &current, &target, wipe).await {
        Ok(report) => {
            for count in &report.counts {
                println!("  {:<22} {} rows", count.table, count.rows);
            }
            println!("Database migration complete.");
            println!("Sessions were not migrated: everyone logs in again (Janus mode).");
            println!("Keep DATA_DIR ({}): seed + overlay files live there, not in the database.", overlay::data_dir().display());
            println!("Please update your environment to:");
            for line in target.env_assignment().lines() {
                println!("  {line}");
            }
            println!("then restart Bandscope. The old database is untouched as a fallback.");
            Ok(0)
        }
        Err(e) => {
            eprintln!("migration FAILED: {}", e.message);
            if verbose {
                eprintln!("detail: {}", e.detail);
            }
            Ok(1)
        }
    }
}

/// Hand-rolled parsing, matching the existing style: four verbs, no
/// nested flags worth a dependency. (Periodic Lab may choose clap;
/// Bandscope's surface is small enough to stay explicit.)
async fn run_cli(args: &[String]) -> anyhow::Result<i32> {
    // Backend migration twins (src/backend.rs): test-db probes a
    // target without touching the configured database; migrate-db
    // copies from it. Same code as the Settings wizard.
    match args[0].as_str() {
        "test-db" => return test_db_cli(&args[1..]).await,
        "migrate-db" => return migrate_db_cli(&args[1..]).await,
        _ => {}
    }
    let pool = connect().await?;
    let dir = overlay::data_dir();
    let only = args.iter().find_map(|a| a.strip_prefix("--only="));
    let defs: Vec<&overlay::CollectionDef> = match only {
        Some(name) => vec![overlay::collection(name)
            .ok_or_else(|| anyhow::anyhow!("unknown collection '{name}'"))?],
        None => overlay::COLLECTIONS.iter().collect(),
    };
    if args[0] == "fetch" {
        return match args.get(1).map(|s| s.as_str()) {
            Some("repeaters") => fetch_repeaters_cli(&pool, &args[2..]).await,
            Some("sunspots") => propagation::fetch_sunspots_cli(&dir).await,
            _ => anyhow::bail!(
                "usage: bandscope fetch repeaters [--country=Canada] [--state=Ontario] | bandscope fetch sunspots"
            ),
        };
    }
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
                if r.skipped {
                    println!("{}: skipped (user-layer only; never written to the seed file)", r.collection);
                } else {
                    println!("{}: wrote {} rows to {}", r.collection, r.rows_written, r.path);
                }
            }
            Ok(0)
        }
        "apply-overlay" => {
            for def in defs {
                if def.name == "repeaters" && only.is_none() {
                    println!("repeaters: skipped (user-layer only; cannot flatten into seed)");
                    continue;
                }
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
            println!("       bandscope fetch repeaters [--country=Canada] [--state=Ontario]   (needs REPEATERBOOK_TOKEN)");
            println!("       bandscope fetch sunspots   (refresh data/sunspots.csv from WDC-SILSO)");
            println!("       bandscope test-db --to <url> [--schema <name>] [--verbose]");
            println!("       bandscope migrate-db --to <url> [--schema <name>] [--wipe] [--verbose]");
            println!("                                copy all data to a new backend (SQLite/PostgreSQL);");
            println!("                                sessions do not migrate. Stop the server first,");
            println!("                                then update DATABASE_URL (+ BANDSCOPE_DB_SCHEMA)");
            println!("                                in your environment and restart — Bandscope");
            println!("                                never writes .env (it may be a Helm secret).");
            println!("       bandscope            serve the API");
            Ok(0)
        }
        other => anyhow::bail!("unknown command '{other}' (try: seed, check, export, apply-overlay, test-db, migrate-db, help)"),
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
    let db_config = db::DbConfig::from_env();
    let pool = db::connect(&db_config).await?;
    println!(
        "database: {}",
        backend::target_from_url_schema(&db_config.database_url, &db_config.db_schema)
            .map(|t| t.display)
            .unwrap_or_else(|_| "unknown".into())
    );
    // First run only: empty tables load seed + overlay. After that the
    // DB is the working store; reload/export are explicit Settings/CLI
    // actions, never a startup side effect.
    let loaded = overlay::seed_if_empty(&pool, &overlay::data_dir()).await?;
    if loaded.is_empty() {
        println!("existing database; seed data not reloaded (use Settings or `bandscope seed`)");
    } else {
        println!("first run: loaded {}", loaded.join(", "));
    }

    let auth_config = auth::AuthConfig::from_env()?;
    println!(
        "auth mode: {}",
        match auth_config.mode {
            auth::AuthMode::Standalone => "standalone (single user, no Janus)",
            auth::AuthMode::Janus => "janus (public read, gated write)",
        }
    );
    let auth_state = auth::AuthState::new(pool.clone(), auth_config);
    let backend_state = backend::BackendState::new(pool.clone(), db_config);
    let app = build_app(pool, auth_state, backend_state);

    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    println!("bandscope api listening on http://{bind_addr}");
    // ConnectInfo gives handlers the TCP peer (rate-limit fallback
    // when no proxy headers are present; see logbook_api::client_ip).
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

fn build_app(pool: Pool, auth_state: auth::AuthState, backend_state: backend::BackendState) -> Router {
    let janus_mode = auth_state.config.mode == auth::AuthMode::Janus;
    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/allocations", get(list_allocations))
        .route("/api/receivers", get(list_receivers))
        .route("/api/shortwave-bands", get(list_shortwave_bands))
        .route("/api/propagation", get(propagation_report))
        .route("/api/propagation/solar", get(propagation_solar))
        .route("/api/modes", get(list_modes))
        .route("/api/references", get(list_references).post(create_reference))
        .route(
            "/api/references/{slug}",
            put(update_reference).delete(delete_reference),
        )
        .route("/api/references/{slug}/restore", post(restore_reference))
        .route("/api/countries", get(list_countries))
        .route("/api/glossary", get(list_glossary).post(create_glossary))
        .route(
            "/api/glossary/{slug}",
            put(update_glossary).delete(delete_glossary),
        )
        .route("/api/glossary/{slug}/restore", post(restore_glossary))
        .route("/api/codes", get(list_codes).post(create_code))
        .route("/api/codes/{slug}", put(update_code).delete(delete_code))
        .route("/api/codes/{slug}/restore", post(restore_code))
        .route("/api/notable", get(list_notable).post(create_notable))
        .route(
            "/api/notable/{slug}",
            put(update_notable).delete(delete_notable),
        )
        .route("/api/notable/{slug}/restore", post(restore_notable))
        .route("/api/repeaters", get(list_repeaters).post(create_repeater))
        .route("/api/repeaters/import", post(import_repeaters))
        .route("/api/repeaters/export.csv", get(export_repeaters))
        .route(
            "/api/repeaters/{slug}",
            put(update_repeater).delete(delete_repeater),
        )
        .route("/api/repeaters/{slug}/restore", post(restore_repeater))
        .route(
            "/api/settings/home",
            get(home_location).put(set_home_location).delete(clear_home_location),
        )
        .route(
            "/api/me/home",
            get(my_home).put(set_my_home).delete(clear_my_home),
        )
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
        .with_state(pool)
        .merge(clubs::club_routes().with_state(auth_state.clone()))
        .merge(logbook_api::logbook_api_routes().with_state(auth_state.clone()))
        .merge(notifications::notification_routes().with_state(auth_state.clone()))
        .merge(auth::auth_routes().with_state(auth_state.clone()))
        .merge(backend::backend_routes().with_state(backend_state.clone()))
        .layer(axum::middleware::from_fn_with_state(
            auth_state,
            auth::auth_middleware,
        ))
        // Outermost: during a backend migration, writes get a
        // clear 503 before auth/session work touches the source.
        .layer(axum::middleware::from_fn_with_state(
            backend_state.maintenance.clone(),
            backend::maintenance_guard,
        ));
    if janus_mode {
        // Same-origin only: the SPA is served by nginx on this
        // origin; permissive CORS would let any site ride the
        // session cookie's ambient authority (CSRF header is the
        // second wall).
        app
    } else {
        app.layer(CorsLayer::permissive())
    }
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
            club_id: None,
            author_sub: Some("local".into()),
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
            for col in ["day_rating", "night_rating"] {
                assert!(
                    ["poor", "fair", "good", "excellent"].contains(&b[col].as_str()),
                    "{} {col}={}",
                    b["name"],
                    b[col]
                );
            }
            assert!(!b["propagation_note"].is_empty(), "{}", b["name"]);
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
        let pool = crate::db::test_pool().await;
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
        assert_eq!(loaded.len(), 9); // incl. glossary + codes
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
        assert!(refs.len() >= 15, "{}", refs.len());
        for r in &refs {
            assert!(r["url"].starts_with("https://"), "{}", r["slug"]);
            assert!(
                REFERENCE_CATEGORIES.contains(&r["category"].as_str()),
                "{}: {}",
                r["slug"],
                r["category"]
            );
            assert!(!r["authority"].is_empty() && !r["publisher"].is_empty(), "{}", r["slug"]);
            assert_eq!(r["last_checked"], "2026-12-18", "{}", r["slug"]);
        }
        // Travis's ISED callsign lookup, verbatim.
        let ised = refs.iter().find(|r| r["slug"] == "ised-callsign-lookup").unwrap();
        assert_eq!(
            ised["url"],
            "https://apc-cap.ic.gc.ca/pls/apc_anon/query_amat_cs$callsign.actionquery"
        );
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
    fn glossary_seed_sane() {
        let def = overlay::collection("glossary").unwrap();
        let rows = overlay::parse_csv(def.embedded, def).unwrap();
        assert!(rows.len() >= 40, "{}", rows.len());
        let slugs: std::collections::HashSet<&str> =
            rows.iter().map(|r| r["slug"].as_str()).collect();
        assert_eq!(slugs.len(), rows.len(), "duplicate glossary slug");
        for r in &rows {
            assert!(!r["term"].is_empty() && r["definition"].len() > 80, "{}", r["slug"]);
            assert!(
                GLOSSARY_CATEGORIES.contains(&r["category"].as_str()),
                "{}: {}",
                r["slug"],
                r["category"]
            );
            for other in r["see_also"].split(';').filter(|s| !s.is_empty()) {
                assert!(slugs.contains(other), "{} -> {other}", r["slug"]);
            }
        }
        // The jargon that prompted the glossary must be in it.
        for slug in ["chirp", "repeaterbook", "codeplug", "ctcss", "sunspot-cycle", "solar-flux-index", "k-index", "a-index", "greyline", "muf"] {
            assert!(slugs.contains(slug), "{slug}");
        }
        let rb = rows.iter().find(|r| r["slug"] == "repeaterbook").unwrap();
        assert!(rb["definition"].contains("REPEATERBOOK_TOKEN"));
        assert!(rb["definition"].contains("token_request.php"));
    }

    #[test]
    fn codes_seed_sane_and_morse_timing() {
        let def = overlay::collection("codes").unwrap();
        let rows = overlay::parse_csv(def.embedded, def).unwrap();
        let by_kind = |kind: &str| rows.iter().filter(|r| r["kind"] == kind).collect::<Vec<_>>();
        for r in &rows {
            assert!(CODE_KINDS.contains(&r["kind"].as_str()), "{}", r["slug"]);
            assert!(!r["code"].is_empty() && !r["meaning"].is_empty(), "{}", r["slug"]);
        }
        let phonetic = by_kind("phonetic");
        for letter in 'A'..='Z' {
            assert!(
                phonetic.iter().any(|r| r["code"] == letter.to_string()),
                "phonetic {letter}"
            );
        }
        assert!(phonetic.iter().any(|r| r["code"] == "9" && r["detail"] == "NIN-er"));
        let morse = by_kind("morse");
        let mut map = std::collections::HashMap::new();
        for ch in ('A'..='Z').chain('0'..='9') {
            let row = morse
                .iter()
                .find(|r| r["code"] == ch.to_string())
                .unwrap_or_else(|| panic!("morse {ch}"));
            assert!(row["meaning"].chars().all(|c| c == '.' || c == '-'), "{ch}");
            map.insert(ch, row["meaning"].as_str());
        }
        for prosign in ["SOS", "AR", "SK", "BT", "KN"] {
            assert!(morse.iter().any(|r| r["code"] == prosign), "{prosign}");
        }
        // PARIS at 20 WPM: unit 60 ms; "PARIS" = 43 units of signal+gaps
        // within the word (50 with the trailing word gap).
        assert_eq!(morse_unit_ms(20.0), 60.0);
        assert_eq!(morse_units("PARIS", &map), Some(43));
        assert_eq!(morse_units("SOS SOS", &map), Some(27 + 7 + 27));
        assert_eq!(morse_units("E", &map), Some(1));
        assert_eq!(morse_units("T", &map), Some(3));
        let q = by_kind("qcode");
        assert!(q.len() >= 25);
        for code in ["QTH", "QSY", "QRM", "QRN", "QSB", "QRP", "QSL", "QSO", "QRZ", "QRT"] {
            assert!(q.iter().any(|r| r["code"] == code), "{code}");
        }
        let numeric = by_kind("numeric");
        assert!(numeric.iter().any(|r| r["code"] == "73"));
        assert!(numeric.iter().any(|r| r["code"] == "88"));
        let ten = by_kind("tencode");
        assert!(ten.len() >= 40);
        assert!(ten.iter().any(|r| r["code"] == "10-4"));
        assert!(ten.iter().any(|r| r["code"] == "10-20"));
        assert!(ten.iter().any(|r| r["code"] == "10-33"));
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
    fn haversine_bearing_and_grid() {
        // Ottawa -> Toronto: ~352 km, bearing roughly WSW.
        let d = haversine_km(45.4215, -75.6972, 43.6532, -79.3832);
        assert!((345.0..360.0).contains(&d), "{d}");
        let b = bearing_deg(45.4215, -75.6972, 43.6532, -79.3832);
        assert!((235.0..255.0).contains(&b), "{b}");
        assert_eq!(haversine_km(45.0, -75.0, 45.0, -75.0), 0.0);
        // Grid centre round-trips back to the same locator.
        let (lat, lon) = grid_to_latlon("FN25ch").unwrap();
        assert_eq!(maidenhead(lat, lon), "FN25ch");
        let (lat, lon) = grid_to_latlon("fn25").unwrap();
        assert!(maidenhead(lat, lon).starts_with("FN25"));
        assert!(grid_to_latlon("ZZ99zz").is_none());
        assert!(grid_to_latlon("FN25chx").is_none());
        assert!(grid_to_latlon("FN2").is_none());
    }

    fn repeater_row() -> RepeaterRow {
        RepeaterRow {
            id: 1,
            slug: "ve3ttt-146940000".into(),
            callsign: "VE3TTT".into(),
            output_freq_hz: 146_940_000.0,
            offset_hz: -600_000.0,
            tone_hz: Some(114.8),
            mode: "FM".into(),
            city: "London".into(),
            province_state: "Ontario".into(),
            country: "Canada".into(),
            latitude: Some(42.984),
            longitude: Some(-81.244),
            sponsor: "SORT".into(),
            notes: "open".into(),
            retired_as_of: None,
            source: "user".into(),
            locked: 0,
            deleted: 0,
        }
    }

    #[test]
    fn chirp_export_import_round_trip() {
        let chirp = repeaters_to_chirp(&[repeater_row()]);
        assert!(chirp.starts_with("Location,Name,Frequency,Duplex,Offset,Tone,rToneFreq"));
        assert!(chirp.contains("0,VE3TTT,146.940000,-,0.600000,Tone,114.8,114.8"));
        let (format, inputs, skipped, errors) = parse_repeater_csv(&chirp);
        assert_eq!(format, "chirp");
        assert_eq!(skipped, 0, "{errors:?}");
        assert_eq!(inputs.len(), 1);
        let r = &inputs[0];
        assert_eq!(r.callsign, "VE3TTT");
        assert!((r.output_freq_hz - 146_940_000.0).abs() < 1.0);
        assert!((r.offset_hz + 600_000.0).abs() < 1.0);
        assert_eq!(r.tone_hz, Some(114.8));
        // Split duplex: Offset column is the TX frequency.
        let split = format!(
            "{CHIRP_HEADER}\n0,VE3XYZ,146.940000,split,146.340000,Tone,100.0,100.0,023,NN,023,Tone->Tone,FM,5.00,,5.0W,,,,,\n"
        );
        let (_, inputs, _, _) = parse_repeater_csv(&split);
        assert!((inputs[0].offset_hz + 600_000.0).abs() < 1.0);
    }

    #[test]
    fn bandscope_csv_import_and_validation() {
        let csv = "slug,callsign,output_freq_hz,offset_hz,tone_hz,mode,city,province_state,country,latitude,longitude,sponsor,notes,retired_as_of\n\
                   ,VE3TTT,146940000,-600000,114.8,FM,London,Ontario,Canada,42.984,-81.244,SORT,open,\n\
                   bad,,146940000,0,,FM,,,,,,,,\n";
        let (format, inputs, skipped, errors) = parse_repeater_csv(csv);
        assert_eq!(format, "bandscope");
        assert_eq!(inputs.len(), 1);
        assert_eq!(skipped, 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(repeater_slug(&inputs[0]), "ve3ttt-146940000");
        let mut bad = inputs[0].clone();
        bad.tone_hz = Some(999.0);
        assert!(validate_repeater(&bad).is_err());
        bad.tone_hz = None;
        bad.latitude = Some(45.0);
        bad.longitude = None;
        assert!(validate_repeater(&bad).is_err());
    }

    #[test]
    fn repeaterbook_fixture_parse() {
        // Shape follows the RepeaterBook Export API results array.
        let fixture = r#"{"count":2,"results":[
          {"Call":"VE3TTT","Frequency":"146.94000","Input Freq":"146.34000","PL":"114.8",
           "Location":"London","County":"Middlesex","Use":"OPEN","Operational Status":"On-air",
           "FM Analog":"Yes","DMR":"No","D-Star":"No","Yaesu System Fusion":"No",
           "Lat":"42.98422","Long":"-81.24421"},
          {"Call":"","Frequency":"0","Input Freq":"","PL":"","Location":"","FM Analog":"Yes"}
        ]}"#;
        let (inputs, skipped) = parse_repeaterbook_json(fixture, "Canada", "Ontario").unwrap();
        assert_eq!(inputs.len(), 1);
        assert_eq!(skipped, 1);
        let r = &inputs[0];
        assert_eq!(r.callsign, "VE3TTT");
        assert!((r.output_freq_hz - 146_940_000.0).abs() < 1.0);
        assert!((r.offset_hz + 600_000.0).abs() < 1.0);
        assert_eq!(r.tone_hz, Some(114.8));
        assert_eq!(r.mode, "FM");
        assert_eq!(r.city, "London");
        assert_eq!(r.province_state, "Ontario");
        assert_eq!(r.country, "Canada");
        assert_eq!(r.latitude, Some(42.98422));
    }

    #[test]
    fn repeaters_seed_is_header_only() {
        let def = overlay::collection("repeaters").unwrap();
        let rows = overlay::parse_csv(def.embedded, def).unwrap();
        assert!(rows.is_empty(), "repeater seed must ship empty (user-layer only)");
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
    // ----- Janus auth: HTTP authorization matrix -----

    pub(crate) async fn auth_test_app(mode: auth::AuthMode) -> (Router, Pool) {
        auth_test_app_with_internal(mode, "http://janus.test").await
    }

    /// Same, with the Janus internal URL pointed at a mock server
    /// (logbook API introspection tests).
    pub(crate) async fn auth_test_app_with_internal(
        mode: auth::AuthMode,
        internal_url: &str,
    ) -> (Router, Pool) {
        let (app, pool, _) = auth_test_app_with_backend(mode, internal_url).await;
        (app, pool)
    }

    /// Same, also returning the backend-wizard state (maintenance
    /// flag) for the migration gating tests.
    pub(crate) async fn auth_test_app_with_backend(
        mode: auth::AuthMode,
        internal_url: &str,
    ) -> (Router, Pool, backend::BackendState) {
        let pool = crate::db::test_pool().await;
        let config = auth::AuthConfig {
            mode,
            issuer_url: "http://janus.test".into(),
            internal_url: internal_url.into(),
            client_id: "bandscope".into(),
            client_secret: "test-secret".into(),
            public_url: "http://localhost:8080".into(),
            cookie_secure: false,
        };
        let backend_state = backend::BackendState::new(
            pool.clone(),
            db::DbConfig {
                database_url: "sqlite::memory:".into(),
                db_schema: String::new(),
            },
        );
        let app = build_app(
            pool.clone(),
            auth::AuthState::new(pool.clone(), config),
            backend_state.clone(),
        );
        (app, pool, backend_state)
    }

    pub(crate) async fn add_session(pool: &Pool, sub: &str, roles: &[&str]) -> (String, String) {
        let t = 1_700_000_000i64;
        sqlx::query(
            "INSERT INTO app_users (sub, username, display_name, colour, roles_json, \
             first_seen_at, last_login_at) VALUES ($1, $2, $3, '#22d3ee', $4, $5, $6)",
        )
        .bind(sub)
        .bind(sub)
        .bind(sub)
        .bind(serde_json::json!(roles).to_string())
        .bind(t)
        .bind(t)
        .execute(pool)
        .await
        .unwrap();
        let token = format!("tok-{sub}");
        let csrf = format!("csrf-{sub}");
        sqlx::query(
            "INSERT INTO sessions (token_hash, sub, csrf_hash, created_at, expires_at, \
             last_seen_at) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(auth::hash_token(&token))
        .bind(sub)
        .bind(auth::hash_token(&csrf))
        .bind(t)
        .bind(4_102_444_800i64) // 2100-01-01
        .bind(t)
        .execute(pool)
        .await
        .unwrap();
        (token, csrf)
    }

    pub(crate) async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        session: Option<&(String, String)>,
        csrf: bool,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        call_raw(app, method, uri, session, csrf, None, body.map(|b| b.to_string()), true).await
    }

    /// Full-control test call: extra headers (e.g. Authorization),
    /// raw body (e.g. ADIF text), optional JSON content type.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn call_raw(
        app: &Router,
        method: &str,
        uri: &str,
        session: Option<&(String, String)>,
        csrf: bool,
        extra_headers: Option<&[(&str, &str)]>,
        body: Option<String>,
        json: bool,
    ) -> (StatusCode, String) {
        use tower::ServiceExt;
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if let Some((token, csrf_token)) = session {
            builder = builder.header(
                header::COOKIE,
                format!("bandscope_session={token}; bandscope_csrf={csrf_token}"),
            );
            if csrf {
                builder = builder.header("x-csrf-token", csrf_token);
            }
        }
        if let Some(headers) = extra_headers {
            for (k, v) in headers {
                builder = builder.header(*k, *v);
            }
        }
        let req = match body {
            Some(b) => {
                if json {
                    builder = builder.header(header::CONTENT_TYPE, "application/json");
                }
                builder.body(axum::body::Body::from(b)).unwrap()
            }
            None => builder.body(axum::body::Body::empty()).unwrap(),
        };
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    #[tokio::test]
    async fn janus_authz_matrix_and_logbook_partitioning() {
        let (app, pool) = auth_test_app(auth::AuthMode::Janus).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let editor = add_session(&pool, "editor-sub", &["login", "read", "edit"]).await;
        let admin = add_session(&pool, "admin-sub", &["admin"]).await;
        for (owner, station) in [("reader-sub", "VE3READ"), ("editor-sub", "VE3EDIT"), ("local", "VE3LOCAL")] {
            sqlx::query(
                "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub) \
                 VALUES ('2026-12-19T00:00:00Z', 7074000, $1, $2)",
            )
            .bind(station)
            .bind(owner)
            .execute(&pool)
            .await
            .unwrap();
        }
        // Public read stays public.
        assert_eq!(call(&app, "GET", "/api/allocations", None, false, None).await.0, StatusCode::OK);
        assert_eq!(call(&app, "GET", "/api/glossary", None, false, None).await.0, StatusCode::OK);
        // Anonymous: personal layer + writes + settings are 401.
        // (GET /api/settings/home is the exception: handler-gated,
        // answers null unless the default is a public reference.)
        for (m, uri) in [
            ("GET", "/api/log"),
            ("GET", "/api/repeaters"),
            ("GET", "/api/me/home"),
            ("GET", "/api/settings/collections"),
            ("POST", "/api/settings/reset"),
            ("POST", "/api/glossary"),
        ] {
            assert_eq!(call(&app, m, uri, None, false, None).await.0, StatusCode::UNAUTHORIZED, "{m} {uri}");
        }
        // Reader: own logbook only, read/write; no reference edits, no settings.
        let (status, body) = call(&app, "GET", "/api/log", Some(&reader), false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("VE3READ") && !body.contains("VE3EDIT") && !body.contains("VE3LOCAL"), "{body}");
        let new_entry = serde_json::json!({"heard_at":"2026-12-19T01:00:00Z","freq_hz":14074000,"station":"VE3NEW"});
        // CSRF: mutating without header is refused even authenticated.
        assert_eq!(
            call(&app, "POST", "/api/log", Some(&reader), false, Some(new_entry.clone())).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(&app, "POST", "/api/log", Some(&reader), true, Some(new_entry.clone())).await.0,
            StatusCode::CREATED
        );
        // A stray bearer header must not disarm CSRF outside /api/v1/:
        // cookie-authenticated write, no CSRF header, junk bearer.
        assert_eq!(
            call_raw(&app, "POST", "/api/log", Some(&reader), false,
                     Some(&[("authorization", "Bearer junk")]),
                     Some(new_entry.to_string()), true).await.0,
            StatusCode::FORBIDDEN
        );
        // On /api/v1/ a non-empty bearer does skip CSRF (handler
        // authenticates the key; a non-janus_ key 401s without any
        // introspection call), while an empty bearer falls back to
        // the session and CSRF applies again.
        assert_eq!(
            call_raw(&app, "POST", "/api/v1/logbook", Some(&reader), false,
                     Some(&[("authorization", "Bearer junk")]),
                     Some(new_entry.to_string()), true).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call_raw(&app, "POST", "/api/v1/logbook", Some(&reader), false,
                     Some(&[("authorization", "Bearer ")]),
                     Some(new_entry.to_string()), true).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(&app, "POST", "/api/glossary", Some(&reader), true, Some(serde_json::json!({"slug":"x","term":"X","definition":"y"}))).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(call(&app, "GET", "/api/settings/collections", Some(&reader), false, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "GET", "/api/settings/home", Some(&reader), false, None).await.0, StatusCode::OK);
        // Editor edits reference data, not settings.
        assert_eq!(
            call(&app, "POST", "/api/glossary", Some(&editor), true, Some(serde_json::json!({"slug":"testterm","term":"Test","definition":"y"}))).await.0,
            StatusCode::CREATED
        );
        assert_eq!(call(&app, "POST", "/api/settings/reset", Some(&editor), true, Some(serde_json::json!({}))).await.0, StatusCode::FORBIDDEN);
        // Admin reaches settings.
        assert_eq!(call(&app, "GET", "/api/settings/collections", Some(&admin), false, None).await.0, StatusCode::OK);
        // Other user's entry by id: 404, no existence leak.
        let editor_entry_id: i64 = sqlx::query_scalar("SELECT id FROM log_entries WHERE station='VE3EDIT'")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(
            call(&app, "GET", &format!("/api/log/{editor_entry_id}"), Some(&reader), false, None).await.0,
            StatusCode::NOT_FOUND
        );
    }


    /// Per-user home (Travis, 2026-12-19): personal home keyed on
    /// sub, instance default as fallback, repeater distances from
    /// the viewer's effective home, private default never leaks
    /// to anonymous visitors.
    #[tokio::test]
    async fn per_user_home_fallback_and_privacy() {
        let (app, pool) = auth_test_app(auth::AuthMode::Janus).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let reader2 = add_session(&pool, "reader2-sub", &["login", "read"]).await;
        let admin = add_session(&pool, "admin-sub", &["admin"]).await;
        let api_only = add_session(&pool, "api-sub", &["api"]).await;
        let ottawa = serde_json::json!({"label":"Ottawa default","latitude":45.4215,"longitude":-75.6972});
        let toronto = serde_json::json!({"label":"Toronto mine","latitude":43.6532,"longitude":-79.3832});

        // Only admin sets the instance default.
        assert_eq!(
            call(&app, "PUT", "/api/settings/home", Some(&reader), true, Some(ottawa.clone())).await.0,
            StatusCode::FORBIDDEN
        );
        let (status, body) = call(&app, "PUT", "/api/settings/home", Some(&admin), true, Some(ottawa)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"source\":\"default\"") && body.contains("\"is_public\":false"), "{body}");

        // Private default: anonymous gets null (no coordinates, no
        // label), api-only gets 403, personal users inherit it.
        let (status, body) = call(&app, "GET", "/api/settings/home", None, false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "null");
        assert_eq!(call(&app, "GET", "/api/settings/home", Some(&api_only), false, None).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&app, "GET", "/api/me/home", None, false, None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, "GET", "/api/me/home", Some(&api_only), false, None).await.0, StatusCode::FORBIDDEN);
        let (status, body) = call(&app, "GET", "/api/me/home", Some(&reader), false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(state["personal"].is_null(), "{body}");
        assert_eq!(state["effective"]["label"], "Ottawa default");
        assert_eq!(state["source"], "default");

        // Reader sets a personal home; nobody else's view changes,
        // including the admin's (default is not the admin's home).
        let (status, body) = call(&app, "PUT", "/api/me/home", Some(&reader), true, Some(toronto)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(state["personal"]["label"], "Toronto mine");
        assert_eq!(state["effective"]["label"], "Toronto mine");
        assert_eq!(state["source"], "personal");
        for session in [&reader2, &admin] {
            let (_, body) = call(&app, "GET", "/api/me/home", Some(session), false, None).await;
            let state: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert!(state["personal"].is_null(), "{body}");
            assert_eq!(state["effective"]["label"], "Ottawa default");
        }

        // Repeater distances/sorting use the viewer's effective
        // home: Toronto repeater nearest for reader, Ottawa
        // repeater nearest for reader2 on the default.
        for (slug, callsign, lat, lon) in [
            ("ve3ott", "VE3OTT", 45.4215, -75.6972),
            ("ve3tor", "VE3TOR", 43.6532, -79.3832),
        ] {
            sqlx::query(
                "INSERT INTO repeaters (slug, callsign, output_freq_hz, latitude, longitude) \
                 VALUES ($1, $2, 146940000, $3, $4)",
            )
            .bind(slug).bind(callsign).bind(lat).bind(lon)
            .execute(&pool).await.unwrap();
        }
        let (_, body) = call(&app, "GET", "/api/repeaters", Some(&reader), false, None).await;
        let rows: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(rows[0]["callsign"], "VE3TOR", "{body}");
        assert!(rows[0]["distance_km"].as_f64().unwrap() < 1.0, "{body}");
        let (_, body) = call(&app, "GET", "/api/repeaters", Some(&reader2), false, None).await;
        let rows: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(rows[0]["callsign"], "VE3OTT", "{body}");

        // Clearing the personal home falls back to the default.
        let (status, body) = call(&app, "DELETE", "/api/me/home", Some(&reader), true, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let state: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(state["personal"].is_null(), "{body}");
        assert_eq!(state["effective"]["label"], "Ottawa default");
        assert_eq!(state["source"], "default");

        // Admin may explicitly publish the default as an anonymous
        // reference point; only then does anonymous see it.
        let public = serde_json::json!({"label":"Ottawa default","latitude":45.4215,"longitude":-75.6972,"is_public":true});
        assert_eq!(
            call(&app, "PUT", "/api/settings/home", Some(&admin), true, Some(public)).await.0,
            StatusCode::OK
        );
        let (status, body) = call(&app, "GET", "/api/settings/home", None, false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Ottawa default") && body.contains("\"is_public\":true"), "{body}");
        // Repeaters themselves stay login-only regardless.
        assert_eq!(call(&app, "GET", "/api/repeaters", None, false, None).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn standalone_mode_is_all_open() {
        let (app, pool) = auth_test_app(auth::AuthMode::Standalone).await;
        sqlx::query(
            "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub) \
             VALUES ('2026-12-19T00:00:00Z', 7074000, 'VE3LOCAL', 'local')",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(call(&app, "GET", "/api/log", None, false, None).await.0, StatusCode::OK);
        assert_eq!(call(&app, "GET", "/api/settings/collections", None, false, None).await.0, StatusCode::OK);
        // Standalone personal home is the implicit local user's.
        let (status, body) = call(
            &app, "PUT", "/api/me/home", None, false,
            Some(serde_json::json!({"label":"Local","latitude":45.4215,"longitude":-75.6972})),
        ).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"source\":\"personal\""), "{body}");
        let (status, body) = call(&app, "GET", "/api/me", None, false, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("standalone"), "{body}");
    }


    /// Per-user theme preference (fleet theme harmonization,
    /// 2026-12-20): PUT /api/me/theme is Personal — any granted
    /// user stores their own light/dark, /api/me reports it back
    /// (null until set), other users are unaffected, anonymous is
    /// 401 and no-access 403, junk values are 400. Standalone's
    /// local user may store a 'local' row through the API (uniform
    /// with /api/me/home) even though the standalone UI itself is
    /// localStorage-only and never calls it.
    #[tokio::test]
    async fn per_user_theme_preference() {
        let (app, pool) = auth_test_app(auth::AuthMode::Janus).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let reader2 = add_session(&pool, "reader2-sub", &["login", "read"]).await;
        let api_only = add_session(&pool, "api-sub", &["api"]).await;
        let light = serde_json::json!({"theme": "light"});

        // Unset: /api/me theme is null (frontend keeps localStorage).
        let (status, body) = call(&app, "GET", "/api/me", Some(&reader), false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(me["theme"].is_null(), "{body}");
        // Anonymous /api/me: theme null too, never an error.
        let (_, body) = call(&app, "GET", "/api/me", None, false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(me["theme"].is_null() && me["user"].is_null(), "{body}");

        // Gating: anonymous 401, no-access (api-only) 403, CSRF applies.
        assert_eq!(
            call(&app, "PUT", "/api/me/theme", None, false, Some(light.clone())).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, "PUT", "/api/me/theme", Some(&api_only), true, Some(light.clone())).await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(&app, "PUT", "/api/me/theme", Some(&reader), false, Some(light.clone())).await.0,
            StatusCode::FORBIDDEN,
            "no CSRF header"
        );
        // Junk vocabulary is refused, nothing stored.
        let (status, body) = call(
            &app, "PUT", "/api/me/theme", Some(&reader), true,
            Some(serde_json::json!({"theme": "sepia"})),
        ).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

        // Reader picks light; /api/me now reports it, reader2's
        // preference is untouched (still null).
        let (status, body) = call(&app, "PUT", "/api/me/theme", Some(&reader), true, Some(light)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"theme\":\"light\""), "{body}");
        let (_, body) = call(&app, "GET", "/api/me", Some(&reader), false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["theme"], "light", "{body}");
        let (_, body) = call(&app, "GET", "/api/me", Some(&reader2), false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(me["theme"].is_null(), "{body}");

        // Toggling back upserts the same row.
        let (status, _) = call(
            &app, "PUT", "/api/me/theme", Some(&reader), true,
            Some(serde_json::json!({"theme": "dark"})),
        ).await;
        assert_eq!(status, StatusCode::OK);
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM user_preferences WHERE user_sub = 'reader-sub'",
        ).fetch_one(&pool).await.unwrap();
        assert_eq!(n, 1);

        // Standalone: endpoint works for the implicit local user.
        let (app, _pool) = auth_test_app(auth::AuthMode::Standalone).await;
        let (status, body) = call(
            &app, "PUT", "/api/me/theme", None, false,
            Some(serde_json::json!({"theme": "light"})),
        ).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (_, body) = call(&app, "GET", "/api/me", None, false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["theme"], "light", "{body}");
    }


    /// Backend wizard gating (Travis, 2026-12-19): Settings page,
    /// standalone can do it (single local user), Janus mode
    /// requires the app admin role — anonymous/read/edit denied.
    #[tokio::test]
    async fn backend_wizard_gating_standalone_and_janus() {
        let target_path = std::env::temp_dir().join(format!(
            "bandscope-wizard-test-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&target_path);
        let target = serde_json::json!({
            "target": { "kind": "sqlite", "sqlite_path": target_path.display().to_string() }
        });

        // Standalone: the implicit local user reaches status,
        // test-connect and migrate with no session at all.
        let (app, pool) = auth_test_app(auth::AuthMode::Standalone).await;
        // A row in the source, so the migrated target is genuinely
        // non-empty for the WIPE-guard checks below.
        sqlx::query(
            "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub) \
             VALUES ('2026-12-19T00:00:00Z', 7074000, 'VE3ABC', 'local')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let (status, body) = call(&app, "GET", "/api/settings/backend", None, false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"backend\":\"sqlite\""), "{body}");
        assert_eq!(
            call(&app, "POST", "/api/settings/backend/test", None, false, Some(target.clone())).await.0,
            StatusCode::OK
        );
        let (status, body) = call(
            &app, "POST", "/api/settings/backend/migrate", None, false, Some(target.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("DATABASE_URL=sqlite://"), "{body}");
        assert!(body.contains("does not write .env"), "{body}");

        // Janus mode: anonymous 401, read/edit 403, admin allowed.
        let (app, pool, backend_state) =
            auth_test_app_with_backend(auth::AuthMode::Janus, "http://janus.test").await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;
        let editor = add_session(&pool, "editor-sub", &["login", "read", "edit"]).await;
        let admin = add_session(&pool, "admin-sub", &["admin"]).await;
        for (method, uri) in [
            ("GET", "/api/settings/backend"),
            ("POST", "/api/settings/backend/test"),
            ("POST", "/api/settings/backend/migrate"),
        ] {
            assert_eq!(
                call(&app, method, uri, None, false, Some(target.clone())).await.0,
                StatusCode::UNAUTHORIZED,
                "anon {method} {uri}"
            );
            for (who, session) in [("reader", &reader), ("editor", &editor)] {
                assert_eq!(
                    call(&app, method, uri, Some(session), true, Some(target.clone())).await.0,
                    StatusCode::FORBIDDEN,
                    "{who} {method} {uri}"
                );
            }
        }
        // Admin: status + test-connect OK; CSRF still applies.
        assert_eq!(
            call(&app, "GET", "/api/settings/backend", Some(&admin), false, None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, "POST", "/api/settings/backend/test", Some(&admin), false, Some(target.clone())).await.0,
            StatusCode::FORBIDDEN,
            "admin without CSRF header"
        );
        assert_eq!(
            call(&app, "POST", "/api/settings/backend/test", Some(&admin), true, Some(target.clone())).await.0,
            StatusCode::OK
        );
        // The standalone run above populated the target: migrating
        // into it now needs the typed WIPE confirmation.
        let (status, body) = call(
            &app, "POST", "/api/settings/backend/migrate", Some(&admin), true, Some(target.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains("non-empty"), "{body}");
        let mut wipe_body = target.clone();
        wipe_body["wipe"] = serde_json::json!(true);
        let (status, body) = call(
            &app, "POST", "/api/settings/backend/migrate", Some(&admin), true, Some(wipe_body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.contains("type WIPE"), "{body}");
        wipe_body["confirm"] = serde_json::json!("WIPE");
        let (status, body) = call(
            &app, "POST", "/api/settings/backend/migrate", Some(&admin), true, Some(wipe_body),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // Maintenance mode: writes 503, reads + status poll live.
        backend_state
            .maintenance
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            call(&app, "POST", "/api/log", Some(&admin), true,
                 Some(serde_json::json!({"heard_at":"2026-12-19T01:00:00Z","freq_hz":7074000}))).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            call(&app, "GET", "/api/allocations", None, false, None).await.0,
            StatusCode::OK
        );
        let (status, body) =
            call(&app, "GET", "/api/settings/backend", Some(&admin), false, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"maintenance\":true"), "{body}");
        backend_state
            .maintenance
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Anonymous public read must be clean: public pages fetch
    /// personal data only through the auth-gated helpers, never
    /// /api/log directly (Travis screenshot 2026-12-19: red 401
    /// banner on the Spectrum Explorer home page). Personal
    /// pages wait for auth state before fetching.
    #[test]
    fn public_pages_do_not_fetch_personal_data_anonymously() {
        let home = include_str!("../web/src/routes/+page.svelte");
        let regions = include_str!("../web/src/routes/regions/+page.svelte");
        for (name, page) in [("home", home), ("regions", regions)] {
            assert!(page.contains("fetchPersonalLog()"), "{name} must use gated log fetch");
            assert!(!page.contains("fetchLog("), "{name} must not fetch /api/log directly");
        }
        let api = include_str!("../web/src/lib/api.ts");
        assert!(api.contains("canUsePersonal()"), "gated helpers check personal access");
        for (name, page) in [
            ("settings", include_str!("../web/src/routes/settings/+page.svelte")),
            ("repeaters", include_str!("../web/src/routes/repeaters/+page.svelte")),
            ("logbook", include_str!("../web/src/routes/logbook/+page.svelte")),
            ("clubs", include_str!("../web/src/routes/clubs/+page.svelte")),
        ] {
            assert!(page.contains("ensureAuth()"), "{name} waits for auth before fetching");
        }
        // Settings side-panel nav (Janus profile pattern): every
        // card is a hash-deep-linked section, and non-admins get
        // the wall instead of panels.
        let settings = include_str!("../web/src/routes/settings/+page.svelte");
        for id in [
            "home", "collections", "notable", "glossary", "repeaters", "codes", "links",
            "database",
        ] {
            assert!(
                settings.contains(&format!("id: '{id}'")),
                "settings section {id} in side nav"
            );
            assert!(
                settings.contains(&format!("settings-panel-{id}")),
                "settings panel {id} present"
            );
        }
        assert!(settings.contains("sectionFromHash()"), "hash deep-links select section");
        assert!(settings.contains("Admin role required"), "non-admin wall, not broken panels");
        // Per-user home: chip link, own page, repeaters inline
        // edit, Settings holds only the labelled default, regions
        // pins the effective home, api talks to /api/me/home.
        let chip = include_str!("../web/src/lib/UserChip.svelte");
        assert!(chip.contains("My home location"), "chip links to personal home");
        let my_home = include_str!("../web/src/routes/home/+page.svelte");
        assert!(my_home.contains("ensureAuth()"), "my home waits for auth");
        assert!(my_home.contains("inheriting the instance default"), "fallback labelled");
        let repeaters = include_str!("../web/src/routes/repeaters/+page.svelte");
        assert!(repeaters.contains("Edit my home location"), "repeaters inline home edit");
        assert!(settings.contains("Default home location"), "settings default labelled");
        assert!(regions.contains("fetchHome()"), "regions uses effective home");
        assert!(regions.contains("kind: 'home'"), "regions home pin");
        assert!(api.contains("/api/me/home"), "personal home API wired");
    }

    /// No-access UX: a Janus user authenticated but granted no
    /// Bandscope role (or only `api`) is not anonymous and not an
    /// error — /api/me says has_access=false with their identity,
    /// public reference reads still work, personal/settings/clubs/
    /// logbook answer 403 with the plain-language reason, and the
    /// frontend renders the dedicated NoAccess state on every
    /// gated page instead of empty pages or 401 banners.
    #[tokio::test]
    async fn no_access_user_me_public_reads_and_gated_403s() {
        let (app, pool) = auth_test_app(auth::AuthMode::Janus).await;
        let nobody = add_session(&pool, "nobody-sub", &[]).await;
        let api_only = add_session(&pool, "api-sub", &["api"]).await;
        let reader = add_session(&pool, "reader-sub", &["login", "read"]).await;

        for session in [&nobody, &api_only] {
            let (status, body) = call(&app, "GET", "/api/me", Some(session), false, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let me: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(me["app_name"], "Bandscope", "{body}");
            assert_eq!(me["has_access"], false, "{body}");
            assert!(me["user"]["username"].is_string(), "{body}");
            // Public reference reads still work.
            for uri in ["/api/allocations", "/api/glossary", "/api/modes"] {
                assert_eq!(call(&app, "GET", uri, Some(session), false, None).await.0,
                           StatusCode::OK, "{uri}");
            }
            // Personal / settings / clubs / logbook: clear 403.
            for uri in ["/api/log", "/api/repeaters", "/api/me/home",
                        "/api/clubs", "/api/notifications", "/api/settings/collections"] {
                let (status, body) = call(&app, "GET", uri, Some(session), false, None).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{uri} {body}");
                assert!(body.contains("You have not been granted access to this application yet"),
                        "{uri} {body}");
            }
        }
        let (_, body) = call(&app, "GET", "/api/me", Some(&api_only), false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["roles"], serde_json::json!(["api"]), "{body}");

        // Granted and anonymous are distinct from no-access.
        let (_, body) = call(&app, "GET", "/api/me", Some(&reader), false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["has_access"], true, "{body}");
        assert_eq!(me["roles"], serde_json::json!(["login", "read"]), "{body}");
        let (_, body) = call(&app, "GET", "/api/me", None, false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["has_access"], false, "{body}");
        assert!(me["user"].is_null(), "{body}");

        // Standalone's implicit local user always has access.
        let (app, _pool) = auth_test_app(auth::AuthMode::Standalone).await;
        let (_, body) = call(&app, "GET", "/api/me", None, false, None).await;
        let me: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(me["has_access"], true, "{body}");
    }

    #[test]
    fn no_access_state_wired_into_every_gated_page() {
        let panel = include_str!("../web/src/lib/NoAccess.svelte");
        for needle in [
            "You have not been granted access to this application yet",
            "administrator must grant",
            "Open Janus",
            "Back to {appName}",
            "window.history.back()",
            "Log out / switch user",
            "public reference still works",
        ] {
            assert!(panel.contains(needle), "NoAccess panel: {needle}");
        }
        for (name, page) in [
            ("logbook", include_str!("../web/src/routes/logbook/+page.svelte")),
            ("repeaters", include_str!("../web/src/routes/repeaters/+page.svelte")),
            ("clubs", include_str!("../web/src/routes/clubs/+page.svelte")),
            ("club", include_str!("../web/src/routes/clubs/[slug]/+page.svelte")),
            ("home", include_str!("../web/src/routes/home/+page.svelte")),
            ("settings", include_str!("../web/src/routes/settings/+page.svelte")),
        ] {
            assert!(page.contains("isNoAccess()") && page.contains("<NoAccess"),
                    "{name} shows the no-access state");
        }
        let layout = include_str!("../web/src/routes/+layout.svelte");
        assert!(layout.contains("no-access-banner"), "layout banner on public pages");
        let chip = include_str!("../web/src/lib/UserChip.svelte");
        assert!(chip.contains("no Bandscope access granted yet"), "chip explains, identity kept");
        let auth_ts = include_str!("../web/src/lib/auth.svelte.ts");
        assert!(auth_ts.contains("has_access"), "frontend reads backend has_access");
    }

    #[test]
    fn nginx_proxies_every_backend_route_prefix() {
        let main = include_str!("main.rs");
        let auth = include_str!("auth.rs");
        let clubs = include_str!("clubs.rs");
        let logbook_api = include_str!("logbook_api.rs");
        let notifications = include_str!("notifications.rs");
        let backend = include_str!("backend.rs");
        let nginx = include_str!("../docker/nginx.conf");
        let mut prefixes = std::collections::BTreeSet::new();
        for src in [main, auth, clubs, logbook_api, notifications, backend] {
            for cap in src.match_indices(".route(\"") {
                let rest = &src[cap.0 + 8..];
                if let Some(end) = rest.find('"') {
                    let path = &rest[..end];
                    if let Some(first) = path.trim_start_matches('/').split('/').next() {
                        if !first.is_empty() {
                            prefixes.insert(first.to_string());
                        }
                    }
                }
            }
        }
        for prefix in &prefixes {
            assert!(
                nginx.contains(&format!("/{prefix}/")) || nginx.contains(&format!("({prefix}|")) || nginx.contains(&format!("|{prefix})")) || nginx.contains(&format!("|{prefix}|")),
                "nginx.conf does not proxy /{prefix}/ (route prefix from code)"
            );
        }
        // Back-channel logout rides the same /auth/ proxy: Janus
        // POSTs server-to-server to the web origin, nginx must
        // forward it to the api like the login callback.
        assert!(
            auth.contains(".route(\"/auth/backchannel-logout\""),
            "backchannel-logout route exists"
        );
        assert!(prefixes.contains("auth"), "auth prefix discovered from routes");
    }

    #[test]
    fn frontend_rechecks_auth_on_focus_and_visibility() {
        // After a Janus back-channel logout deletes the local
        // session, an already-open tab must notice without a
        // reload: auth state re-checks /api/me when the tab is
        // focused / becomes visible (throttled, deduped), and the
        // layout installs those listeners. The chip/nav derive
        // from auth.me, so replacing it drops gated UI.
        let auth_ts = include_str!("../web/src/lib/auth.svelte.ts");
        for needle in [
            "export function refreshMe",
            "installAuthRecheck",
            "addEventListener('focus'",
            "addEventListener('visibilitychange'",
            "visibilityState === 'visible'",
            "RECHECK_THROTTLE_MS",
            "fetch('/api/me')",
        ] {
            assert!(auth_ts.contains(needle), "auth.svelte.ts missing {needle}");
        }
        let layout = include_str!("../web/src/routes/+layout.svelte");
        assert!(
            layout.contains("installAuthRecheck()"),
            "layout installs the auth re-check listeners"
        );
    }
}
