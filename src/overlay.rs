//! Overlay data lifecycle for curated collections.
//!
//! The database is the working store. Files are import/export
//! artifacts moved deliberately:
//! - first run (empty table): load seed CSV + optional user overlay
//! - reload: explicit merge-with-preview from files into the DB
//! - export: write the DB back out as overlay (`*-user.csv`, gitignored)
//!   or into the seed file itself
//! - apply-overlay: flatten overlay into the seed file (CLI)
//!
//! Merge is by stable key, user layer wins, full-row overrides.
//! A tombstone row (`_deleted=1`) in the overlay hides a seed row.

use anyhow::{Context, bail};
use serde::Serialize;
use sqlx::Row as SqlxRow;
use crate::db::Pool;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Row = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy)]
pub struct CollectionDef {
    pub name: &'static str,
    pub table: &'static str,
    pub file: &'static str,
    pub key: &'static str,
    pub sort_column: &'static str,
    pub columns: &'static [&'static str],
    pub embedded: &'static str,
}

pub const COLLECTIONS: &[CollectionDef] = &[
    CollectionDef {
        name: "allocations",
        table: "allocations",
        file: "allocations.csv",
        key: "name",
        sort_column: "freq_low_hz",
        columns: &[
            "name",
            "lane",
            "freq_low_hz",
            "freq_high_hz",
            "modes",
            "description",
            "region",
        ],
        embedded: include_str!("../data/allocations.csv"),
    },
    CollectionDef {
        name: "receivers",
        table: "receivers",
        file: "receivers.csv",
        key: "name",
        sort_column: "name",
        columns: &["name", "notes", "ranges_json"],
        embedded: include_str!("../data/receivers.csv"),
    },
    CollectionDef {
        name: "shortwave_bands",
        table: "shortwave_bands",
        file: "shortwave_bands.csv",
        key: "name",
        sort_column: "freq_low_hz",
        columns: &[
            "name",
            "freq_low_hz",
            "freq_high_hz",
            "mode",
            "note",
            "day_rating",
            "night_rating",
            "propagation_note",
        ],
        embedded: include_str!("../data/shortwave_bands.csv"),
    },
    CollectionDef {
        name: "notable",
        table: "notable_frequencies",
        file: "notable.csv",
        key: "slug",
        sort_column: "freq_hz",
        columns: &[
            "slug",
            "name",
            "freq_hz",
            "mode",
            "category",
            "location",
            "description",
            "schedule",
            "latitude",
            "longitude",
            "retired_as_of",
        ],
        embedded: include_str!("../data/notable.csv"),
    },
    CollectionDef {
        name: "modes",
        table: "modes",
        file: "modes.csv",
        key: "slug",
        sort_column: "slug",
        columns: &[
            "slug",
            "name",
            "abbreviation",
            "category",
            "bandwidth",
            "where_used",
            "description",
            "demodulator",
            "notes",
        ],
        embedded: include_str!("../data/modes.csv"),
    },
    CollectionDef {
        name: "countries",
        table: "countries",
        file: "countries.csv",
        key: "code",
        sort_column: "code",
        columns: &["code", "name", "region", "regulator", "reference_url", "notes"],
        embedded: include_str!("../data/countries.csv"),
    },
    CollectionDef {
        name: "references",
        table: "external_references",
        file: "references.csv",
        key: "slug",
        sort_column: "slug",
        columns: &["slug", "title", "publisher", "url", "authority", "last_checked", "category"],
        embedded: include_str!("../data/references.csv"),
    },
    CollectionDef {
        // User-layer only: seed ships header-only (directory data may
        // not be bundled/redistributed); rows arrive by import/fetch.
        name: "repeaters",
        table: "repeaters",
        file: "repeaters.csv",
        key: "slug",
        sort_column: "output_freq_hz",
        columns: &[
            "slug",
            "callsign",
            "output_freq_hz",
            "offset_hz",
            "tone_hz",
            "mode",
            "city",
            "province_state",
            "country",
            "latitude",
            "longitude",
            "sponsor",
            "notes",
            "retired_as_of",
        ],
        embedded: include_str!("../data/repeaters.csv"),
    },
    CollectionDef {
        name: "codes",
        table: "codes",
        file: "codes.csv",
        key: "slug",
        sort_column: "sort_order",
        columns: &["slug", "kind", "code", "meaning", "detail", "sort_order"],
        embedded: include_str!("../data/codes.csv"),
    },
    CollectionDef {
        name: "glossary",
        table: "glossary",
        file: "glossary.csv",
        key: "slug",
        sort_column: "slug",
        columns: &["slug", "term", "category", "definition", "see_also"],
        embedded: include_str!("../data/glossary.csv"),
    },
];

pub fn collection(name: &str) -> Option<&'static CollectionDef> {
    COLLECTIONS.iter().find(|c| c.name == name)
}

