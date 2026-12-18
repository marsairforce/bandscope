//! Propagation guidance: local solar geometry, the bundled SILSO
//! sunspot-number history, and current NOAA SWPC space-weather
//! indices. Current data is fetched server-side and cached; when the
//! network is unavailable the API says so plainly and still returns
//! the bundled history (offline bootstrap is a stated value).

use serde::Serialize;
use std::sync::{Mutex, OnceLock};

pub const SUNSPOTS_EMBEDDED: &str = include_str!("../data/sunspots.csv");
pub const SILSO_URL: &str = "https://www.sidc.be/SILSO/DATA/SN_m_tot_V2.0.csv";
const NOAA_F107_URL: &str = "https://services.swpc.noaa.gov/products/summary/10cm-flux.json";
const NOAA_KP_1M_URL: &str = "https://services.swpc.noaa.gov/json/planetary_k_index_1m.json";
const NOAA_KP_3H_URL: &str = "https://services.swpc.noaa.gov/products/noaa-planetary-k-index.json";
const NOAA_SOLAR_CYCLE_URL: &str =
    "https://services.swpc.noaa.gov/json/solar-cycle/observed-solar-cycle-indices.json";
const CACHE_SECONDS: i64 = 15 * 60;

// ---------- sunspot history ----------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SunspotMonth {
    pub year: i32,
    pub month: u32,
    pub value: f64,
    pub definitive: bool,
}

/// Parse Bandscope's bundled CSV (comments + header + comma rows).
pub fn parse_sunspots_csv(text: &str) -> anyhow::Result<Vec<SunspotMonth>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("year,") {
            continue;
        }
        let p: Vec<&str> = line.split(',').collect();
        if p.len() != 4 {
            anyhow::bail!("bad sunspots.csv row: {line}");
        }
        out.push(SunspotMonth {
            year: p[0].trim().parse()?,
            month: p[1].trim().parse()?,
            value: p[2].trim().parse()?,
            definitive: p[3].trim() == "1",
        });
    }
    if out.is_empty() {
        anyhow::bail!("sunspots.csv has no data rows");
    }
    Ok(out)
}

/// Transform SILSO's semicolon file into Bandscope's credited CSV.
/// `retrieved` is an ISO date supplied by the caller.
pub fn silso_to_csv(text: &str, retrieved: &str) -> anyhow::Result<String> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let p: Vec<&str> = line.split(';').map(str::trim).collect();
        if p.len() < 7 || p[0].parse::<i32>().is_err() {
            continue;
        }
        rows.push(SunspotMonth {
            year: p[0].parse()?,
            month: p[1].parse()?,
            value: p[3].parse()?,
            definitive: p[6] == "1",
        });
    }
    if rows.len() < 3000 {
        anyhow::bail!("SILSO response had only {} monthly rows", rows.len());
    }
    let mut out = String::new();
    out.push_str("# Monthly mean total International Sunspot Number, version 2.0.\n");
    out.push_str("# Source: WDC-SILSO, Royal Observatory of Belgium, Brussels; DOI: https://doi.org/10.24414/qnza-ac80\n");
    out.push_str(&format!("# Source file: {SILSO_URL}\n"));
    out.push_str(&format!(
        "# Retrieved: {retrieved}. Licence: CC BY-NC 4.0 (https://creativecommons.org/licenses/by-nc/4.0/); transformed to comma-separated year,month,sunspot_number,definitive.\n"
    ));
    out.push_str("year,month,sunspot_number,definitive\n");
    for r in rows {
        out.push_str(&format!(
            "{},{},{:.1},{}\n",
            r.year,
            r.month,
            r.value,
            if r.definitive { 1 } else { 0 }
        ));
    }
    Ok(out)
}

pub fn load_sunspots(dir: &std::path::Path) -> Vec<SunspotMonth> {
    let text = std::fs::read_to_string(dir.join("sunspots.csv"))
        .unwrap_or_else(|_| SUNSPOTS_EMBEDDED.to_string());
    parse_sunspots_csv(&text)
        .unwrap_or_else(|_| parse_sunspots_csv(SUNSPOTS_EMBEDDED).expect("bundled sunspots parse"))
}

