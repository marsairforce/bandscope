# Bandscope

Interactive radio-spectrum explorer and station logbook: visualize spectrum
allocation from the lowest radio frequencies (ELF, 3 Hz) all the way to UHF
(3 GHz), tune a VFO across a logarithmic spectrum, see what your SDR can
actually receive, and keep a logbook of what you heard on which frequency.

Rust (axum, tokio, sqlx) backend and a SvelteKit frontend, dark theme —
the same stack and feel as [periodic-lab](https://github.com/marsairforce/periodic-lab).
SQLite for now; PostgreSQL later (see below).

## Prerequisites

- Rust (edition 2024 toolchain) and Node.js 20+
- Or just Docker (see [Docker](#docker))

## Setup

### 1. Configure

    cp .env.example .env

| Variable | Purpose |
|---|---|
| `DATABASE_URL` | `sqlite://bandscope.db?mode=rwc` (default if unset) |
| `BIND_ADDR` | API address, default `127.0.0.1:3000` |

### 2. Start the API (runs migrations and seeds on first start)

    cargo run

On startup this migrates the database and upserts the curated allocations
(`data/allocations.json`), SDR receiver presets (`data/receivers.json`),
shortwave broadcast meter bands (`data/shortwave_bands.json`) and notable
listening frequencies (`data/notable.json`). The files are embedded in the
binary at compile time: edit the JSON, rebuild, restart, and the reference
data updates. Your logbook rows are never touched by seeding, and notable
rows marked `source='user'` or `locked` (for the future CRUD/settings UI)
are never overwritten by seed refreshes.

### 3. Start the frontend

    cd web
    npm install
    npm run dev          # http://localhost:5173, proxies /api to :3000

## Pages

- `/` **Spectrum Explorer** — logarithmic spectrum, 3 Hz to 3 GHz, with an ITU
  band strip (ELF…UHF) and five service lanes: Amateur Radio, Broadcast,
  Aviation & Marine, Time/Weather/Space, Utility/ISM. Preset ranges
  (Full, ELF–LF, MF/AM, HF Shortwave, VHF, UHF), zoom buttons, scroll to
  zoom, drag to pan, click to tune the VFO. The VFO panel shows frequency,
  wavelength and ITU designation; pick a demodulator passband (CW 500 Hz,
  SSB 2.4 kHz, FT8 2.5 kHz, AM 6 kHz, FM 12.5/200 kHz) and an SDR receiver
  to overlay its coverage on the spectrum. Allocations covering the VFO
  frequency (plus nearby ones) are described below the spectrum, logged
  signals appear as markers, and **+ Log VFO Signal** opens the log form
  prefilled with the VFO frequency, mode and receiver.
- `/guide` **Shortwave Guide** — shortwave broadcast meter-band tiles
  (120 m–11 m, including 75 m; click one to open the Spectrum Explorer
  zoomed to that band), a filterable list of notable listening frequencies
  (time stations, FT8/WSPR watering holes, NAVTEX, weather satellites,
  beacons…) with **Tune Scope** and **+ Log Heard** actions, then the
  original guide text: getting started with SDR listening, what to hear
  where, propagation basics, antenna notes.
- `/logbook` **Station Logbook** — search/filter your entries, edit or
  delete them, export CSV or ADIF.
- `/bands` **Band Reference** — the full allocation list grouped by lane,
  searchable.

## API

| Endpoint | Returns / does |
|---|---|
| `GET /api/health` | `{ "status": "ok", ... }` |
| `GET /api/allocations` | curated allocations (name, lane, freq_low_hz, freq_high_hz, modes, description, region) |
| `GET /api/receivers` | SDR coverage presets (name, notes, ranges) |
| `GET /api/shortwave-bands` | broadcast meter bands for the guide tiles (name, freq range, mode, propagation note) |
| `GET /api/notable` | notable listening frequencies (slug, name, freq_hz, mode, category, location, description, schedule, source, locked) |
| `GET /api/log[?q=&mode=&freq_min=&freq_max=]` | logbook entries, newest first |
| `POST /api/log` | create an entry (`heard_at` RFC 3339, `freq_hz`, `mode`, `station`, `rst`, `receiver`, `antenna`, `notes`) |
| `GET /api/log/{id}` | one entry |
| `PUT /api/log/{id}` | replace an entry |
| `DELETE /api/log/{id}` | delete an entry |
| `GET /api/log/export.csv` | whole logbook as CSV |
| `GET /api/log/export.adi` | whole logbook as ADIF 3.1.0 (CALL, QSO_DATE, TIME_ON, FREQ in MHz, MODE, RST_RCVD, COMMENT) |

## Explorer deep links

The Spectrum Explorer accepts query parameters (all frequencies in Hz), so
guide tiles, notable frequencies, and your own bookmarks can link straight
to a tuned view:

    /?freq=7074000                          tune the VFO, default zoom window
    /?freq=7074000&low=7000000&high=7300000 tune + set the visible window
    /?freq=7074000&mode=FT8&station=FT8%20calling&log=1
                                            tune + open the log form prefilled

With only `freq`, the window spans half a decade (±0.25 in log10) around
it — wide enough to frame the containing band, tight enough to read.
Invalid values are ignored or clamped.

## Data and accuracy notes

- Allocations are hand-curated in `data/allocations.json` (77 entries): Schumann resonance and natural VLF emissions, SLF/VLF naval, NDBs,
  WWVB/DCF77/MSF, AM broadcast, every HF amateur band with Canadian /
  ITU Region 2 edges (80 m to 4.0 MHz, 40 m to 7.3 MHz, 2 m 144–148 MHz,
  70 cm 430–450 MHz, channelized 60 m), shortwave broadcast bands
  (120 m–11 m), WWV/WWVH and CHU (3.330/7.850/14.670 MHz) time stations,
  aviation and marine HF, CB, 6 m, FM broadcast, airband, APRS 144.390 MHz,
  marine VHF, Weatheradio/NOAA 162.4–162.55 MHz, 1.25 m, GMRS/FRS,
  33 cm/915 MHz ISM, ADS-B 1090 MHz, 23 cm and GPS L1.
- Well-known band edges are exact. Where a service is a collection of
  channels or sub-bands (aviation/marine HF, NDB range, naval VLF), the
  entry spans the region and the description says "approximate" rather
  than inventing precision. Natural phenomena (Schumann, whistlers,
  sferics) are marked as not-a-allocation in their descriptions.
- Notable frequencies are hand-curated in `data/notable.json` (34 entries:
  SAQ, WWVB/DCF77, NAVTEX, CHU and WWV, FT8/WSPR/CW calling frequencies,
  VOLMET and weather fax examples, APRS, ISS, NOAA APT satellites, ADS-B,
  GPS L1, ISM/LoRa…). Each has a stable `slug` and `source`/`locked`
  fields so a future CRUD/settings UI can let you add and edit entries
  without seed refreshes clobbering your changes. Schedules that vary
  (SAQ event days, satellite assignments, net times) say so.
- Receiver coverage in `data/receivers.json` is the manufacturers'
  headline tuning range (RTL-SDR Blog V4, Airspy HF+ Discovery,
  SDRplay RSPdx, HackRF One, plus a generic HF receiver). Real sensitivity
  varies a lot inside those ranges — the notes say so where it matters.
- This is a listening reference, not a regulatory document. For
  transmitting, your licence conditions and the official band plan win.

## PostgreSQL later

The schema and queries are kept portable (plain types, no SQLite-only
functions; logbook filtering is done in Rust at personal-logbook scale).
Moving to PostgreSQL means: enable sqlx's `postgres` feature, swap
`SqlitePool` for `PgPool`, give `id` columns an identity type in a new
migration set, and point `DATABASE_URL` at
`postgres://bandscope:…@localhost/bandscope`. The `ON CONFLICT … DO UPDATE`
upserts and `?`→`$n` placeholder change are the only query edits.

## Tests

    cargo test                 # export formats, bundled data sanity, filtering
    cd web && npm run check    # Svelte / TypeScript
    cd web && npm run build    # static SPA build

## Docker

Two containers: `api` (the Rust service) and `web` (nginx serving the
built SvelteKit app and proxying `/api` to `api`). The frontend is a
static single-page app, so there is no Node process at runtime.

```sh
docker compose up --build            # http://localhost:8080  (WEB_PORT=9000 to change)
```

- The API seeds allocations, receivers, meter bands and notable
  frequencies from the embedded `data/` on
  every start, so a fresh volume is immediately useful.
- The SQLite database lives in the `db` volume, so your logbook survives
  rebuilds. Back it up like any other database file.
- The api image runs as a non-root user; nginx serves hashed assets with
  immutable caching and the app shell with `no-cache`.

## Roadmap

- Import allocations from a maintained source (e.g. a curated CSV import
  subcommand like periodic-lab's importers) instead of hand-editing JSON.
- Propagation hints per band (day/night/season) and a grey-line indicator.
- Logbook statistics: bands/modes heard, first-heard dates, map of grids.
- Receiver control integration (rigctld / SDR software links) so clicking
  the spectrum tunes real hardware.
- PostgreSQL support when the logbook outgrows SQLite (it won't soon).