pub fn data_dir() -> PathBuf {
    std::env::var("DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("data"))
}

pub fn overlay_file(def: &CollectionDef) -> String {
    def.file.replace(".csv", "-user.csv")
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------- CSV ----------

pub fn parse_csv(text: &str, def: &CollectionDef) -> anyhow::Result<Vec<Row>> {
    let records = parse_csv_records(text)?;
    let mut rows = Vec::new();
    let mut header: Option<Vec<String>> = None;
    for record in records {
        if record.len() == 1 && (record[0].trim().is_empty() || record[0].starts_with('#')) {
            continue;
        }
        match &header {
            None => header = Some(record),
            Some(h) => {
                let mut row = Row::new();
                for (i, col) in h.iter().enumerate() {
                    row.insert(col.clone(), record.get(i).cloned().unwrap_or_default());
                }
                for col in def.columns {
                    row.entry((*col).to_string()).or_default();
                }
                if row.get(def.key).map(|s| s.trim().is_empty()).unwrap_or(true) {
                    bail!("{}: row with empty key '{}'", def.file, def.key);
                }
                rows.push(normalize_row(def, row));
            }
        }
    }
    Ok(rows)
}

pub fn parse_csv_records(text: &str) -> anyhow::Result<Vec<Vec<String>>> {
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => in_quotes = false,
                _ => field.push(c),
            }
        } else {
            match c {
                '"' if field.is_empty() => in_quotes = true,
                ',' => record.push(std::mem::take(&mut field)),
                '\n' => {
                    record.push(std::mem::take(&mut field));
                    records.push(std::mem::take(&mut record));
                }
                '\r' => {}
                _ => field.push(c),
            }
        }
    }
    if in_quotes {
        bail!("unterminated quoted CSV field");
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    Ok(records)
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

pub fn write_csv(def: &CollectionDef, rows: &[Row], include_deleted: bool) -> String {
    let mut cols: Vec<&str> = def.columns.to_vec();
    if include_deleted {
        cols.push("_deleted");
    }
    let mut out = cols.join(",");
    out.push('\n');
    for row in sorted_rows(def, rows) {
        let fields: Vec<String> = cols
            .iter()
            .map(|c| csv_escape(row.get(*c).map(|s| s.as_str()).unwrap_or("")))
            .collect();
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

// ---------- row helpers ----------

pub fn format_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn normalize_row(def: &CollectionDef, mut row: Row) -> Row {
    for col in def.columns {
        if col.contains("hz") || *col == "latitude" || *col == "longitude" {
            if let Some(v) = row.get(*col).and_then(|s| s.parse::<f64>().ok()) {
                row.insert((*col).to_string(), format_num(v));
            }
        }
    }
    if def.name == "receivers" {
        if let Some(v) = row.get("ranges_json") {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(v) {
                row.insert("ranges_json".into(), parsed.to_string());
            }
        }
    }
    row
}

pub fn sorted_rows(def: &CollectionDef, rows: &[Row]) -> Vec<Row> {
    let mut out = rows.to_vec();
    out.sort_by(|a, b| {
        let av = a.get(def.sort_column).map(|s| s.as_str()).unwrap_or("");
        let bv = b.get(def.sort_column).map(|s| s.as_str()).unwrap_or("");
        let ord = match (av.parse::<f64>(), bv.parse::<f64>()) {
            (Ok(x), Ok(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            _ => av.cmp(bv),
        };
        ord.then_with(|| {
            a.get(def.key)
                .map(|s| s.as_str())
                .unwrap_or("")
                .cmp(b.get(def.key).map(|s| s.as_str()).unwrap_or(""))
        })
    });
    out
}

fn key_of<'a>(def: &CollectionDef, row: &'a Row) -> &'a str {
    row.get(def.key).map(|s| s.as_str()).unwrap_or("")
}

fn is_deleted(row: &Row) -> bool {
    matches!(
        row.get("_deleted").map(|s| s.as_str()),
        Some("1") | Some("true")
    )
}

/// Canonical comparison view: data columns + tombstone flag.
/// Origin (`_source`) and `locked` are bookkeeping, not data drift.
fn canonical(def: &CollectionDef, row: &Row) -> Row {
    let mut out = Row::new();
    for col in def.columns {
        out.insert(
            (*col).to_string(),
            row.get(*col).cloned().unwrap_or_default(),
        );
    }
    out.insert(
        "_deleted".into(),
        if is_deleted(row) { "1".into() } else { "0".into() },
    );
    normalize_row(def, out)
}

pub fn hash_rows(def: &CollectionDef, rows: &[Row]) -> String {
    // FNV-1a over the canonical CSV: a change detector, not security.
    let text = write_csv(
        def,
        &rows.iter().map(|r| canonical(def, r)).collect::<Vec<_>>(),
        true,
    );
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

// ---------- merge / diff / export derivation ----------

/// Merge seed + overlay by key; overlay (user layer) wins.
/// Tombstones stay in the merged set as deleted rows so the DB can
/// remember them; list endpoints filter them out.
pub fn merge_rows(def: &CollectionDef, seed: Vec<Row>, overlay: Vec<Row>) -> Vec<Row> {
    let mut map: BTreeMap<String, Row> = BTreeMap::new();
    for mut row in seed {
        row.insert("_source".into(), "seed".into());
        row.entry("_deleted".into()).or_insert_with(|| "0".into());
        map.insert(key_of(def, &row).to_string(), row);
    }
    for mut row in overlay {
        row.insert("_source".into(), "user".into());
        row.entry("_deleted".into()).or_insert_with(|| "0".into());
        map.insert(key_of(def, &row).to_string(), row);
    }
    sorted_rows(def, &map.into_values().collect::<Vec<_>>())
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Diff {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: usize,
}

impl Diff {
    pub fn changed(&self) -> usize {
        self.added.len() + self.updated.len() + self.removed.len()
    }
}

/// Diff `from` (current DB) to `to` (merged files): what reload would do.
pub fn diff_rows(def: &CollectionDef, from: &[Row], to: &[Row]) -> Diff {
    let from_map: BTreeMap<&str, Row> =
        from.iter().map(|r| (key_of(def, r), canonical(def, r))).collect();
    let to_map: BTreeMap<&str, Row> =
        to.iter().map(|r| (key_of(def, r), canonical(def, r))).collect();
    let mut diff = Diff::default();
    for (key, row) in &to_map {
        match from_map.get(key) {
            None => diff.added.push((*key).to_string()),
            Some(old) if old != row => diff.updated.push((*key).to_string()),
            Some(_) => diff.unchanged += 1,
        }
    }
    for key in from_map.keys() {
        if !to_map.contains_key(key) {
            diff.removed.push((*key).to_string());
        }
    }
    diff
}

/// Derive overlay rows from DB state relative to the seed file:
/// user-origin rows, tombstones, rows differing from seed, and
/// tombstones for seed rows missing from the DB entirely.
pub fn derive_overlay(def: &CollectionDef, db: &[Row], seed: &[Row]) -> Vec<Row> {
    let seed_map: BTreeMap<&str, Row> =
        seed.iter().map(|r| (key_of(def, r), canonical(def, r))).collect();
    let mut out = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for row in db {
        let key = key_of(def, row);
        seen.push(key);
        let differs = seed_map
            .get(key)
            .map(|s| *s != canonical(def, row))
            .unwrap_or(true);
        if row.get("_source").map(|s| s.as_str()) == Some("user") || is_deleted(row) || differs {
            let mut r = canonical(def, row);
            r.insert("_source".into(), "user".into());
            out.push(r);
        }
    }
    for (key, seed_row) in &seed_map {
        if !seen.contains(key) {
            let mut r = seed_row.clone();
            r.insert("_deleted".into(), "1".into());
            r.insert("_source".into(), "user".into());
            out.push(r);
        }
    }
    sorted_rows(def, &out)
}

// ---------- files ----------

pub fn read_seed_rows(dir: &Path, def: &CollectionDef) -> anyhow::Result<Vec<Row>> {
    let path = dir.join(def.file);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => def.embedded.to_string(), // bare binary / Docker fallback
    };
    parse_csv(&text, def).with_context(|| format!("parsing {}", path.display()))
}

pub fn read_overlay_rows(dir: &Path, def: &CollectionDef) -> anyhow::Result<Vec<Row>> {
    let path = dir.join(overlay_file(def));
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_csv(&text, def).with_context(|| format!("parsing {}", path.display())),
        Err(_) => Ok(Vec::new()),
    }
}

pub fn load_merged(dir: &Path, def: &CollectionDef) -> anyhow::Result<Vec<Row>> {
    Ok(merge_rows(
        def,
        read_seed_rows(dir, def)?,
        read_overlay_rows(dir, def)?,
    ))
}

fn write_file(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

// ---------- database ----------

fn get<'a>(row: &'a Row, col: &str) -> &'a str {
    row.get(col).map(|s| s.as_str()).unwrap_or("")
}
fn get_f64(row: &Row, col: &str) -> f64 {
    get(row, col).parse().unwrap_or(0.0)
}
fn get_opt_f64(row: &Row, col: &str) -> Option<f64> {
    get(row, col).trim().parse().ok()
}

pub async fn read_db_rows(pool: &Pool, def: &CollectionDef) -> anyhow::Result<Vec<Row>> {
    let mut rows = Vec::new();
    match def.name {
        "allocations" => {
            let db = sqlx::query_as::<_, (String, String, f64, f64, String, String, String, String, i64)>(
                "SELECT name, lane, freq_low_hz, freq_high_hz, modes, description, region, source, deleted FROM allocations",
            ).fetch_all(pool).await?;
            for (name, lane, lo, hi, modes, description, region, source, deleted) in db {
                rows.push(BTreeMap::from([
                    ("name".into(), name), ("lane".into(), lane),
                    ("freq_low_hz".into(), format_num(lo)), ("freq_high_hz".into(), format_num(hi)),
                    ("modes".into(), modes), ("description".into(), description),
                    ("region".into(), region), ("_source".into(), source),
                    ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "receivers" => {
            let db = sqlx::query_as::<_, (String, String, String, String, i64)>(
                "SELECT name, notes, ranges_json, source, deleted FROM receivers",
            ).fetch_all(pool).await?;
            for (name, notes, ranges, source, deleted) in db {
                rows.push(BTreeMap::from([
                    ("name".into(), name), ("notes".into(), notes),
                    ("ranges_json".into(), ranges), ("_source".into(), source),
                    ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "shortwave_bands" => {
            let db = sqlx::query_as::<_, (String, f64, f64, String, String, String, String, String, String, i64)>(
                "SELECT name, freq_low_hz, freq_high_hz, mode, note, day_rating, night_rating, propagation_note, source, deleted FROM shortwave_bands",
            ).fetch_all(pool).await?;
            for (name, lo, hi, mode, note, day_rating, night_rating, propagation_note, source, deleted) in db {
                rows.push(BTreeMap::from([
                    ("name".into(), name), ("freq_low_hz".into(), format_num(lo)),
                    ("freq_high_hz".into(), format_num(hi)), ("mode".into(), mode),
                    ("note".into(), note), ("day_rating".into(), day_rating),
                    ("night_rating".into(), night_rating),
                    ("propagation_note".into(), propagation_note),
                    ("_source".into(), source),
                    ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "notable" => {
            let db = sqlx::query_as::<_, (String, String, f64, String, String, String, String, String, Option<f64>, Option<f64>, Option<String>, String, i64, i64)>(
                "SELECT slug, name, freq_hz, mode, category, location, description, schedule, latitude, longitude, retired_as_of, source, locked, deleted FROM notable_frequencies",
            ).fetch_all(pool).await?;
            for (slug, name, freq, mode, category, location, description, schedule, latitude, longitude, retired_as_of, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("slug".into(), slug), ("name".into(), name),
                    ("freq_hz".into(), format_num(freq)), ("mode".into(), mode),
                    ("category".into(), category), ("location".into(), location),
                    ("description".into(), description), ("schedule".into(), schedule),
                    ("latitude".into(), latitude.map(format_num).unwrap_or_default()),
                    ("longitude".into(), longitude.map(format_num).unwrap_or_default()),
                    ("retired_as_of".into(), retired_as_of.unwrap_or_default()),
                    ("_source".into(), source), ("_locked".into(), locked.to_string()),
                    ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "modes" => {
            let db = sqlx::query_as::<_, (String, String, String, String, String, String, String, String, String, String, i64, i64)>(
                "SELECT slug, name, abbreviation, category, bandwidth, where_used, description, demodulator, notes, source, locked, deleted FROM modes",
            ).fetch_all(pool).await?;
            for (slug, name, abbreviation, category, bandwidth, where_used, description, demodulator, notes, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("slug".into(), slug), ("name".into(), name),
                    ("abbreviation".into(), abbreviation), ("category".into(), category),
                    ("bandwidth".into(), bandwidth), ("where_used".into(), where_used),
                    ("description".into(), description), ("demodulator".into(), demodulator),
                    ("notes".into(), notes), ("_source".into(), source),
                    ("_locked".into(), locked.to_string()), ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "countries" => {
            let db = sqlx::query_as::<_, (String, String, String, String, String, String, String, i64, i64)>(
                "SELECT code, name, region, regulator, reference_url, notes, source, locked, deleted FROM countries",
            ).fetch_all(pool).await?;
            for (code, name, region, regulator, reference_url, notes, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("code".into(), code), ("name".into(), name), ("region".into(), region),
                    ("regulator".into(), regulator), ("reference_url".into(), reference_url),
                    ("notes".into(), notes), ("_source".into(), source),
                    ("_locked".into(), locked.to_string()), ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "repeaters" => {
            // 17 columns exceeds sqlx tuple FromRow arity; read by name.
            let db = sqlx::query(
                "SELECT slug, callsign, output_freq_hz, offset_hz, tone_hz, mode, city, province_state, country, latitude, longitude, sponsor, notes, retired_as_of, source, locked, deleted FROM repeaters",
            ).fetch_all(pool).await?;
            for r in db {
                let opt_num = |v: Option<f64>| v.map(format_num).unwrap_or_default();
                rows.push(BTreeMap::from([
                    ("slug".into(), r.try_get::<String, _>("slug")?),
                    ("callsign".into(), r.try_get::<String, _>("callsign")?),
                    ("output_freq_hz".into(), format_num(r.try_get::<f64, _>("output_freq_hz")?)),
                    ("offset_hz".into(), format_num(r.try_get::<f64, _>("offset_hz")?)),
                    ("tone_hz".into(), opt_num(r.try_get::<Option<f64>, _>("tone_hz")?)),
                    ("mode".into(), r.try_get::<String, _>("mode")?),
                    ("city".into(), r.try_get::<String, _>("city")?),
                    ("province_state".into(), r.try_get::<String, _>("province_state")?),
                    ("country".into(), r.try_get::<String, _>("country")?),
                    ("latitude".into(), opt_num(r.try_get::<Option<f64>, _>("latitude")?)),
                    ("longitude".into(), opt_num(r.try_get::<Option<f64>, _>("longitude")?)),
                    ("sponsor".into(), r.try_get::<String, _>("sponsor")?),
                    ("notes".into(), r.try_get::<String, _>("notes")?),
                    ("retired_as_of".into(), r.try_get::<Option<String>, _>("retired_as_of")?.unwrap_or_default()),
                    ("_source".into(), r.try_get::<String, _>("source")?),
                    ("_locked".into(), r.try_get::<i64, _>("locked")?.to_string()),
                    ("_deleted".into(), r.try_get::<i64, _>("deleted")?.to_string()),
                ]));
            }
        }
        "codes" => {
            let db = sqlx::query_as::<_, (String, String, String, String, String, i64, String, i64, i64)>(
                "SELECT slug, kind, code, meaning, detail, sort_order, source, locked, deleted FROM codes",
            ).fetch_all(pool).await?;
            for (slug, kind, code, meaning, detail, sort_order, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("slug".into(), slug), ("kind".into(), kind), ("code".into(), code),
                    ("meaning".into(), meaning), ("detail".into(), detail),
                    ("sort_order".into(), sort_order.to_string()), ("_source".into(), source),
                    ("_locked".into(), locked.to_string()), ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "glossary" => {
            let db = sqlx::query_as::<_, (String, String, String, String, String, String, i64, i64)>(
                "SELECT slug, term, category, definition, see_also, source, locked, deleted FROM glossary",
            ).fetch_all(pool).await?;
            for (slug, term, category, definition, see_also, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("slug".into(), slug), ("term".into(), term),
                    ("category".into(), category), ("definition".into(), definition),
                    ("see_also".into(), see_also), ("_source".into(), source),
                    ("_locked".into(), locked.to_string()), ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        "references" => {
            let db = sqlx::query_as::<_, (String, String, String, String, String, String, String, String, i64, i64)>(
                "SELECT slug, title, publisher, url, authority, last_checked, category, source, locked, deleted FROM external_references",
            ).fetch_all(pool).await?;
            for (slug, title, publisher, url, authority, last_checked, category, source, locked, deleted) in db {
                rows.push(BTreeMap::from([
                    ("slug".into(), slug), ("title".into(), title),
                    ("publisher".into(), publisher), ("url".into(), url),
                    ("authority".into(), authority), ("last_checked".into(), last_checked),
                    ("category".into(), category),
                    ("_source".into(), source), ("_locked".into(), locked.to_string()),
                    ("_deleted".into(), deleted.to_string()),
                ]));
            }
        }
        other => bail!("unknown collection {other}"),
    }
    Ok(sorted_rows(
        def,
        &rows.into_iter().map(|r| normalize_row(def, r)).collect::<Vec<_>>(),
    ))
}

pub async fn replace_db_rows(
    pool: &Pool,
    def: &CollectionDef,
    rows: &[Row],
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(&format!("DELETE FROM {}", def.table))
        .execute(&mut *tx)
        .await?;
    for row in rows {
        let source = if get(row, "_source") == "user" { "user" } else { "seed" };
        let deleted = if is_deleted(row) { 1_i64 } else { 0 };
        match def.name {
            "allocations" => {
                sqlx::query("INSERT INTO allocations (name, lane, freq_low_hz, freq_high_hz, modes, description, region, source, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)")
                    .bind(get(row, "name")).bind(get(row, "lane"))
                    .bind(get_f64(row, "freq_low_hz")).bind(get_f64(row, "freq_high_hz"))
                    .bind(get(row, "modes")).bind(get(row, "description")).bind(get(row, "region"))
                    .bind(source).bind(deleted).execute(&mut *tx).await?;
            }
            "receivers" => {
                sqlx::query("INSERT INTO receivers (name, notes, ranges_json, source, deleted) VALUES ($1, $2, $3, $4, $5)")
                    .bind(get(row, "name")).bind(get(row, "notes")).bind(get(row, "ranges_json"))
                    .bind(source).bind(deleted).execute(&mut *tx).await?;
            }
            "shortwave_bands" => {
                let rating = |col: &str| {
                    let v = get(row, col).trim();
                    if ["poor", "fair", "good", "excellent"].contains(&v) { v } else { "fair" }
                };
                sqlx::query("INSERT INTO shortwave_bands (name, freq_low_hz, freq_high_hz, mode, note, day_rating, night_rating, propagation_note, source, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)")
                    .bind(get(row, "name")).bind(get_f64(row, "freq_low_hz"))
                    .bind(get_f64(row, "freq_high_hz")).bind(get(row, "mode")).bind(get(row, "note"))
                    .bind(rating("day_rating")).bind(rating("night_rating"))
                    .bind(get(row, "propagation_note"))
                    .bind(source).bind(deleted).execute(&mut *tx).await?;
            }
            "notable" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO notable_frequencies (slug, name, freq_hz, mode, category, location, description, schedule, latitude, longitude, retired_as_of, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)")
                    .bind(get(row, "slug")).bind(get(row, "name")).bind(get_f64(row, "freq_hz"))
                    .bind(get(row, "mode")).bind(get(row, "category")).bind(get(row, "location"))
                    .bind(get(row, "description")).bind(get(row, "schedule"))
                    .bind(get_opt_f64(row, "latitude")).bind(get_opt_f64(row, "longitude"))
                    .bind({ let v = get(row, "retired_as_of").trim(); if v.is_empty() { None } else { Some(v.to_string()) } })
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "modes" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO modes (slug, name, abbreviation, category, bandwidth, where_used, description, demodulator, notes, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)")
                    .bind(get(row, "slug")).bind(get(row, "name")).bind(get(row, "abbreviation"))
                    .bind(get(row, "category")).bind(get(row, "bandwidth")).bind(get(row, "where_used"))
                    .bind(get(row, "description")).bind(get(row, "demodulator")).bind(get(row, "notes"))
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "countries" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO countries (code, name, region, regulator, reference_url, notes, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)")
                    .bind(get(row, "code")).bind(get(row, "name")).bind(get(row, "region"))
                    .bind(get(row, "regulator")).bind(get(row, "reference_url")).bind(get(row, "notes"))
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "repeaters" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO repeaters (slug, callsign, output_freq_hz, offset_hz, tone_hz, mode, city, province_state, country, latitude, longitude, sponsor, notes, retired_as_of, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)")
                    .bind(get(row, "slug")).bind(get(row, "callsign"))
                    .bind(get_f64(row, "output_freq_hz")).bind(get_f64(row, "offset_hz"))
                    .bind(get_opt_f64(row, "tone_hz")).bind(get(row, "mode"))
                    .bind(get(row, "city")).bind(get(row, "province_state")).bind(get(row, "country"))
                    .bind(get_opt_f64(row, "latitude")).bind(get_opt_f64(row, "longitude"))
                    .bind(get(row, "sponsor")).bind(get(row, "notes"))
                    .bind({ let v = get(row, "retired_as_of").trim(); if v.is_empty() { None } else { Some(v.to_string()) } })
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "codes" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO codes (slug, kind, code, meaning, detail, sort_order, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)")
                    .bind(get(row, "slug")).bind(get(row, "kind")).bind(get(row, "code"))
                    .bind(get(row, "meaning")).bind(get(row, "detail"))
                    .bind(get(row, "sort_order").parse::<i64>().unwrap_or(0))
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "glossary" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO glossary (slug, term, category, definition, see_also, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
                    .bind(get(row, "slug")).bind(get(row, "term")).bind(get(row, "category"))
                    .bind(get(row, "definition")).bind(get(row, "see_also"))
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            "references" => {
                let locked: i64 = get(row, "_locked").parse().unwrap_or(0);
                sqlx::query("INSERT INTO external_references (slug, title, publisher, url, authority, last_checked, category, source, locked, deleted) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)")
                    .bind(get(row, "slug")).bind(get(row, "title")).bind(get(row, "publisher"))
                    .bind(get(row, "url")).bind(get(row, "authority")).bind(get(row, "last_checked"))
                    .bind({ let v = get(row, "category").trim(); if v.is_empty() { "regulators" } else { v } })
                    .bind(source).bind(locked).bind(deleted).execute(&mut *tx).await?;
            }
            other => bail!("unknown collection {other}"),
        }
    }
    tx.commit().await?;
    Ok(())
}

// ---------- collection state / dirty ----------

#[derive(Debug, Clone, Serialize)]
pub struct CollectionStatus {
    pub name: String,
    pub file: String,
    pub overlay_file: String,
    pub rows: usize,
    pub user_rows: usize,
    pub tombstoned: usize,
    pub differing_rows: usize,
    pub dirty: bool,
    pub last_export_unix: Option<i64>,
    pub last_reload_unix: Option<i64>,
}

async fn state_row(
    pool: &Pool,
    name: &str,
) -> anyhow::Result<(Option<i64>, Option<i64>, String)> {
    let row = sqlx::query_as::<_, (Option<i64>, Option<i64>, String)>(
        "SELECT last_export_unix, last_reload_unix, exported_hash FROM collection_state WHERE collection = $1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await?;
    Ok(row.unwrap_or((None, None, String::new())))
}

pub async fn touch_state(
    pool: &Pool,
    def: &CollectionDef,
    exported: bool,
    reloaded: bool,
) -> anyhow::Result<()> {
    let rows = read_db_rows(pool, def).await?;
    let hash = hash_rows(def, &rows);
    let now = now_unix();
    sqlx::query(
        "INSERT INTO collection_state (collection, last_export_unix, last_reload_unix, exported_hash) \
         VALUES ($1, $2, $3, $4) ON CONFLICT(collection) DO UPDATE SET \
           last_export_unix = COALESCE(excluded.last_export_unix, collection_state.last_export_unix), \
           last_reload_unix = COALESCE(excluded.last_reload_unix, collection_state.last_reload_unix), \
           exported_hash = excluded.exported_hash",
    )
    .bind(def.name)
    .bind(if exported { Some(now) } else { None })
    .bind(if reloaded { Some(now) } else { None })
    .bind(hash)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn status(pool: &Pool, dir: &Path, def: &CollectionDef) -> anyhow::Result<CollectionStatus> {
    let db = read_db_rows(pool, def).await?;
    let merged = load_merged(dir, def)?;
    let diff = diff_rows(def, &db, &merged);
    let (last_export, last_reload, exported_hash) = state_row(pool, def.name).await?;
    let hash_dirty = !exported_hash.is_empty() && exported_hash != hash_rows(def, &db);
    Ok(CollectionStatus {
        name: def.name.to_string(),
        file: def.file.to_string(),
        overlay_file: overlay_file(def),
        rows: db.iter().filter(|r| !is_deleted(r)).count(),
        user_rows: db.iter().filter(|r| get(r, "_source") == "user" && !is_deleted(r)).count(),
        tombstoned: db.iter().filter(|r| is_deleted(r)).count(),
        differing_rows: diff.changed(),
        dirty: diff.changed() > 0 || hash_dirty,
        last_export_unix: last_export,
        last_reload_unix: last_reload,
    })
}

// ---------- lifecycle operations ----------

/// First-run only: load seed+overlay into empty tables. Existing
/// tables are never touched at startup.
pub async fn seed_if_empty(pool: &Pool, dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut loaded = Vec::new();
    for def in COLLECTIONS {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {}", def.table))
            .fetch_one(pool)
            .await?;
        // An empty table that has been initialized before (state row
        // exists) stays empty: Reset of a header-only seed (repeaters)
        // must not resurrect the overlay on next startup.
        let initialized: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM collection_state WHERE collection = $1",
        )
        .bind(def.name)
        .fetch_one(pool)
        .await?;
        if count == 0 && initialized == 0 {
            let rows = load_merged(dir, def)?;
            replace_db_rows(pool, def, &rows).await?;
            touch_state(pool, def, false, true).await?;
            if !rows.is_empty() {
                loaded.push(format!("{} ({})", def.name, rows.len()));
            }
        }
    }
    Ok(loaded)
}

/// Reload target: fresh seed file, then overlay file, then the DB's
/// own user layer on top. Reload refreshes the seed layer *beneath*
/// copy-on-write overrides; unexported CRUD edits are never discarded
/// by a reload (Reset is the deliberate discard). Precedence:
/// seed file < overlay file < DB user rows.
pub async fn reload_target(
    pool: &Pool,
    dir: &Path,
    def: &CollectionDef,
) -> anyhow::Result<Vec<Row>> {
    let merged_files = load_merged(dir, def)?;
    let db = read_db_rows(pool, def).await?;
    let db_user: Vec<Row> = db
        .into_iter()
        .filter(|r| get(r, "_source") == "user" || is_deleted(r))
        .collect();
    Ok(merge_rows(def, merged_files, db_user))
}

pub async fn reload_preview(
    pool: &Pool,
    dir: &Path,
    def: &CollectionDef,
) -> anyhow::Result<Diff> {
    let db = read_db_rows(pool, def).await?;
    let target = reload_target(pool, dir, def).await?;
    Ok(diff_rows(def, &db, &target))
}

/// DB vs files as-is (what `check` reports): unexported user edits
/// count as differences here, unlike reload preview.
pub async fn check_diff(
    pool: &Pool,
    dir: &Path,
    def: &CollectionDef,
) -> anyhow::Result<Diff> {
    let db = read_db_rows(pool, def).await?;
    let merged = load_merged(dir, def)?;
    Ok(diff_rows(def, &db, &merged))
}

pub async fn reload(pool: &Pool, dir: &Path, def: &CollectionDef) -> anyhow::Result<Diff> {
    let diff = reload_preview(pool, dir, def).await?;
    let target = reload_target(pool, dir, def).await?;
    replace_db_rows(pool, def, &target).await?;
    touch_state(pool, def, false, true).await?;
    Ok(diff)
}

/// Destructive: seed file only, overlay ignored.
pub async fn reset(pool: &Pool, dir: &Path, def: &CollectionDef) -> anyhow::Result<usize> {
    let seed = read_seed_rows(dir, def)?;
    let rows = merge_rows(def, seed, Vec::new());
    let n = rows.len();
    replace_db_rows(pool, def, &rows).await?;
    touch_state(pool, def, false, true).await?;
    Ok(n)
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub collection: String,
    pub mode: String,
    pub path: String,
    pub rows_written: usize,
    #[serde(default)]
    pub skipped: bool,
}

pub async fn export(
    pool: &Pool,
    dir: &Path,
    def: &CollectionDef,
    mode: &str,
) -> anyhow::Result<ExportResult> {
    // Repeaters are user-layer only: never write them into the seed
    // file (directory data may not be redistributed). Bulk seed
    // exports skip the collection instead of failing the whole run.
    if def.name == "repeaters" && mode == "seed" {
        return Ok(ExportResult {
            collection: def.name.to_string(),
            mode: mode.to_string(),
            path: dir.join(def.file).display().to_string(),
            rows_written: 0,
            skipped: true,
        });
    }
    let db = read_db_rows(pool, def).await?;
    let (rows, path, include_deleted) = match mode {
        "overlay" => {
            let seed = read_seed_rows(dir, def)?;
            (
                derive_overlay(def, &db, &seed),
                dir.join(overlay_file(def)),
                true,
            )
        }
        "seed" => (
            db.iter().filter(|r| !is_deleted(r)).cloned().collect::<Vec<_>>(),
            dir.join(def.file),
            false,
        ),
        other => bail!("unknown export mode '{other}' (overlay|seed)"),
    };
    let n = rows.len();
    write_file(&path, &write_csv(def, &rows, include_deleted))?;
    touch_state(pool, def, true, false).await?;
    Ok(ExportResult {
        collection: def.name.to_string(),
        mode: mode.to_string(),
        path: path.display().to_string(),
        rows_written: n,
        skipped: false,
    })
}

/// Flatten overlay into the seed file: merged visible rows become the
/// new seed, overlay file removed, DB updated to match (all seed).
pub async fn apply_overlay(
    pool: &Pool,
    dir: &Path,
    def: &CollectionDef,
) -> anyhow::Result<ExportResult> {
    if def.name == "repeaters" {
        bail!(
            "repeaters are user-layer only and cannot be flattened into the seed file \
             (directory data may not be redistributed); export the overlay instead"
        );
    }
    // Export current DB state as overlay first, so GUI edits that were
    // never exported are included in the flatten.
    export(pool, dir, def, "overlay").await?;
    let merged = load_merged(dir, def)?;
    let visible: Vec<Row> = merged
        .iter()
        .filter(|r| !is_deleted(r))
        .map(|r| {
            let mut r = r.clone();
            r.insert("_source".into(), "seed".into());
            r.insert("_deleted".into(), "0".into());
            r
        })
        .collect();
    let path = dir.join(def.file);
    write_file(&path, &write_csv(def, &visible, false))?;
    let overlay_path = dir.join(overlay_file(def));
    if overlay_path.exists() {
        std::fs::remove_file(&overlay_path)?;
    }
    replace_db_rows(pool, def, &visible).await?;
    touch_state(pool, def, true, true).await?;
    Ok(ExportResult {
        collection: def.name.to_string(),
        mode: "apply-overlay".into(),
        path: path.display().to_string(),
        rows_written: visible.len(),
        skipped: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> &'static CollectionDef {
        collection("notable").unwrap()
    }

    fn row(slug: &str, name: &str, freq: &str) -> Row {
        BTreeMap::from([
            ("slug".into(), slug.into()),
            ("name".into(), name.into()),
            ("freq_hz".into(), freq.into()),
            ("mode".into(), "CW".into()),
            ("category".into(), "utility".into()),
            ("location".into(), "".into()),
            ("description".into(), "d".into()),
            ("schedule".into(), "".into()),
            ("latitude".into(), "".into()),
            ("longitude".into(), "".into()),
            ("retired_as_of".into(), "".into()),
        ])
    }

    #[test]
    fn csv_round_trip_with_quotes() {
        let text = "slug,name,freq_hz,mode,category,location,description,schedule,latitude,longitude,retired_as_of\n\
                    a,\"Name, with comma\",100,CW,utility,\"Here, there\",\"say \"\"hi\"\"\",,45.295,-75.758,\n";
        let rows = parse_csv(text, def()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["name"], "Name, with comma");
        assert_eq!(rows[0]["description"], "say \"hi\"");
        let out = write_csv(def(), &rows, false);
        assert_eq!(parse_csv(&out, def()).unwrap(), rows);
    }

    #[test]
    fn overlay_merge_add_override_tombstone() {
        let seed = vec![row("a", "Alpha", "100"), row("b", "Beta", "200")];
        let mut edited = row("a", "Alpha edited", "100");
        edited.insert("_deleted".into(), "0".into());
        let mut tomb = row("b", "Beta", "200");
        tomb.insert("_deleted".into(), "1".into());
        let added = row("c", "Gamma", "300");
        let merged = merge_rows(def(), seed, vec![edited, tomb, added]);
        assert_eq!(merged.len(), 3);
        let by_slug: BTreeMap<_, _> = merged.iter().map(|r| (r["slug"].as_str(), r)).collect();
        assert_eq!(by_slug["a"]["name"], "Alpha edited");
        assert_eq!(by_slug["a"]["_source"], "user");
        assert_eq!(by_slug["b"]["_deleted"], "1");
        assert_eq!(by_slug["c"]["_source"], "user");
        // Undelete: overlay without the tombstone restores the seed row.
        let seed = vec![row("a", "Alpha", "100"), row("b", "Beta", "200")];
        let merged = merge_rows(def(), seed, vec![]);
        assert!(merged.iter().all(|r| r["_deleted"] == "0"));
    }

    #[test]
    fn derive_overlay_and_diff() {
        let seed = vec![row("a", "Alpha", "100"), row("b", "Beta", "200")];
        let mut db_a = row("a", "Alpha edited", "100");
        db_a.insert("_source".into(), "user".into());
        db_a.insert("_deleted".into(), "0".into());
        let mut db_c = row("c", "Gamma", "300");
        db_c.insert("_source".into(), "user".into());
        db_c.insert("_deleted".into(), "0".into());
        // b missing from DB -> tombstone derived.
        let overlay = derive_overlay(def(), &[db_a, db_c], &seed);
        assert_eq!(overlay.len(), 3);
        assert!(overlay.iter().any(|r| r["slug"] == "b" && r["_deleted"] == "1"));
        let merged = merge_rows(def(), seed.clone(), overlay);
        let diff = diff_rows(def(), &seed, &merged);
        assert_eq!(diff.changed(), 3); // a updated, b tombstoned, c added
    }

    #[test]
    fn embedded_seed_files_parse() {
        for def in COLLECTIONS {
            let rows = parse_csv(def.embedded, def).unwrap();
            // repeaters seed is header-only by design (user-layer only)
            assert!(!rows.is_empty() || def.name == "repeaters", "{}", def.name);
            let mut keys: Vec<&str> = rows.iter().map(|r| key_of(def, r)).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), rows.len(), "{} keys unique", def.name);
        }
        assert_eq!(parse_csv(collection("notable").unwrap().embedded, def()).unwrap().len(), 34);
        assert_eq!(
            parse_csv(collection("allocations").unwrap().embedded, collection("allocations").unwrap())
                .unwrap()
                .len(),
            77
        );
    }
}