/// ISO calendar date (UTC) for a Unix timestamp, for provenance lines.
pub fn iso_date(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    // Howard Hinnant's civil-from-days algorithm.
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

// ---------- solar geometry ----------

#[derive(Debug, Clone, Serialize)]
pub struct SolarState {
    pub at_unix: i64,
    pub latitude: f64,
    pub longitude: f64,
    pub elevation_deg: f64,
    pub azimuth_deg: f64,
    /// day | night | greyline (within an hour of sunrise/sunset)
    pub phase: String,
    pub is_day: bool,
    pub greyline: bool,
    pub sunrise_unix: Option<i64>,
    pub sunset_unix: Option<i64>,
}

fn julian_day(unix: i64) -> f64 {
    unix as f64 / 86_400.0 + 2_440_587.5
}

/// Approximate solar elevation/azimuth (NOAA solar calculator
/// formulae, good to a fraction of a degree — plenty for "which
/// bands now?"). Azimuth is clockwise from north.
pub fn solar_position(unix: i64, latitude: f64, longitude: f64) -> (f64, f64) {
    let jd = julian_day(unix);
    let t = (jd - 2_451_545.0) / 36_525.0; // Julian centuries
    let geom_mean_long = (280.46646 + t * (36_000.76983 + 0.0003032 * t)).rem_euclid(360.0);
    let mean_anomaly = 357.52911 + t * (35_999.05029 - 0.0001537 * t);
    let eccentricity = 0.016708634 - t * (0.000042037 + 0.0000001267 * t);
    let m = mean_anomaly.to_radians();
    let equation_of_center = (1.914602 - t * (0.004817 + 0.000014 * t)) * m.sin()
        + (0.019993 - 0.000101 * t) * (2.0 * m).sin()
        + 0.000289 * (3.0 * m).sin();
    let true_long = geom_mean_long + equation_of_center;
    let omega = 125.04 - 1934.136 * t;
    let apparent_long = true_long - 0.00569 - 0.00478 * omega.to_radians().sin();
    let mean_obliquity = 23.0
        + (26.0 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001813))) / 60.0) / 60.0;
    let obliquity = mean_obliquity + 0.00256 * omega.to_radians().cos();
    let declination =
        (obliquity.to_radians().sin() * apparent_long.to_radians().sin()).asin();
    let var_y = (obliquity.to_radians() / 2.0).tan().powi(2);
    let l0 = geom_mean_long.to_radians();
    let equation_of_time_min = 4.0
        * (var_y * (2.0 * l0).sin() - 2.0 * eccentricity * m.sin()
            + 4.0 * eccentricity * var_y * m.sin() * (2.0 * l0).cos()
            - 0.5 * var_y * var_y * (4.0 * l0).sin()
            - 1.25 * eccentricity * eccentricity * (2.0 * m).sin())
        .to_degrees();
    let utc_minutes = (unix.rem_euclid(86_400) as f64) / 60.0;
    let true_solar_time = (utc_minutes + equation_of_time_min + 4.0 * longitude).rem_euclid(1440.0);
    let mut hour_angle_deg = true_solar_time / 4.0;
    if hour_angle_deg < 0.0 {
        hour_angle_deg += 180.0;
    } else {
        hour_angle_deg -= 180.0;
    }
    let lat = latitude.to_radians();
    let ha = hour_angle_deg.to_radians();
    let cos_zenith = (lat.sin() * declination.sin() + lat.cos() * declination.cos() * ha.cos())
        .clamp(-1.0, 1.0);
    let zenith = cos_zenith.acos();
    let elevation = 90.0 - zenith.to_degrees();
    let azimuth = ((lat.sin() * zenith.cos() - declination.sin())
        / (lat.cos() * zenith.sin().max(1e-9)))
    .clamp(-1.0, 1.0)
    .acos()
    .to_degrees();
    let azimuth = if hour_angle_deg > 0.0 {
        (azimuth + 180.0).rem_euclid(360.0)
    } else {
        (540.0 - azimuth).rem_euclid(360.0)
    };
    (elevation, azimuth)
}

