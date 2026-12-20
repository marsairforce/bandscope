# Bandscope

Interactive radio-spectrum explorer and station logbook: visualize spectrum
allocation from the lowest radio frequencies (ELF, 3 Hz) all the way to UHF
(3 GHz), tune a VFO across a logarithmic spectrum, see what your SDR can
actually receive, and keep a logbook of what you heard on which frequency.

Rust (axum, tokio, sqlx) backend and a SvelteKit frontend, dark theme —
the same stack and feel as [periodic-lab](https://github.com/marsairforce/periodic-lab).
SQLite for now; PostgreSQL later (see below).

![Bandscope Spectrum Explorer: HF shortwave view (3–30 MHz) with the VFO tuned to 7.074 MHz FT8, service lanes for amateur, broadcast, aviation/marine and utility allocations, and RTL-SDR Blog V4 coverage overlay](docs/screenshot.png)

![Bandscope Shortwave Guide: broadcast meter-band tiles from 120m to 11m that zoom the spectrum explorer, above a filterable list of notable listening frequencies](docs/screenshot-guide.png)

Recurring design patterns across this and sibling apps are recorded in
[PATTERNS.md](PATTERNS.md).

![Bandscope ITU Regions page: dark mission-control world map with Region 2 (the Americas, Canada labelled) highlighted in cyan, Regions 1 and 3 dimmed](docs/screenshot-regions.png)

## Prerequisites

- Rust (edition 2024 toolchain) and Node.js 20+
- Or just Docker (see [Docker](#docker))

## Setup

### 1. Configure

    cp .env.example .env

| Variable | Purpose |
|---|---|
| `DATABASE_URL` | SQLite by default; `postgres://…` for your own PostgreSQL — see [Database backend](#database-backend-sqlite--postgresql) |
| `BANDSCOPE_DB_SCHEMA` | Postgres schema inside a shared database (e.g. `bandscope` in `app_dev`); empty = public |
| `BIND_ADDR` | API address, default `127.0.0.1:3000` |
| `DATA_DIR` | Seed/overlay CSV directory, default `data` |
| `AUTH_MODE` | `standalone` (default) or `janus` — see [Authentication](#authentication) |

### 2. Start the API (runs migrations and seeds on first start)

    cargo run

On first run (empty tables) this migrates the database and loads the
curated collections — allocations, SDR receiver presets, shortwave meter
bands, notable frequencies, modes, countries, external references, and your repeaters overlay
(the repeater seed ships empty — see [Repeaters](#repeaters-and-home-location)) — from seed CSVs in `data/`, merged with any
gitignored `*-user.csv` overlay files. After that the database is the
working store: startup does **not** reload seed data, and edits do not
write files. Moving data between files and database is deliberate, via
the Settings page or the CLI (see [Data lifecycle](#data-lifecycle-overlay-model)).
Your logbook rows are never touched by seeding.

### 3. Start the frontend

    cd web
    npm install
    npm run dev          # http://localhost:5173, proxies /api to :3000

## Authentication

Two modes, chosen by `AUTH_MODE`:

- **`standalone`** (default): exactly the single-user app. Free-for-all
  editing and logbook, no identity server required. A fresh clone just
  works — this is a feature, not a dev escape hatch.
- **`janus`**: Bandscope becomes a client of
  [Janus](https://github.com/marsairforce/janus), the fleet login page.
  The reference half (spectrum explorer, shortwave guide, band
  reference, modes, regions, glossary, codes, notable frequencies)
  stays **public read**. The personal layer requires login: each user
  gets their own station logbook (read/write even with read-level
  access; nobody sees anyone else's), repeaters are login-only, and
  home location is personal: each user sets their own (user chip →
  My home location), inheriting an admin-set instance default until
  they do. Personal coordinates are never public; the default is
  shown to anonymous visitors only if an admin explicitly marks it
  a public reference point. Reference-data edits need the `edit`
  role; Settings (including the default home) needs `admin`.

Register Bandscope in Janus (Admin → Applications): confidential
client `bandscope`, redirect URI `{PUBLIC_URL}/auth/callback`,
post-logout redirect `{PUBLIC_URL}/`, back-channel logout URI
`http://host.docker.internal:8082/auth/backchannel-logout`,
boilerplate roles
`login/read/edit/admin/api` ticked. Role mapping: `read` = personal
logbook + personal-layer read, `edit` = reference-data edits,
`admin` = Settings and the default home location, `api` = personal API keys
for the logbook API (below).
Grant yourself `admin` in the Access matrix, put the client secret in
`.env` (`JANUS_CLIENT_SECRET`, never in git), set `AUTH_MODE=janus`,
`JANUS_ISSUER_URL`, and `PUBLIC_URL`, and restart.

`JANUS_ISSUER_URL` is the public issuer — exactly Janus's
`ISSUER_URL`, as browsers see it. Bandscope's api also calls Janus
server-to-server (discovery, token exchange, JWKS). If the public
issuer is not reachable from inside the api container — the usual
local case, where the issuer is `http://localhost:8085` but
`localhost` inside the container is the container itself — set
`JANUS_INTERNAL_URL` to a base that is reachable, e.g.
`http://host.docker.internal:8085` when Janus is published on the
host (compose pins its network to `172.21.0.0/24` and maps that
name to the gateway, the same shape Janus uses — `host-gateway`
is the docker0 address and unreachable from a compose bridge).
Discovery is
fetched via the internal base and must still name the public
issuer; token/JWKS endpoints are rewritten onto the internal base,
while authorize, logout, and user-chip links stay public. If login
says "Cannot reach Janus", the detail beside it names the failing
call — check the internal URL from inside the container and any
host firewall rules for the docker bridge (the pinned subnet
exists so a rule can accept tcp 8085 from `172.21.0.0/24`
specifically, rather than opening Janus to every bridge).

Pre-Janus logbook entries belong to the standalone `local` owner; the
first `admin` login claims them automatically. Identity items in the
user chip (Profile, API keys, Sessions) deep-link to Janus — Janus
owns identity, Bandscope never duplicates the profile screen.

Logging out of Janus logs you out of Bandscope too (OIDC
back-channel logout): Janus POSTs a signed logout token
server-to-server to the registered back-channel logout URI, and
Bandscope deletes the local sessions minted from that Janus central
session (the ID token's `sid`, stored on the session row at login).
Note the URI's shape: it is **not** `{PUBLIC_URL}/...`, because the
caller is the Janus container, not a browser — `localhost` inside
that container is Janus itself. `host.docker.internal` reaches the
host, where Bandscope's web container is published (port `8082`
above is that published web port — use your `WEB_PORT` if it
differs); nginx proxies `/auth/` to the api as it does the login
callback. If a host firewall filters bridge→host traffic, allow
Janus's bridge subnet (pinned `172.20.0.0/24`) to reach that port.
An already-open Bandscope tab notices on its next focus/visibility
change (it re-checks `/api/me`) and drops to logged-out. Sessions
created before this feature (or against a Janus that sends no
`sid`) have no central-session link: a sid logout token cannot find
them, so they live until expiry or the next login — log in once
after upgrading to link yours.

### Clubs (Janus mode)

Clubs are Bandscope-local groups keyed on the Janus subject — Janus
knows nothing about them. A user with the `edit` (or `admin`) role
creates a club and becomes its **owner**: approves/declines join
requests, adds members directly (anyone who has logged in once),
removes members, sets members active/inactive, edits the club's
hello text and website link. The owner cannot leave; deleting the
club deletes its club logbook (personal logbooks are untouched).
Anyone logged in can discover clubs and request to join; people can
belong to several clubs.

Each club has a **club logbook** shared by its active members
(add entries, edit your own; the owner edits/deletes any). A member
may also opt in, **per club and off by default**, to share their
personal logbook with that club — active members then read it
read-only. Inactive members lose the club log and shared views
(and their own sharing pauses); their personal log is untouched.
The logbook page's scope switcher moves between Personal, each club
you're an active member of, and shared members' logs
(`?scope=club:<slug>` deep-links). In standalone mode clubs are
disabled (403, nav hidden) — a single local user has nobody to
club with, and faking membership locally would be a second model.

Club membership events land in the **notification bell** beside the
user chip (unread badge, dropdown inbox): a join request notifies the
club owner; approval/decline, direct add, removal, and
deactivation/reactivation notify the affected member; a member
leaving notifies the owner; deleting a club notifies its members.
Share-logbook toggles never notify — a privacy choice is not
broadcast. Clicking a notification marks it read and opens the club;
notifications are per-recipient (another user's id is a 404) and
standalone mode has no bell.

### Logbook API (Phase C)

`/api/v1/logbook` exposes your **personal** logbook to ham station
software; the in-app page at `/api-docs` is the full reference with
curl examples. In Janus mode, authenticate with a personal Janus
API key (`Authorization: Bearer janus_…`, created in Janus under
Profile → API keys; needs the `api` role plus `read`/`login` for
read-only or `edit`/`admin` to write). Bandscope verifies keys via
Janus introspection, caching positive results for 60 seconds, so a
revoked key may work for up to a minute. A logged-in browser
session also works (you act as yourself; no `api` role needed).
CRUD with pagination and `from`/`to`/`band`/`mode`/`q` filters,
ADIF/CSV export, ADIF import deduped on callsign+datetime+band+mode
with an imported/skipped/errors report, 120 requests/minute per
key and per client IP (429 + `Retry-After` beyond it). Club
logbooks are not in the API yet. **In standalone mode the API is open**, like the rest of
standalone — fine on a LAN, do not expose it to the internet.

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
- `/guide` **Shortwave Guide** — opens with **Propagation & space
  weather**: local day/night/greyline from your home location (or a
  timezone estimate), current NOAA SWPC indices (SFI, sunspot number,
  Kp, A-index) with plain-language interpretation, and a sunspot-cycle
  chart (1749–present, Cycle 25 highlighted) from bundled WDC-SILSO
  data. Then shortwave broadcast meter-band tiles
  (120 m–11 m, including 75 m; day/night ratings, **Good now** filter
  and highlighting; click one to open the Spectrum Explorer
  zoomed to that band), a filterable list of notable listening frequencies
  (time stations, FT8/WSPR watering holes, NAVTEX, weather satellites,
  beacons…) with **Tune Scope** and **+ Log Heard** actions — and a
  **⌖ Map pin** action where the transmitter location is known — then the
  original guide text: getting started with SDR listening, what to hear
  where, propagation basics, antenna notes.
- `/logbook` **Station Logbook** — search/filter your entries, edit or
  delete them, export CSV or ADIF. In Janus mode a scope switcher
  adds your clubs' logbooks and members' shared personal logs. Entries can carry an optional GPS
  coordinate (latitude/longitude, both-or-neither); it shows in the table
  with a map-pin link, in the CSV export, and as a Maidenhead
  `GRIDSQUARE` in the ADIF export.
- `/bands` **Band Reference** — ITU classification table (ELF–UHF),
  amateur allocations with common modes, the full allocation list grouped
  by lane (searchable), and SDR coverage cards. Every row is a junction:
  range → Spectrum Explorer zoomed there, mode chips → `/modes#<slug>`,
  region badge → `/regions?region=N` highlighted.
- `/modes` **Modes** — what CW, SSB/USB/LSB, AM, FM, FT8, WSPR, SSTV,
  APRS, NAVTEX, LoRa and friends actually are: bandwidth, where used, how
  they sound/work, and the SDR demodulator setting. Deep-linkable anchors
  (`/modes#ft8`) scroll and highlight.
- `/regions` **ITU Regions** — dark wall map of Regions 1/2/3 (schematic
  boundaries clipped to bundled Natural Earth 110m land outlines, no external tiles,
  works offline), click to highlight, `?region=2` deep link, allocation
  differences per region, and the canonical references (ISED Canadian
  Table, ITU Radio Regulations Article 5, RAC band plan, FCC table).
  Station pins layer over the map: notable transmitters (amber) and your
  own logbook coordinates (pink), with show/hide checkboxes, a search
  filter, and a detail card per pin. Deep links: `?notable=<slug>`,
  `?log=<id>`, or a bare `?pin=<lat>,<lon>&label=<text>`. Selecting a
  region drills in: the map zooms to that region, country borders and
  labels appear (pins keep working), and clicking a country opens its
  panel — ITU region, regulator, allocation reference, and differences
  from the regional baseline where seeded (`data/countries.csv`).
  Deep links: `?region=2` (zoomed), `?country=CA` (country selected);
  the World button zooms back out.
- `/repeaters` **Repeaters** — your local 2 m/70 cm (and 6 m/1.25 m/33 cm/
  23 cm) repeaters: cascading country → province/state → city dropdowns,
  band/mode/radius filters, search, hide-retired toggle, distance and
  bearing from home, nearest first. Import Bandscope or CHIRP CSV;
  export the filtered list as a CHIRP codeplug CSV or Bandscope CSV.
  Repeaters deliberately have no map pins — VHF is local scale and the
  world map would just clutter; coordinates exist for distance/bearing.
- `/glossary` **Glossary** — plain-language definitions for the jargon
  the other pages use (CHIRP, codeplug, CTCSS, gridsquare, greyline…),
  searchable, category-filtered, deep-linkable (`/glossary#chirp`), and
  cross-linked from first mentions on working pages. Seed terms live in
  `data/glossary.csv`; add/edit your own in Settings (definition is a
  proper textarea), user layer via the overlay lifecycle.
- `/codes` **Codes** — the staple wall-chart references, sub-tabbed
  (`/codes?tab=phonetic|morse|qcode|tencode|links`): NATO/ICAO phonetic
  alphabet with pronunciations and a spell-a-callsign box; Morse code
  (letters, digits, punctuation, prosigns) with dit/dah rendering,
  click-to-hear and a text player (WebAudio, 5–30 WPM, PARIS timing);
  Q codes as question/statement pairs plus numeric sign-offs (73, 88…);
  ten-codes with the honest caveat that meanings vary by agency and
  amateurs prefer plain language; and **External Links** — callsign
  lookup (ISED, QRZ, HamQTH), regulators & band plans, propagation
  (PSK Reporter, WSPRnet, NOAA SWPC), listening online (KiwiSDR,
  WebSDR), software & directories (RepeaterBook, CHIRP, RTL-SDR Blog).
  Links only: Bandscope does not scrape these sites (terms, fragility);
  data flows in only through sanctioned paths like your own
  RepeaterBook token. Seed data in `data/codes.csv` +
  `data/references.csv`; add/edit in Settings.
- `/clubs` **Clubs** (Janus mode, logged in) — discover clubs, request
  to join, create one (edit role), club page with hello/website,
  members with status and member-since, owner management (join
  requests, add/remove members, active/inactive, edit info), your
  per-club share-my-logbook toggle, links into the club logbook and
  shared logs.
- `/api-docs` **Logbook API** — how to get a Janus API key, curl
  examples, endpoint table, ADIF notes (also linked from the user
  chip menu and footer).
- `/home` **My home location** — your personal "local" (label + lat/lon
  or Maidenhead grid), editable by any logged-in user from the user
  chip or inline on Repeaters; until you set one you inherit the
  instance default, labelled as such wherever it is used.
- `/settings` **Settings** (admin) — default home location (the
  instance fallback; optional public-reference opt-in for anonymous
  guide/regions), data collections overview
  (row counts, origin, dirty state vs files), notable-frequency, glossary,
  repeater, codes and external-link CRUD, Reload seed data with diff
  preview, Export overlay/seed, and destructive Reset.

## API

| Endpoint | Returns / does |
|---|---|
| `GET /api/health` | `{ "status": "ok", ... }` |
| `GET /api/allocations` | curated allocations (name, lane, freq_low_hz, freq_high_hz, modes, description, region) |
| `GET /api/receivers` | SDR coverage presets (name, notes, ranges) |
| `GET /api/shortwave-bands` | broadcast meter bands for the guide tiles (name, freq range, mode, note, day/night ratings, propagation note) |
| `GET /api/propagation` | bundled SILSO sunspot history + current NOAA SWPC indices (SFI, SSN, Kp, rolling A), cached 15 min, stale-flagged offline |
| `GET /api/propagation/solar?latitude=&longitude=[&at_unix=]` | solar elevation/azimuth, day/night/greyline phase, sunrise/sunset for a place and time |
| `GET /api/countries` | seeded country notes (code, region, regulator, reference_url, notes) |
| `GET /api/glossary` | glossary terms (slug, term, category, definition, see_also); POST/PUT/DELETE/restore for Settings CRUD |
| `GET /api/modes` | mode reference (slug, name, abbreviation, category, bandwidth, where_used, description, demodulator, notes) |
| `GET /api/codes[?include_deleted=1]` | code reference entries (slug, kind, code, meaning, detail, sort_order); POST/PUT/DELETE/restore for Settings CRUD |
| `GET /api/references[?include_deleted=1]` | external links (slug, title, publisher, url, authority, last_checked, category); POST/PUT/DELETE/restore for Settings CRUD |
| `GET /api/notable[?include_deleted=1]` | notable listening frequencies (slug, name, freq_hz, mode, category, location, description, schedule, latitude, longitude, source, locked, deleted) |
| `POST /api/notable` | create a user-layer notable frequency (slug auto-generated if omitted) |
| `PUT /api/notable/{slug}` | edit (copy-on-write: origin becomes `user`; slug immutable) |
| `DELETE /api/notable/{slug}` | delete (tombstone if a seed row lurks beneath, else removed) |
| `POST /api/notable/{slug}/restore` | un-tombstone |
| `GET /api/repeaters[?include_deleted=1]` | your repeaters, nearest-first when home is set (distance_km/bearing_deg computed from home) |
| `POST /api/repeaters` | create a repeater (slug auto-generated if omitted) |
| `PUT /api/repeaters/{slug}` | edit repeater (slug immutable) |
| `DELETE /api/repeaters/{slug}` | delete repeater |
| `POST /api/repeaters/{slug}/restore` | un-tombstone repeater |
| `POST /api/repeaters/import` | `{csv}` — Bandscope or CHIRP CSV, detected by header; returns added/updated/skipped/errors |
| `GET /api/repeaters/export.csv?format=chirp\|csv&slugs=a,b` | export (filtered) repeaters as CHIRP codeplug CSV or Bandscope CSV |
| `GET /api/me/home` | my home state: `personal`, instance `default`, `effective` (personal ?? default), `source` |
| `PUT /api/me/home` | set my home (`label`, `latitude`+`longitude`, or `grid`); answers the full state |
| `DELETE /api/me/home` | clear my home (effective falls back to the default); answers the full state |
| `GET /api/settings/home` | instance default home or `null` (anonymous: only when marked public reference) |
| `PUT /api/settings/home` | admin: set default home (plus `is_public` opt-in) |
| `DELETE /api/settings/home` | admin: clear default home |
| `GET /api/settings/collections` | per-collection counts, dirty state, last export/reload |
| `POST /api/settings/reload` | `{collection?, preview}` — diff preview or apply seed+overlay merge |
| `POST /api/settings/reset` | `{collection?}` — destructive: seed file only, overlay ignored |
| `POST /api/settings/export` | `{collection?, mode: overlay\|seed}` — write CSV file(s) server-side under `DATA_DIR` |
| `GET /api/settings/backend` | current database backend + maintenance flag (admin) |
| `POST /api/settings/backend/test` | test-connect a migration target (admin) |
| `POST /api/settings/backend/migrate` | copy all data to the target backend (admin; typed `WIPE` to destroy a non-empty target) |
| `GET /api/log[?q=&mode=&freq_min=&freq_max=]` | logbook entries, newest first |
| `POST /api/log` | create an entry (`heard_at` RFC 3339, `freq_hz`, `mode`, `station`, `rst`, `receiver`, `antenna`, `notes`, optional `latitude`/`longitude`) |
| `GET /api/log/{id}` | one entry |
| `PUT /api/log/{id}` | replace an entry |
| `DELETE /api/log/{id}` | delete an entry |
| `GET /api/log/export.csv` | whole logbook as CSV |
| `GET /api/log/export.adi` | whole logbook as ADIF 3.1.0 (CALL, QSO_DATE, TIME_ON, FREQ in MHz, MODE, RST_RCVD, GRIDSQUARE when coordinates are set, COMMENT) |
| `GET /api/clubs` | clubs with member counts + your role/status (Janus mode, logged in; standalone 403) |
| `POST /api/clubs` | create a club (edit/admin role; creator is owner) |
| `GET /api/clubs/{slug}` | club info, members, your membership, shared logbooks, pending join requests (owner) |
| `PUT/DELETE /api/clubs/{slug}` | edit club info / delete club + club logbook (owner) |
| `POST /api/clubs/{slug}/join-requests` | request to join (any personal-layer role) |
| `POST /api/clubs/{slug}/join-requests/{id}/approve\|decline` | decide a request (owner) |
| `GET /api/club-users` | user picker source (everyone who has logged in) |
| `POST /api/clubs/{slug}/members` | add member by username (owner) |
| `PUT/DELETE /api/clubs/{slug}/members/{sub}` | set active/inactive, remove member (owner) |
| `POST /api/clubs/{slug}/leave` | leave a club (owner cannot) |
| `PUT /api/clubs/{slug}/share` | toggle sharing your personal logbook with this club |
| `GET/POST /api/clubs/{slug}/log` | club logbook (active members; 404 otherwise) |
| `GET/PUT/DELETE /api/clubs/{slug}/log/{id}` | club entry (edit own; owner edits any) |
| `GET /api/clubs/{slug}/shared` | active members sharing their personal log with this club |
| `GET /api/clubs/{slug}/shared/{sub}/log` | that member's personal log, read-only (404 unless sharing) |
| `GET /api/notifications[?limit=&offset=&unread_only=1]` | own notification inbox, newest first, with `unread_count` (personal role; standalone empty) |
| `GET /api/notifications/unread-count` | own unread count for the bell badge |
| `POST /api/notifications/{id}/read`, `POST /api/notifications/read-all` | mark one / all read (own only; other users' ids 404) |
| `DELETE /api/notifications/{id}` | delete own notification |
| `GET /api/v1/logbook` | logbook API: own entries, `limit`/`offset`/`from`/`to`/`band`/`mode`/`q` filters, `{entries,total,limit,offset}` (Bearer API key or session; standalone open) |
| `POST /api/v1/logbook`, `GET/PUT/DELETE /api/v1/logbook/{id}` | logbook API CRUD (write scope for keys) |
| `GET /api/v1/logbook/export.adi`, `GET /api/v1/logbook/export.csv` | logbook API exports |
| `POST /api/v1/logbook/import.adi` | ADIF import, dedupe callsign+datetime+band+mode, `{imported,skipped,errors}` |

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

- Allocations are hand-curated in `data/allocations.csv` (77 entries): Schumann resonance and natural VLF emissions, SLF/VLF naval, NDBs,
  WWVB/DCF77/MSF, AM broadcast, every HF amateur band with Canadian /
  ITU Region 2 edges (80 m to 4.0 MHz, 40 m to 7.3 MHz, 2 m 144–148 MHz,
  70 cm 430–450 MHz, channelized 60 m), shortwave broadcast bands
  (120 m–11 m), WWV/WWVH time stations and CHU (3.330/7.850/14.670 MHz, retired 2026-06-22 — kept as history, hidden by default),
  aviation and marine HF, CB, 6 m, FM broadcast, airband, APRS 144.390 MHz,
  marine VHF, Weatheradio/NOAA 162.4–162.55 MHz, 1.25 m, GMRS/FRS,
  33 cm/915 MHz ISM, ADS-B 1090 MHz, 23 cm and GPS L1.
- Well-known band edges are exact. Where a service is a collection of
  channels or sub-bands (aviation/marine HF, NDB range, naval VLF), the
  entry spans the region and the description says "approximate" rather
  than inventing precision. Natural phenomena (Schumann, whistlers,
  sferics) are marked as not-a-allocation in their descriptions.
- Notable frequencies are hand-curated in `data/notable.csv` (34 entries:
  SAQ, WWVB/DCF77, NAVTEX, CHU and WWV, FT8/WSPR/CW calling frequencies,
  VOLMET and weather fax examples, APRS, ISS, NOAA APT satellites, ADS-B,
  GPS L1, ISM/LoRa…). Each has a stable `slug` and `source`/`locked`
  fields so a future CRUD/settings UI can let you add and edit entries
  without seed refreshes clobbering your changes. Schedules that vary
  (SAQ event days, satellite assignments, net times) say so.
- Ten notable entries carry approximate transmitter coordinates
  (`latitude`/`longitude`, WGS84, ~3 decimals) for the map pins: SAQ
  Grimeton, WWVB and WWV (Fort Collins), DCF77 (Mainflingen), CHU
  (Ottawa), and Shannon VOLMET (Urlanmore). Sources: NIST/PTB/NRC
  published antenna coordinates and station references, checked
  2026-12-18. Entries whose location is worldwide, orbital, or not
  confidently known are left blank rather than pinned with invented
  precision. Logbook coordinates are whatever you enter.
- Receiver coverage in `data/receivers.csv` is the manufacturers'
  headline tuning range (RTL-SDR Blog V4, Airspy HF+ Discovery,
  SDRplay RSPdx, HackRF One, plus a generic HF receiver). Real sensitivity
  varies a lot inside those ranges — the notes say so where it matters.
- This is a listening reference, not a regulatory document. For
  transmitting, your licence conditions and the official band plan win.

## Data lifecycle (overlay model)

Curated collections — `allocations`, `receivers`, `shortwave_bands`,
`notable`, `modes`, `countries`, `references`, `repeaters` — are seed CSVs in git (`data/<collection>.csv`) plus an
optional user overlay (`data/<collection>-user.csv`, gitignored, may
not exist). Think union filesystem with copy-on-write:

- **Merge by stable key** (`slug` for notable, `name` for the others);
  the user layer wins. Overrides are full rows, never partial diffs.
- **Add** → row exists only in the user layer. **Edit a seed row** →
  seed file untouched, overriding row in the user layer. **Delete a
  seed row** → tombstone row in the overlay (`_deleted=1`); the merge
  excludes it, and Restore simply un-tombstones. Deleting your own
  added row removes it outright.
- **The database is the working store.** First run (empty tables)
  auto-loads seed + overlay. After that: no reload on startup, no file
  writes on edit. Settings shows per-collection dirty state (rows
  differing from the files, last export/reload times).
- **Reload seed data** (Settings, with diff preview; or
  `bandscope seed`) refreshes the seed layer from files *beneath* your
  user layer — unexported CRUD edits survive a reload. Precedence:
  seed file < overlay file < database user rows. **Reset** is the
  destructive variant: seed file only, overlay ignored.
- **Export** writes files deliberately: *overlay* mode writes your
  layer to `*-user.csv` (private, gitignored); *seed* mode writes the
  current visible rows into the seed file itself, for preparing a
  contribution. Export ordering is stable for clean git diffs.
- **`bandscope apply-overlay`** flattens the overlay into the seed
  files (tombstones become real deletions, overlay file removed, DB
  updated to match) — run the app a while, curate, flatten, push to
  GitHub so others benefit from the improved data.
- **`bandscope check`** prints the DB-vs-files diff and exits non-zero
  if anything differs. All CLI verbs accept `--only=<collection>`.
- **Network verbs:** `bandscope fetch repeaters` (see below) and
  `bandscope fetch sunspots`, which refreshes `data/sunspots.csv` from
  WDC-SILSO (monthly sunspot number v2.0, CC BY-NC 4.0, credited in
  the file header). Current space-weather indices are fetched
  server-side from NOAA SWPC public JSON and cached; offline, the
  Guide still shows the bundled history and says the indices are stale.
- Keys are identity: never recycle a slug/name; renaming is
  delete-plus-add. If a seed row changes upstream underneath your
  override, Reload's preview shows it as an update and your override
  still wins until you remove it from the overlay.

In Docker, seed CSVs ship in the api image and compose mounts a `data`
volume at `/app/data` so overlay exports survive rebuilds. Note the
volume also shadows newer seed files in rebuilt images — use Reload
after copying updated seed files in, or remove the volume to start
from the image's data. The logbook is pure user data: it lives only in
the database (CSV/ADIF export from the Logbook page), never in seed
files.


## Repeaters and home location

Repeaters are a **user-layer-only** collection. RepeaterBook — the
canonical repeater directory — requires an approved per-user API token
(since March 2026) and written permission for offline bundling or
redistribution of its data, so `data/repeaters.csv` ships **header-only**
and no repeater data is ever committed to this repo. Your repeaters live
in the database and the gitignored `data/repeaters-user.csv` overlay,
like your logbook. Export-to-seed and apply-overlay refuse the repeaters
collection for the same reason; export the overlay instead.

Ways in:

- **Fetch with your own token** (free account; request API access at
  <https://www.repeaterbook.com/api/token_request.php>, generate a token
  for an approved application):

      REPEATERBOOK_TOKEN=<token> bandscope fetch repeaters --country=Canada --state=Ontario

  This updates the database and merges the result into
  `data/repeaters-user.csv` (fetched rows win; your other overlay rows
  and tombstones survive). Without a token the command prints these
  instructions and exits non-zero; it never scrapes.
- **Import CSV** on the Repeaters page: Bandscope format (the overlay
  CSV columns) or CHIRP format (detected by header; `split` duplex and
  CTCSS tones handled). Import upserts by slug and reports
  added/updated/skipped with per-row errors.
- **CRUD** in Settings, like notable frequencies, including
  `retired_as_of` — repeaters die too, and history is kept, hidden by
  default.

**Home location** is where "local" is — and local is personal.
Each user sets their own (user chip → **My home location**, or inline
on the Repeaters page): label plus latitude/longitude, or a
Maidenhead grid whose centre is used. Until they do, they inherit
the instance default an admin sets in Settings → **Default home
location** (the pre-existing singleton home became that default,
preserved as-is); the UI labels an inherited default as a default,
never as the viewer's own. Clearing a personal home falls back to
the default again. Standalone mode's home belongs to the implicit
local user, with the same default underneath. Homes live only in
the database, never in seed/overlay files. Personal coordinates are
never public; the default reaches anonymous visitors (guide solar
times, regions pin) only when an admin ticks **Public reference
point** — off by default, so a formerly private home does not become
public by being renamed. Repeaters themselves stay login-only.
Repeaters with coordinates get haversine distance and initial bearing
from the viewer's effective home, sort nearest-first, and can be
radius-filtered; the filtered list exports as a CHIRP codeplug CSV
for the handheld. The guide's solar card and the regions map pin use
the same effective home.

## Database backend (SQLite / PostgreSQL)

SQLite is the default and the starting point. `DATABASE_URL` selects
the backend (`sqlite://…` or `postgres://…`); for a dedicated schema
inside a shared Postgres database (e.g. `app_dev`), also set
`BANDSCOPE_DB_SCHEMA=bandscope`. Compose deliberately has **no**
Postgres service — you point Bandscope at your own server (from
inside the container, a Postgres on the host is
`host.docker.internal`). Least privilege: have a Postgres admin
pre-create the schema owned by the app user
(`CREATE SCHEMA bandscope AUTHORIZATION bandscope;`) — then the
app user needs only CONNECT on the database plus ownership of its
schema, nothing more, and Bandscope only ever touches tables
inside it. (A missing schema is created for you only when the app
user also has CREATE on the database.)

**Moving backends** is the Settings **Database backend** wizard
(admin-only in Janus mode; the standalone local user can run it):
enter the target, **Test connect**, then **Migrate**. Writes pause
(maintenance 503) during the copy, row counts are verified per
table, and a non-empty target is refused unless you tick wipe and
type `WIPE`. Everything durable migrates with ids preserved —
reference collections (source/locked/tombstone flags included),
default + per-user home locations, collection state, app users,
clubs, memberships,
join requests, notifications and the logbook. Sessions and auth
flows do not migrate: everyone logs in again. Seed and
`*-user.csv` overlay files are untouched, and Reload seed data
keeps working after the switch. Bandscope **never writes `.env`**
(it may be a Helm secret): the wizard shows the `DATABASE_URL`
(and `BANDSCOPE_DB_SCHEMA` if used) to put in your environment —
password masked until revealed — then you restart. The old
database is untouched and remains the fallback. Headless twin,
same code: `bandscope test-db --to <url> [--schema <name>]` and
`bandscope migrate-db --to <url> [--schema <name>] [--wipe]`
(stop the server first; the CLI cannot pause a running one).

Under the hood: one sqlx `Any` pool for both dialects, queries in
the portable subset (`$n` placeholders, `RETURNING id`,
`ON CONFLICT`), and two migration sets with identical versions
(`migrations/sqlite/`, `migrations/postgres/` — identity PKs,
BIGINT, DOUBLE PRECISION; keep them in lockstep). Mirrors Janus
Phase 1.5; see PATTERNS.md.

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

- First run loads seed CSVs + overlays from `/app/data`; after that the
  DB is the working store and Reload/Export are explicit (Settings/CLI).
- The SQLite database lives in the `db` volume and seed/overlay files
  in the `data` volume, so logbook and exports survive rebuilds. Back
  both up. See the overlay-model section for the volume-shadowing note.
- The api image runs as a non-root user; nginx serves hashed assets with
  immutable caching and the app shell with `no-cache`.

## Roadmap

- CRUD/settings for the remaining collections (allocations, receivers,
  meter bands) on the same overlay lifecycle as notable frequencies.
- Seasonal propagation hints per band (day/night ratings and greyline shipped).
- Logbook statistics: bands/modes heard, first-heard dates, map of grids.
- Receiver control integration (rigctld / SDR software links) so clicking
  the spectrum tunes real hardware.
- ~~PostgreSQL support~~ shipped: Settings backend wizard + `migrate-db` CLI (see Database backend).

## Modes, regions, and references data

- Modes are hand-curated in `data/modes.csv` (29 entries) in plain
  language for a learner: bandwidth, where used, how it sounds/works, and
  the SDR demodulator setting. The SSB convention is stated wherever it
  matters: LSB below 10 MHz, USB at/above, 60 m and FT8/WSPR always USB.
- The Regions map bundles Natural Earth 1:110m land polygons (public
  domain, via world-atlas; ~52 KB converted SVG path in
  `web/src/lib/world.ts`, Antarctica dropped) with approximate ITU region
  overlays clipped to land, rendered as inline SVG — no map tiles or CDN,
  so it works offline. Region boundaries are schematic; the legal
  definitions are ITU Radio Regulations Article 5. Canada is Region 2.
- Country drill-in borders bundle Natural Earth 1:110m countries
  (public domain, via world-atlas; ~133 KB of SVG paths in
  `web/src/lib/countries.ts`, 176 countries, Antarctica dropped).
  Seeded country notes (12: Canada, US, Mexico, Brazil, UK, Germany,
  France, South Africa, Japan, Australia, India, China) live in
  `data/countries.csv` under the overlay lifecycle; unseeded countries
  show borders and region only until someone adds a row.
- Canonical references live in `data/references.csv` (ISED Canadian Table
  of Frequency Allocations, ITU Radio Regulations Article 5, RAC 0–30 MHz
  Band Plan, FCC Online Table), each with publisher, what it is
  authoritative for, and a last-checked date.
