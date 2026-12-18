//! Bandscope API: spectrum allocations, SDR receiver presets, and a
//! station logbook. Rust (axum + sqlx/SQLite), following periodic-lab.
//!
//! Allocations and receivers are curated JSON in `data/`, upserted into
//! the database at startup (edit the JSON, restart, done). Logbook rows
//! are the user's own data and are never touched by seeding.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, sqlite::SqlitePoolOptions};
use std::net::SocketAddr;
use tower_http::cors::CorsLayer;

const ALLOCATIONS_JSON: &str = include_str!("../data/allocations.json");
const RECEIVERS_JSON: &str = include_str!("../data/receivers.json");
const SHORTWAVE_BANDS_JSON: &str = include_str!("../data/shortwave_bands.json");
const NOTABLE_JSON: &str = include_str!("../data/notable.json");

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
}

#[derive(Debug, Deserialize)]
struct AllocationSeed {
    name: String,
    lane: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
    #[serde(default)]
    modes: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    region: String,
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
}

#[derive(Debug, Deserialize)]
struct ReceiverSeed {
    name: String,
    #[serde(default)]
    notes: String,
    ranges: Vec<ReceiverRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
struct ShortwaveBand {
    id: i64,
    name: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
    mode: String,
    note: String,
}

#[derive(Debug, Deserialize)]
struct ShortwaveBandSeed {
    name: String,
    freq_low_hz: f64,
    freq_high_hz: f64,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    note: String,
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
    /// 'seed' (refreshed from data/notable.json at startup) or 'user'
    /// (created/edited via the future CRUD UI; never seed-refreshed).
    source: String,
    locked: i64,
}

#[derive(Debug, Deserialize)]
struct NotableSeed {
    slug: String,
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
        "SELECT id, name, lane, freq_low_hz, freq_high_hz, modes, description, region \
         FROM allocations ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_receivers(State(pool): State<SqlitePool>) -> ApiResult<Json<Vec<Receiver>>> {
    let rows = sqlx::query_as::<_, (i64, String, String, String)>(
        "SELECT id, name, notes, ranges_json FROM receivers ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    let receivers = rows
        .into_iter()
        .map(|(id, name, notes, ranges_json)| Receiver {
            id,
            name,
            notes,
            ranges: serde_json::from_str(&ranges_json).unwrap_or_default(),
        })
        .collect();
    Ok(Json(receivers))
}

async fn list_shortwave_bands(
    State(pool): State<SqlitePool>,
) -> ApiResult<Json<Vec<ShortwaveBand>>> {
    let rows = sqlx::query_as::<_, ShortwaveBand>(
        "SELECT id, name, freq_low_hz, freq_high_hz, mode, note \
         FROM shortwave_bands ORDER BY freq_low_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
}

async fn list_notable(
    State(pool): State<SqlitePool>,
) -> ApiResult<Json<Vec<NotableFrequency>>> {
    let rows = sqlx::query_as::<_, NotableFrequency>(
        "SELECT id, slug, name, freq_hz, mode, category, location, description, schedule, \
         source, locked FROM notable_frequencies ORDER BY freq_hz",
    )
    .fetch_all(&pool)
    .await?;
    Ok(Json(rows))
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
    Ok(())
}

const LOG_COLUMNS: &str =
    "id, heard_at, freq_hz, mode, station, rst, receiver, antenna, notes";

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
        "INSERT INTO log_entries (heard_at, freq_hz, mode, station, rst, receiver, antenna, notes) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&input.heard_at)
    .bind(input.freq_hz)
    .bind(&input.mode)
    .bind(&input.station)
    .bind(&input.rst)
    .bind(&input.receiver)
    .bind(&input.antenna)
    .bind(&input.notes)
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
         receiver = ?, antenna = ?, notes = ? WHERE id = ?",
    )
    .bind(&input.heard_at)
    .bind(input.freq_hz)
    .bind(&input.mode)
    .bind(&input.station)
    .bind(&input.rst)
    .bind(&input.receiver)
    .bind(&input.antenna)
    .bind(&input.notes)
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
    let mut out = String::from("id,heard_at,freq_hz,freq_mhz,mode,station,rst,receiver,antenna,notes\n");
    for e in rows {
        out.push_str(&format!(
            "{},{},{:.0},{:.6},{},{},{},{},{},{}\n",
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
        out.push_str(&adif_field("COMMENT", comment.trim()));
        out.push_str("<EOR>\n");
    }
    out
}

// ---------- seeding ----------

async fn seed(pool: &SqlitePool) -> anyhow::Result<()> {
    let allocations: Vec<AllocationSeed> = serde_json::from_str(ALLOCATIONS_JSON)?;
    for a in &allocations {
        sqlx::query(
            "INSERT INTO allocations (name, lane, freq_low_hz, freq_high_hz, modes, description, region) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(name) DO UPDATE SET lane = excluded.lane, \
               freq_low_hz = excluded.freq_low_hz, freq_high_hz = excluded.freq_high_hz, \
               modes = excluded.modes, description = excluded.description, region = excluded.region",
        )
        .bind(&a.name)
        .bind(&a.lane)
        .bind(a.freq_low_hz)
        .bind(a.freq_high_hz)
        .bind(&a.modes)
        .bind(&a.description)
        .bind(&a.region)
        .execute(pool)
        .await?;
    }
    let receivers: Vec<ReceiverSeed> = serde_json::from_str(RECEIVERS_JSON)?;
    for r in &receivers {
        sqlx::query(
            "INSERT INTO receivers (name, notes, ranges_json) VALUES (?, ?, ?) \
             ON CONFLICT(name) DO UPDATE SET notes = excluded.notes, ranges_json = excluded.ranges_json",
        )
        .bind(&r.name)
        .bind(&r.notes)
        .bind(serde_json::to_string(&r.ranges)?)
        .execute(pool)
        .await?;
    }
    let bands: Vec<ShortwaveBandSeed> = serde_json::from_str(SHORTWAVE_BANDS_JSON)?;
    for b in &bands {
        sqlx::query(
            "INSERT INTO shortwave_bands (name, freq_low_hz, freq_high_hz, mode, note) \
             VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(name) DO UPDATE SET freq_low_hz = excluded.freq_low_hz, \
               freq_high_hz = excluded.freq_high_hz, mode = excluded.mode, note = excluded.note",
        )
        .bind(&b.name)
        .bind(b.freq_low_hz)
        .bind(b.freq_high_hz)
        .bind(&b.mode)
        .bind(&b.note)
        .execute(pool)
        .await?;
    }
    let notable: Vec<NotableSeed> = serde_json::from_str(NOTABLE_JSON)?;
    for n in &notable {
        // CRUD-ready reconciliation: seed refresh only touches rows
        // still marked source='seed' and unlocked. A row the user has
        // edited (source='user') or locked keeps their version; a
        // seed slug the user deleted outright would be re-inserted,
        // which the future CRUD UI can prevent by locking/tombstoning.
        sqlx::query(
            "INSERT INTO notable_frequencies \
               (slug, name, freq_hz, mode, category, location, description, schedule, source, locked) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'seed', 0) \
             ON CONFLICT(slug) DO UPDATE SET name = excluded.name, \
               freq_hz = excluded.freq_hz, mode = excluded.mode, \
               category = excluded.category, location = excluded.location, \
               description = excluded.description, schedule = excluded.schedule \
             WHERE notable_frequencies.source = 'seed' AND notable_frequencies.locked = 0",
        )
        .bind(&n.slug)
        .bind(&n.name)
        .bind(n.freq_hz)
        .bind(&n.mode)
        .bind(&n.category)
        .bind(&n.location)
        .bind(&n.description)
        .bind(&n.schedule)
        .execute(pool)
        .await?;
    }
    println!(
        "seeded {} allocations, {} receivers, {} shortwave bands, {} notable frequencies",
        allocations.len(),
        receivers.len(),
        bands.len(),
        notable.len()
    );
    Ok(())
}

// ---------- main ----------

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "sqlite://bandscope.db?mode=rwc".to_string());
    let bind_addr: SocketAddr = std::env::var("BIND_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:3000".to_string())
        .parse()?;

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    seed(&pool).await?;

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/allocations", get(list_allocations))
        .route("/api/receivers", get(list_receivers))
        .route("/api/shortwave-bands", get(list_shortwave_bands))
        .route("/api/notable", get(list_notable))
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
        }
    }

    #[test]
    fn csv_escapes_and_formats() {
        let csv = log_to_csv(&[entry()]);
        assert!(csv.starts_with("id,heard_at,"));
        assert!(csv.contains("7074000,7.074000,FT8,VE3ABC"));
        assert!(csv.contains("\"calling CQ, \"\"loud\"\"\""));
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
        assert!(adi.contains("<EOR>"));
    }

    #[test]
    fn bundled_data_parses_and_is_sane() {
        let allocations: Vec<AllocationSeed> = serde_json::from_str(ALLOCATIONS_JSON).unwrap();
        assert!(allocations.len() >= 60);
        for a in &allocations {
            assert!(a.freq_low_hz > 0.0 && a.freq_high_hz > a.freq_low_hz, "{}", a.name);
            assert!(
                ["amateur", "broadcast", "aviation_marine", "time_space", "utility"]
                    .contains(&a.lane.as_str()),
                "{}",
                a.name
            );
        }
        let receivers: Vec<ReceiverSeed> = serde_json::from_str(RECEIVERS_JSON).unwrap();
        assert!(!receivers.is_empty());
        for r in &receivers {
            assert!(!r.ranges.is_empty(), "{}", r.name);
        }
    }

    #[test]
    fn guide_data_parses_and_is_sane() {
        let bands: Vec<ShortwaveBandSeed> = serde_json::from_str(SHORTWAVE_BANDS_JSON).unwrap();
        assert_eq!(bands.len(), 13); // 120m..11m including 75m
        let allocations: Vec<AllocationSeed> = serde_json::from_str(ALLOCATIONS_JSON).unwrap();
        for b in &bands {
            assert!(b.freq_low_hz > 0.0 && b.freq_high_hz > b.freq_low_hz, "{}", b.name);
            assert!(!b.note.is_empty(), "{}", b.name);
            // Tile ranges must match the broadcast allocation of the
            // same meter band, so the guide and explorer agree.
            let alloc = allocations
                .iter()
                .find(|a| {
                    a.lane == "broadcast"
                        && a.freq_low_hz == b.freq_low_hz
                        && a.freq_high_hz == b.freq_high_hz
                })
                .unwrap_or_else(|| panic!("no matching broadcast allocation for {}", b.name));
            assert!(
                alloc.name.starts_with(&b.name.replace('m', " m")),
                "{} vs {}",
                b.name,
                alloc.name
            );
        }
        let notable: Vec<NotableSeed> = serde_json::from_str(NOTABLE_JSON).unwrap();
        assert!(notable.len() >= 24);
        let mut slugs: Vec<&str> = notable.iter().map(|n| n.slug.as_str()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), notable.len(), "slugs must be unique");
        for n in &notable {
            assert!(n.freq_hz > 0.0, "{}", n.slug);
            assert!(
                ["amateur", "time_space", "aviation_marine", "utility"].contains(&n.category.as_str()),
                "{}",
                n.slug
            );
            assert!(!n.description.is_empty(), "{}", n.slug);
        }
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