fn crossings(unix: i64, latitude: f64, longitude: f64, rising: bool) -> Vec<i64> {
    // Search ±18 h in 5-minute steps for -0.833° crossings
    // (upper limb + refraction), bisecting each to the minute.
    let threshold = -0.833;
    let mut out = Vec::new();
    let mut prev_t = unix - 18 * 3600;
    let mut prev_e = solar_position(prev_t, latitude, longitude).0;
    let mut t = prev_t + 300;
    while t <= unix + 18 * 3600 {
        let e = solar_position(t, latitude, longitude).0;
        let crossed = if rising {
            prev_e < threshold && e >= threshold
        } else {
            prev_e >= threshold && e < threshold
        };
        if crossed {
            let (mut lo, mut hi) = (prev_t, t);
            while hi - lo > 60 {
                let mid = (lo + hi) / 2;
                let me = solar_position(mid, latitude, longitude).0;
                if (me >= threshold) == rising {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            out.push(hi);
        }
        prev_t = t;
        prev_e = e;
        t += 300;
    }
    out
}

pub fn solar_state(unix: i64, latitude: f64, longitude: f64) -> SolarState {
    let (elevation_deg, azimuth_deg) = solar_position(unix, latitude, longitude);
    let is_day = elevation_deg > -0.833;
    // Current day cycle: by day, the sunrise behind us and sunset
    // ahead; by night, the sunset behind us and sunrise ahead.
    let pick = |times: Vec<i64>, past: bool| {
        if past {
            times.into_iter().filter(|t| *t <= unix).max()
        } else {
            times.into_iter().filter(|t| *t >= unix).min()
        }
    };
    let sunrise_unix = pick(crossings(unix, latitude, longitude, true), is_day);
    let sunset_unix = pick(crossings(unix, latitude, longitude, false), !is_day);
    let near = |t: Option<i64>| t.map(|t| (t - unix).abs() <= 3600).unwrap_or(false);
    let greyline = near(sunrise_unix) || near(sunset_unix);
    SolarState {
        at_unix: unix,
        latitude,
        longitude,
        elevation_deg,
        azimuth_deg,
        phase: if greyline {
            "greyline".into()
        } else if is_day {
            "day".into()
        } else {
            "night".into()
        },
        is_day,
        greyline,
        sunrise_unix,
        sunset_unix,
    }
}

// ---------- current space weather (NOAA SWPC) ----------

#[derive(Debug, Clone, Serialize, Default)]
pub struct CurrentConditions {
    /// F10.7 solar flux (SFI), solar flux units.
    pub sfi: Option<f64>,
    pub sfi_time: Option<String>,
    /// Latest monthly sunspot number (NOAA observed SWPC SSN).
    pub sunspot_number: Option<f64>,
    pub sunspot_month: Option<String>,
    /// Latest estimated planetary Kp (1-minute product).
    pub kp: Option<f64>,
    pub kp_time: Option<String>,
    /// Rolling 24 h mean of NOAA a-running (3-hour ap) values.
    pub a_index: Option<f64>,
    pub a_time: Option<String>,
    pub interpretation: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PropagationReport {
    pub sunspots: Vec<SunspotMonth>,
    pub sunspot_source: String,
    pub current: Option<CurrentConditions>,
    pub fetched_at_unix: Option<i64>,
    pub stale: bool,
    pub error: Option<String>,
}

fn json_f64(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

pub fn parse_noaa_f107(text: &str) -> anyhow::Result<(f64, String)> {
    let v: serde_json::Value = serde_json::from_str(text)?;
    let row = v
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| anyhow::anyhow!("empty F10.7 response"))?;
    Ok((
        row.get("flux")
            .and_then(json_f64)
            .ok_or_else(|| anyhow::anyhow!("F10.7 response has no flux"))?,
        row.get("time_tag")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
    ))
}

pub fn parse_noaa_kp_1m(text: &str) -> anyhow::Result<(f64, String)> {
    let v: serde_json::Value = serde_json::from_str(text)?;
    let row = v
        .as_array()
        .and_then(|a| a.last())
        .ok_or_else(|| anyhow::anyhow!("empty Kp response"))?;
    Ok((
        row.get("estimated_kp")
            .and_then(json_f64)
            .ok_or_else(|| anyhow::anyhow!("Kp response has no estimated_kp"))?,
        row.get("time_tag")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
    ))
}

/// Returns (latest Kp, rolling-24h A estimate, latest time tag).
pub fn parse_noaa_kp_3h(text: &str) -> anyhow::Result<(f64, f64, String)> {
    let v: serde_json::Value = serde_json::from_str(text)?;
    let rows = v
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow::anyhow!("empty planetary K response"))?;
    let last = rows.last().unwrap();
    let kp = last
        .get("Kp")
        .and_then(json_f64)
        .ok_or_else(|| anyhow::anyhow!("planetary K response has no Kp"))?;
    let recent: Vec<f64> = rows
        .iter()
        .rev()
        .take(8)
        .filter_map(|r| r.get("a_running").and_then(json_f64))
        .collect();
    if recent.is_empty() {
        anyhow::bail!("planetary K response has no a_running");
    }
    let a = recent.iter().sum::<f64>() / recent.len() as f64;
    Ok((
        kp,
        a,
        last.get("time_tag")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
    ))
}

pub fn parse_noaa_solar_cycle(text: &str) -> anyhow::Result<(f64, String)> {
    let v: serde_json::Value = serde_json::from_str(text)?;
    let rows = v
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow::anyhow!("empty solar-cycle response"))?;
    for row in rows.iter().rev() {
        let ssn = row
            .get("observed_swpc_ssn")
            .and_then(json_f64)
            .filter(|n| *n >= 0.0)
            .or_else(|| row.get("ssn").and_then(json_f64).filter(|n| *n >= 0.0));
        if let Some(ssn) = ssn {
            return Ok((
                ssn,
                row.get("time-tag")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string(),
            ));
        }
    }
    anyhow::bail!("solar-cycle response has no sunspot number")
}

pub fn interpret(c: &CurrentConditions) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(sfi) = c.sfi {
        out.push(if sfi >= 150.0 {
            format!("SFI {sfi:.0}: strong solar support — 15 m and 10 m are likely open in daylight.")
        } else if sfi >= 110.0 {
            format!("SFI {sfi:.0}: decent solar support — try 17/15 m by day, 20 m into the evening.")
        } else if sfi >= 85.0 {
            format!("SFI {sfi:.0}: modest solar support — 20 m by day, lower bands after dark.")
        } else {
            format!("SFI {sfi:.0}: quiet Sun — live on 40/31 m and below; high bands need luck or sporadic-E.")
        });
    }
    if let Some(kp) = c.kp {
        out.push(if kp >= 7.0 {
            format!("Kp {kp:.1}: severe geomagnetic storm — HF may be badly degraded, especially polar paths; aurora possible.")
        } else if kp >= 5.0 {
            format!("Kp {kp:.1}: geomagnetic storm — HF noisy/fluttery, polar paths poor; low bands may still work regionally.")
        } else if kp >= 3.0 {
            format!("Kp {kp:.1}: unsettled geomagnetic field — some fading and noise, especially at high latitude.")
        } else {
            format!("Kp {kp:.1}: quiet geomagnetic field — kind conditions for HF.")
        });
    }
    if let Some(a) = c.a_index {
        if a >= 50.0 {
            out.push(format!("A-index ~{a:.0}: stormy day overall; expect disturbed HF."));
        } else if a >= 20.0 {
            out.push(format!("A-index ~{a:.0}: active day; conditions may be patchy."));
        }
    }
    out
}

static CACHE: OnceLock<Mutex<Option<(i64, CurrentConditions)>>> = OnceLock::new();

async fn fetch_text(client: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "bandscope (personal radio reference)")
        .send()
        .await?;
    let status = response.status();
    let text = response.text().await?;
    if !status.is_success() {
        anyhow::bail!("{url}: HTTP {status}");
    }
    Ok(text)
}

async fn fetch_current() -> anyhow::Result<CurrentConditions> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let (f107, kp1m, kp3h, cycle) = tokio::join!(
        fetch_text(&client, NOAA_F107_URL),
        fetch_text(&client, NOAA_KP_1M_URL),
        fetch_text(&client, NOAA_KP_3H_URL),
        fetch_text(&client, NOAA_SOLAR_CYCLE_URL),
    );
    let mut c = CurrentConditions::default();
    let mut errors = Vec::new();
    match f107.and_then(|t| parse_noaa_f107(&t)) {
        Ok((v, t)) => {
            c.sfi = Some(v);
            c.sfi_time = Some(t);
        }
        Err(e) => errors.push(format!("F10.7: {e:#}")),
    }
    match kp1m.and_then(|t| parse_noaa_kp_1m(&t)) {
        Ok((v, t)) => {
            c.kp = Some(v);
            c.kp_time = Some(t);
        }
        Err(e) => errors.push(format!("Kp: {e:#}")),
    }
    match kp3h.and_then(|t| parse_noaa_kp_3h(&t)) {
        Ok((kp, a, t)) => {
            if c.kp.is_none() {
                c.kp = Some(kp);
                c.kp_time = Some(t.clone());
            }
            c.a_index = Some(a);
            c.a_time = Some(t);
        }
        Err(e) => errors.push(format!("A-index: {e:#}")),
    }
    match cycle.and_then(|t| parse_noaa_solar_cycle(&t)) {
        Ok((v, t)) => {
            c.sunspot_number = Some(v);
            c.sunspot_month = Some(t);
        }
        Err(e) => errors.push(format!("sunspot number: {e:#}")),
    }
    if c.sfi.is_none() && c.kp.is_none() && c.a_index.is_none() && c.sunspot_number.is_none() {
        anyhow::bail!("NOAA SWPC unreachable ({})", errors.join("; "));
    }
    c.interpretation = interpret(&c);
    Ok(c)
}

/// Current conditions with a 15-minute in-process cache. On fetch
/// failure, stale cache is served and flagged; with no cache, the
/// caller still gets the bundled history and an honest error.
pub async fn report(dir: &std::path::Path) -> PropagationReport {
    let now = crate::overlay::now_unix();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let cached = cache.lock().unwrap().clone();
    if let Some((fetched, current)) = &cached {
        if now - fetched < CACHE_SECONDS {
            return PropagationReport {
                sunspots: load_sunspots(dir),
                sunspot_source: "WDC-SILSO monthly mean total sunspot number v2.0 (CC BY-NC 4.0)".into(),
                current: Some(current.clone()),
                fetched_at_unix: Some(*fetched),
                stale: false,
                error: None,
            };
        }
    }
    match fetch_current().await {
        Ok(current) => {
            *cache.lock().unwrap() = Some((now, current.clone()));
            PropagationReport {
                sunspots: load_sunspots(dir),
                sunspot_source: "WDC-SILSO monthly mean total sunspot number v2.0 (CC BY-NC 4.0)".into(),
                current: Some(current),
                fetched_at_unix: Some(now),
                stale: false,
                error: None,
            }
        }
        Err(e) => PropagationReport {
            sunspots: load_sunspots(dir),
            sunspot_source: "WDC-SILSO monthly mean total sunspot number v2.0 (CC BY-NC 4.0)".into(),
            current: cached.as_ref().map(|(_, c)| c.clone()),
            fetched_at_unix: cached.as_ref().map(|(t, _)| *t),
            stale: true,
            error: Some(format!("{e:#}")),
        },
    }
}

/// `bandscope fetch sunspots`: refresh data/sunspots.csv from SILSO.
pub async fn fetch_sunspots_cli(dir: &std::path::Path) -> anyhow::Result<i32> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let text = fetch_text(&client, SILSO_URL).await?;
    let csv = silso_to_csv(&text, &iso_date(crate::overlay::now_unix()))?;
    let rows = parse_sunspots_csv(&csv)?;
    std::fs::create_dir_all(dir)?;
    let path = dir.join("sunspots.csv");
    std::fs::write(&path, csv)?;
    let first = rows.first().unwrap();
    let last = rows.last().unwrap();
    println!(
        "fetched {} monthly sunspot numbers ({}-{:02} to {}-{:02}) from WDC-SILSO",
        rows.len(),
        first.year,
        first.month,
        last.year,
        last.month
    );
    println!("written to {} (CC BY-NC 4.0, credited in file header)", path.display());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-06-21T16:00:00Z and 2026-12-18T20:30:00Z.
    const SUMMER_NOON_UTC: i64 = 1_782_057_600;
    const WINTER_AFTERNOON_UTC: i64 = 1_797_625_800;

    #[test]
    fn solar_position_known_places() {
        // Ottawa (45.42, -75.70) near local solar noon on the June
        // solstice: Sun high in the south.
        let (elev, az) = solar_position(SUMMER_NOON_UTC, 45.4215, -75.6972);
        assert!((62.0..72.0).contains(&elev), "elev {elev}");
        assert!((130.0..180.0).contains(&az), "az {az}"); // late morning, south-east
        // Same place, December afternoon UTC = mid-afternoon local,
        // Sun low; a few hours later it is night.
        let state = solar_state(WINTER_AFTERNOON_UTC, 45.4215, -75.6972);
        assert!(state.elevation_deg < 15.0, "{}", state.elevation_deg);
        let night = solar_state(WINTER_AFTERNOON_UTC + 5 * 3600, 45.4215, -75.6972);
        assert!(!night.is_day, "{night:?}");
        assert_eq!(night.phase, "night");
        // Sunrise/sunset exist and bracket the day.
        let day = solar_state(SUMMER_NOON_UTC, 45.4215, -75.6972);
        assert!(day.is_day);
        assert!(day.sunrise_unix.unwrap() < SUMMER_NOON_UTC);
        assert!(day.sunset_unix.unwrap() > SUMMER_NOON_UTC);
        // Greyline: at the computed sunset instant.
        let sunset = day.sunset_unix.unwrap();
        assert!(solar_state(sunset, 45.4215, -75.6972).greyline);
        // Equator at equinox noon UTC, longitude 0: nearly overhead.
        let (elev, _) = solar_position(1_774_008_000, 0.0, 0.0); // 2026-03-20T12:00Z
        assert!(elev > 80.0, "elev {elev}");
    }

    #[test]
    fn sunspot_csv_parses_and_transforms() {
        let rows = parse_sunspots_csv(SUNSPOTS_EMBEDDED).unwrap();
        assert!(rows.len() > 3300, "{}", rows.len());
        assert_eq!((rows[0].year, rows[0].month), (1749, 1));
        assert!(rows.last().unwrap().year >= 2026);
        assert!(rows.iter().all(|r| (1..=12).contains(&r.month) && r.value >= 0.0));
        // SILSO transform round-trips through our parser.
        let mut silso = String::new();
        for i in 0..3100 {
            silso.push_str(&format!("{};{};{:.3}; 42.0; 1.0; 100;1\n", 1749 + i / 12, i % 12 + 1, 1749.0 + i as f64 / 12.0));
        }
        let csv = silso_to_csv(&silso, "2026-12-18").unwrap();
        assert!(csv.contains("WDC-SILSO"));
        assert!(csv.contains("Retrieved: 2026-12-18"));
        assert_eq!(parse_sunspots_csv(&csv).unwrap().len(), 3100);
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(WINTER_AFTERNOON_UTC), "2026-12-18");
    }

    #[test]
    fn noaa_fixtures_parse() {
        let (flux, time) =
            parse_noaa_f107(r#"[{"flux":86,"time_tag":"2026-12-17T20:00:00"}]"#).unwrap();
        assert_eq!(flux, 86.0);
        assert_eq!(time, "2026-12-17T20:00:00");
        let (kp, _) = parse_noaa_kp_1m(
            r#"[{"time_tag":"2026-12-18T20:26:00","kp_index":0,"estimated_kp":0.33,"kp":"0P"},{"time_tag":"2026-12-18T20:27:00","kp_index":0,"estimated_kp":0.0,"kp":"0Z"}]"#,
        )
        .unwrap();
        assert_eq!(kp, 0.0);
        let (kp, a, _) = parse_noaa_kp_3h(
            r#"[{"time_tag":"2026-12-18T00:00:00","Kp":0.33,"a_running":2,"station_count":7},{"time_tag":"2026-12-18T03:00:00","Kp":1.0,"a_running":4,"station_count":8},{"time_tag":"2026-12-18T06:00:00","Kp":1.67,"a_running":6,"station_count":8}]"#,
        )
        .unwrap();
        assert!((kp - 1.67).abs() < 0.001);
        assert!((a - 4.0).abs() < 0.001);
        let (ssn, month) = parse_noaa_solar_cycle(
            r#"[{"time-tag":"2026-10","ssn":45.7,"observed_swpc_ssn":61.71},{"time-tag":"2026-11","ssn":67.0,"observed_swpc_ssn":73.13}]"#,
        )
        .unwrap();
        assert!((ssn - 73.13).abs() < 0.001);
        assert_eq!(month, "2026-11");
        let c = CurrentConditions {
            sfi: Some(86.0),
            kp: Some(5.3),
            a_index: Some(55.0),
            ..Default::default()
        };
        let lines = interpret(&c);
        assert!(lines.iter().any(|l| l.contains("SFI 86")));
        assert!(lines.iter().any(|l| l.contains("geomagnetic storm")));
    }
}
