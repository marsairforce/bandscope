# Patterns journal

A running record of solutions that recur across Travis's database apps
(Periodic Lab, Bandscope, and whatever comes next), and of the places
where implementations diverge and why. The point is evidence: if a
shared framework is ever extracted (after roughly eight apps — explicitly
not now), it should be based on what actually repeated, not on guesses.

Format: dated entry, pattern name, where used, divergence notes.

---

## 2026-12-18 — Overlay data lifecycle

**Pattern.** Curated collections are seed files in git plus an optional
gitignored user overlay (`*-user.csv`), merged by stable key with the
user layer winning — a union filesystem with copy-on-write for rows.
Add → user layer only. Edit a seed row → full-row override in the user
layer, seed file untouched. Delete a seed row → tombstone (`_deleted=1`)
in the overlay; delete your own row → gone. The database is the working
store; files are import/export artifacts moved deliberately: first-run
auto-load only, then explicit Reload (merge-with-preview diff),
destructive Reset, Export overlay vs Export-to-seed, `apply-overlay`
CLI flattening the overlay into the seed files for contribution back to
GitHub, and a per-collection dirty indicator (rows differing from files,
last export/reload).

**Where used.** Bandscope `feat/settings-overlay-crud` (allocations,
receivers, shortwave_bands, notable; CRUD UI for notable as proving
ground). Periodic Lab: designed in `periodic-lab-seed-cli-design.md`,
implementation queued; its seed/snapshot/pubchem tiers and `locked`
rows are the same instinct in an earlier form.

**Divergence.** Periodic Lab currently reconciles seed files on every
startup; Bandscope now loads first-run-only. Travis's lifecycle
refinement (2026-12-18) supersedes every-startup reconciliation —
Periodic Lab should converge to first-run + explicit reload when its
seed CLI is built. Periodic Lab also has fetch-from-network sources
(PubChem/NIST/Materials Project) that Bandscope lacks: its `fetch` verb
writes reviewable files, then the same seed/overlay lifecycle applies.
Bandscope's logbook is pure user data (DB only, CSV/ADIF export, never
seed files); Periodic Lab has no user data yet. Same lifecycle, opposite
default for what dumps into git.

## 2026-12-18 — Stack boilerplate

**Pattern.** Rust backend (axum + tokio + sqlx/SQLite, dotenvy, embedded
migrations via `sqlx::migrate!`), SvelteKit frontend as a static SPA
(adapter-static, Svelte 5 runes, hand-written CSS, dark theme, cyan
accent), two-target Dockerfile (api + nginx web proxying `/api`),
docker-compose with named volumes, vite dev proxy `/api` → `:3000`,
hand-rolled CLI dispatch in `main.rs`. Schema kept Postgres-portable;
SQLite is the working store.

**Where used.** Periodic Lab (origin), Bandscope (copied deliberately to
match stack and feel).

**Divergence.** Periodic Lab embeds some seed data at compile time and
copies `data/` into the api image; Bandscope now also copies `data/` to
runtime and mounts a volume over it so overlay exports survive rebuilds
(with the documented shadowing caveat). Periodic Lab may adopt clap for
its larger CLI surface; Bandscope's four verbs stay hand-rolled — revisit
if the verb count grows.

## 2026-12-18 — Deep-linking into an explorer

**Pattern.** The main explorer view accepts URL query parameters for
view state (Bandscope: `/?freq=&low=&high=&mode=&station=&log=1`), so
guide tiles, list entries, and bookmarks link straight to a tuned view,
including opening a prefilled form. Invalid params are ignored/clamped,
never fatal. Manual interaction clears deep-link prefill state.

**Where used.** Bandscope Shortwave Guide → Spectrum Explorer
(`feat/shortwave-guide`). Periodic Lab has the same shape in places
(`/compare?a=Fe&b=Cu`, glossary anchors).

**Divergence.** Bandscope encodes a continuous view window (log-scale
frequency range); Periodic Lab encodes discrete entity selection.
Shared lesson: the URL is the cheapest inter-page API — design it
before the second page exists.

## 2026-12-18 — CRUD-ready curated rows

**Pattern.** Curated/reference rows carry a stable identity separate
from display name (slug), an origin marker (`source`: seed/user, or
seed/snapshot/pubchem tiers), and a `locked` flag meaning "never
overwrite this hand-edited row." Seed reconciliation respects origin
and lock from day one, before any CRUD UI exists, so adding the UI
later is screens, not schema surgery. Keys are never recycled;
renaming is delete-plus-add.

**Where used.** Bandscope notable frequencies (slug/source/locked in
migration 002, before the Settings UI in 003). Periodic Lab molecules
(`source` tiers, migration 017), isotopes/descriptions (`locked`).

**Divergence.** Bandscope's tombstone state lives in the overlay file
and DB (`deleted` column); Periodic Lab has no deletion story yet for
curated rows — additive-only seeding. When Periodic Lab gains CRUD, the
overlay tombstone is the candidate pattern to adopt.

## 2026-12-18 — Cross-linked reference pages (deep-link junctions)

**Pattern.** Reference pages are junctions, not dead ends: every row
links each of its facts to the page that explains it. In Bandscope's
Band Reference, a frequency range opens the Spectrum Explorer zoomed to
that range (`/?freq=&low=&high=`), a mode chip opens the Modes page at
its anchor (`/modes#ft8`, scroll + highlight), and a region badge opens
the ITU Regions map highlighted (`/regions?region=2`). The link scheme
is designed before the pages multiply, labels in data map to slugs
through one small table (`web/src/lib/links.ts`), and unmapped labels
render as plain chips rather than broken links.

**Where used.** Bandscope `feat/modes-regions` (Band Reference ↔
Explorer/Modes/Regions, Guide notable modes → Modes). Periodic Lab has
the same instinct: glossary term links across the site, element pages
linking containing molecules/materials, `/compare?a=&b=`.

**Divergence.** Bandscope links encode continuous view state (frequency
window) and categorical selection (region number, mode anchor);
Periodic Lab links encode entity identity. Both treat the URL as the
cheapest inter-page API. Map rendering diverges from Periodic Lab's
3D viewers: Bandscope bundles simplified geometry and renders inline
SVG with no tiles/CDN, because offline bootstrap is a stated value —
schematic-but-labelled beats precise-but-remote.

## 2026-12-18 — Coordinates and map pins (plain lat/lon, PostGIS later)

**Pattern.** Geographic points are nullable `latitude`/`longitude` REAL
columns (WGS84 decimal degrees), validated both-or-neither and in range
at the API boundary, rendered as pins on the bundled equirectangular
SVG map with the same projection math as the land outline
(`x=(lon+180)/360*W`, `y=(90-lat)/180*H`). Pins are another deep-link
junction: `/regions?notable=<slug>`, `?log=<id>`, or a bare
`?pin=<lat>,<lon>&label=` highlights the pin (pulse ring), opens its
card, and forces its layer visible; layer checkboxes + a search box
filter pins when arriving at the map directly. Seed coordinates are
approximate transmitter locations (~3 decimals), filled only where
confidently known and left blank elsewhere — no fabricated precision.
Coordinates ride the overlay lifecycle like any other column, and ADIF
export derives the Maidenhead `GRIDSQUARE` from them.

**Where used.** Bandscope `feat/map-pins` (notable transmitter pins,
logbook coordinates, map filter panel). Periodic Lab has no geography
yet; a materials/observatory map would reuse the pin/filter/deep-link
shape.

**Divergence.** SQLite has no spatial type and personal-scale pins need
none: no distance queries, no indexing, filtering in the frontend.
Travis knows PostGIS from fitness-tracker GPS logs — if Bandscope ever
moves to PostgreSQL *and* grows spatial questions ("stations within
500 km", track logs), `geography(Point, 4326)` replaces the column pair
and the API keeps speaking lat/lon. Until then plain columns are the
honest size of the problem.

## 2026-12-18 — Map drill-in levels and seeded-country curation

**Pattern.** A reference map gets levels, not pages: world (region
highlight) → region (zoomed viewBox, country borders + labels) →
country (detail panel). Zoom is a viewBox interpolation over the same
bundled equirectangular SVG, so pins, filters and deep links keep
working at every level with stroke/pin sizes scaled by zoom; reduced
motion gets an instant jump. Geometry for all countries is bundled
(Natural Earth 110m, ~133 KB), but *curated data* is seeded only
where it matters (12 countries: regulator, reference link, allocation
differences) as an overlay collection keyed by ISO code — unseeded
countries render borders + region and say so, inviting a row. Deep
links encode level: `?region=2`, `?country=CA`, World resets.

**Where used.** Bandscope `feat/region-drill-in` (Regions page).
Periodic Lab analogue: table → element → isotope/molecule drill-in
with seeded-vs-fetched detail tiers.

**Divergence.** Country region assignment is centroid-based with
transcontinental overrides (Russia, Turkey, Kazakhstan…) — schematic
like the region overlays, labelled as such; the legal text stays ITU
Article 5. Curation grows by overlay rows, not by geometry edits.

## 2026-12-18 — Retired stations are data, not deletion

**Pattern.** A station that leaves the air gains `retired_as_of`
(ISO date, nullable) instead of being deleted: history, coordinates
and pins survive, listening lists hide retired rows by default
(Guide "Hide retired" on; map "Show retired" off), toggles reveal
them dimmed with a "Retired <date>" badge, and deep links force
reveal. Structured date beats prose annotation — filtering, badges
and future "retired this year" views all read the same column.
First case: CHU, Canada's NRC time signal, discontinued 2026-06-22
after a century on air.

**Where used.** Bandscope notable frequencies (migration 007,
overlay CSV column, Settings date field, API date validation).

**Divergence.** Periodic Lab analogue: deprecated/superseded entries
stay visible-but-marked rather than vanishing from the reference.

## 2026-12-18 — User-layer-only collections (licensed data)

**Pattern.** Some collections must never ship data: repeater
directories (RepeaterBook) require a per-user API token and written
permission for offline bundling/redistribution. The overlay lifecycle
absorbs this without a special case in the data model — the seed CSV
ships header-only, every real row is user-layer (CRUD, CSV/CHIRP
import, or a `fetch` verb using the user's own token into the
gitignored overlay), and the two operations that would leak user data
into git (export-to-seed, apply-overlay) refuse the collection by
name; bulk runs skip it with a printed note. First-run seeding checks
collection state, not just emptiness, so Reset of a header-only seed
does not resurrect the overlay on next startup.

**Where used.** Bandscope `feat/repeaters` (repeaters collection,
home location, distance/bearing, CHIRP import/export, fetch verb).
Periodic Lab analogue: any future licensed dataset (e.g. a commercial
materials database) enters the same way — schema and tooling in git,
data in the overlay.

**Divergence.** Coordinates are kept for distance/bearing but
repeaters get no map pins: VHF is local scale, and a world map full of
repeater pins is clutter, not reference (Travis's call). The map stays
for notable transmitters and logbook entries. Home location is
database-only state, never a file: it is personal, and files are the
shareable layer.

## 2026-12-18 — Glossary: jargon is taught where it is used

**Pattern.** A reference app accumulates jargon (CHIRP, codeplug,
CTCSS, gridsquare) faster than a learner can absorb it, and unexplained
jargon on a working page is a bug, not a rite of passage. The glossary
is a first-class overlay collection (seed CSV + gitignored user
overlay, Settings CRUD with a proper definition textarea, categories,
`see_also` slugs) with a searchable page, deep-link anchors
(`/glossary#chirp` scrolls and highlights), and light-touch
cross-links from the first mention of a term on working pages — plus a
"New here?" line where a workflow needs explaining in place. Terms are
defined for the learner Travis actually is: what it is, why it matters,
what to do about it (the RepeaterBook entry includes how to get the
token, not just what RepeaterBook is).

**Where used.** Bandscope `feat/glossary` (47 seed terms, migration
009, `/glossary`, Settings CRUD, links from Repeaters/Logbook/Settings).
Periodic Lab has the same glossary shape (term/category/definition,
Settings editing) — this is now a shared pattern across both apps, and
the definition-textarea lesson travelled with it.

**Divergence.** Cross-linking is hand-placed at first mentions, not
automatic term-spotting in rendered text: carpet-linking every
occurrence makes prose unreadable and links wrong senses. `see_also`
is a semicolon slug list validated by test, not a join table — at
glossary scale, a string and a test beat a schema.

## 2026-12-18 — Codes & external links: the wall chart, and links not scraping

**Pattern.** Every radio room has staple references pinned to the
wall — phonetic alphabet, Morse, Q codes, ten-codes — and a beginner's
reference app should too, as data, not hard-coded markup: one `codes`
overlay collection with a `kind` column (phonetic/morse/qcode/numeric/
tencode), sub-tabs on one page, search per tab, Settings CRUD. Where a
reference can be *experienced* cheaply, do that: Morse is audible
(WebAudio, PARIS timing, click a character or play text at 5–30 WPM),
the phonetic tab spells your callsign. Q codes carry both question and
statement forms because that duality is the thing beginners miss;
ten-codes carry their caveat (agency-varying, plain language preferred
on amateur bands) because an unlabelled table would teach false
confidence.

**External links are links, not scraping.** The references collection
grew a `category` column and a curated link list (ISED callsign
lookup, QRZ, PSK Reporter, KiwiSDR, RepeaterBook…). Travis floated
scraping ISED; we chose links only — scraping government/directory
sites is fragile (markup changes, bot walls) and often against terms,
and a link with a good "what it's for" note serves the learner nearly
as well. If data ever needs to flow in, the pattern is a `fetch` verb
through a sanctioned API with the user's own token (RepeaterBook),
writing to the user overlay — never a scraper, never bundled.

**Where used.** Bandscope `feat/codes` (184 code entries, 18 external
links, migrations 010–011, `/codes` sub-tabs, Settings CRUD for both
collections; RepeaterBook pinned first in Software & directories as
the one directory Bandscope integrates with).

**Divergence.** One collection with a kind column rather than five
collections: the rows share shape (code/meaning/detail) and lifecycle,
and sub-tabs are a view concern. Morse timing logic is specified and
unit-tested in Rust (`morse_units`, PARIS) and mirrored in the
frontend player, rather than duplicated untested.

## 2026-12-18 — Propagation guidance: rules of thumb + live indices, offline-first

**Pattern.** "Which bands now?" is answered in layers, each labelled
with its confidence. (1) Curated day/night ratings
(poor/fair/good/excellent + a guidance sentence) live in the seed CSV
under the overlay lifecycle — rules of thumb a learner can edit, not
predictions. (2) Local solar geometry (elevation, sunrise/sunset,
greyline within an hour) is computed from the home location with
NOAA formulae, unit-tested against known places; without a home
location it estimates from the browser timezone and says so.
(3) Long-term context is bundled data: the WDC-SILSO monthly sunspot
series (1749–present, CC BY-NC 4.0, credited in the file header and
UI), charted as inline SVG with a 13-month smoothed line and the
current cycle highlighted; `fetch sunspots` refreshes the file.
(4) Current conditions (SFI, SSN, Kp, rolling A) are fetched
server-side from NOAA SWPC public JSON, cached 15 minutes, served
stale-and-flagged when offline, and interpreted in plain language —
indices without interpretation are jargon. The section lives at the
top of the Shortwave Guide rather than a new tab: nav is full, and
propagation is the Guide's first question. Band Reference links to it.

**Where used.** Bandscope `feat/propagation` (Guide propagation
section, Good-now/Day/Night band filters, migration 012 ratings,
`data/sunspots.csv`, `/api/propagation` + `/api/propagation/solar`).

**Divergence.** No VOACAP-style path prediction: ratings + indices +
greyline teach the rhythm without pretending to model a path. A-index
is a rolling 24 h mean of NOAA a-running values, labelled as such.

## 2026-12-19 — Janus indoctrination: standalone mode + public read, gated write

**Pattern.** A fleet app that can run alone keeps doing so:
`AUTH_MODE=standalone|janus`, standalone is the default and is
exactly the single-user app (implicit local admin, free-for-all
editing + logbook). Janus mode: reference data public-read,
personal layer login-only, writes role-gated (`read` = own logbook
+ personal read, `edit` = reference edits, `admin` = Settings/home),
logbook partitioned by owner `sub`, pre-Janus `local` entries
claimed by the first admin login. Authorization is one middleware
classifying (method, path) -> requirement and inserting a
`CurrentUser` extension; handlers keep their `State<SqlitePool>`
shape. Local hashed sessions + double-submit CSRF, same as Janus —
second copy, deliberately; extract on the third.

**Where used.** Bandscope `feat/janus-auth` (first consumer).
Periodic Lab copies this shape next.

**Divergence.** Janus itself has no standalone mode (it *is* the
identity server) and no public read. Bandscope home-location GET is
any-granted-user (guide/repeaters derive from it), writes admin-only.

**Lesson (same day, pre-test audit).** One issuer URL is not enough
in Docker: the public issuer (`http://localhost:8085`) is the
browser's host, but the consumer's api container calling discovery/
token/JWKS at that address reaches itself, and pointing the issuer
at `host.docker.internal` instead breaks the `iss` check and chip
links. Split them: `JANUS_ISSUER_URL` public (iss validation,
authorize/logout, deep-links), optional `JANUS_INTERNAL_URL` for
server-to-server calls, discovery fetched internally but required
to name the public issuer, token/JWKS endpoints rewritten onto
the internal base. Compose side mirrors Janus: pinned subnet/
gateway (Bandscope `172.21.0.0/24`, Janus `172.20.0.0/24` — each
app its own, so firewall rules can name one app), `extra_hosts`
pointing `host.docker.internal` at that gateway, never
`host-gateway`. Periodic Lab copies this too, with its own subnet.

## 2026-12-19 — Fleet user chip: consistent button, identity deep-links to Janus

**Pattern.** Every fleet app gets the same user-chip pull-down
top-right as Janus: avatar/name/chevron, keyboard accessible
(Escape closes + refocuses, outside click and navigation close).
Menu = app-local items first (Bandscope: My logbook), then identity
items deep-linking to Janus (`{issuer}/profile`,
`{issuer}/profile#api-keys`, `{issuer}/sessions`), divider, Log
out. No app duplicates the profile screen; Janus owns identity.

**Where used.** Janus (origin), Bandscope `feat/janus-auth` (second
copy). Periodic Lab later copies; widget-bank extraction still
waits for the pattern to repeat enough to be evidence.

## 2026-12-19 — Clubs: app-local groups keyed on sub, share-per-club

**Pattern.** Groups are the app's own side tables keyed on the Janus
`sub` (USER-MODEL rule: Janus knows identity, the app knows what a
club is). One owner (creator; manages membership, cannot leave —
delete instead, no transfer machinery until someone needs it),
members active/inactive with a human member-since date, join
requests approved by the owner, direct add from the `app_users`
picker. Sharing is a flag on the *membership row*, per club,
default off: sharing your personal logbook with one club says
nothing about another, and going inactive pauses sharing in both
directions. Logbook rows carry `club_id` (NULL = personal) +
`author_sub`, with `owner_sub = author` always naming a person;
every personal query filters `club_id IS NULL` or club rows leak
into the author's personal log. Visibility: club info discoverable
by any logged-in user (you cannot ask to join what you cannot
see), club log + shared logs active-member-only with 404 no-leak,
share flags visible only inside the club. Standalone mode answers
403 and hides the UI rather than faking a one-person membership
model.

**Where used.** Bandscope `feat/clubs-logbook-api` Phase B
(migration 014, `src/clubs.rs`, `/clubs`, logbook scope switcher).

**Divergence.** No club roles beyond owner/member, no ownership
transfer, no club API keys — deliberately minimal until real clubs
ask. Periodic Lab has no groups; if it grows them, this shape
(side tables on sub, per-group share opt-in) is the copy source.

## 2026-12-19 — Logbook API: introspected API keys, scopes from app roles

**Pattern.** A consumer app exposes a personal-data API under
`/api/v1/...` authenticated by Janus personal API keys: Bearer
`janus_...`, verified server-to-server via `POST /oauth/introspect`
with the app's client secret as Basic auth, `client_id` checked
against ours, `api` role required. Read vs write scope rides on
the ordinary app roles (`api`+`read`/`login` = GET only,
`api`+`edit`/`admin` = write, `api` alone = nothing) — no separate
scope vocabulary to keep in sync with Janus. Positive
introspection results cache 60 s keyed by the key's SHA-256 (never
the key; never logged), so revocation lags up to a minute —
documented in the API docs, the honest trade for not calling Janus
per request. A session cookie also works on the same endpoints
(user acts as themself, no `api` role, CSRF still enforced);
bearer requests skip CSRF because a key is not ambient authority.
Classification in the auth middleware marks `/api/v1/` handler-
enforced (it cannot introspect), and a fixed-window limiter
(120/min, 429 + Retry-After) runs *before* introspection. Bearer
requests draw on both a per-key bucket and a per-client-IP bucket
(X-Real-IP, else the last X-Forwarded-For hop nginx appended,
else the TCP peer): a per-key bucket alone lets rotating bad keys
amplify into Janus, which is the flood that matters. Session
requests limit per user, anonymous per IP. The CSRF exemption for
bearer keys applies only to `/api/v1/` with a non-empty token —
a stray Authorization header must not disarm CSRF on cookie-
authenticated writes elsewhere. Janus server-to-server calls use
one shared HTTP client with a 5 s timeout, so a blackholed
internal URL yields the documented 502 instead of hanging.
Standalone mode leaves the API open like everything else
standalone, and says so loudly in the docs. ADIF import dedupes on
callsign+datetime+band+mode and reports imported/skipped/errors
per record instead of failing the batch.

**Where used.** Bandscope `feat/clubs-logbook-api` Phase C
(`src/logbook_api.rs`, `/api-docs`, mock-Janus introspection tests).

**Divergence.** Personal logbook only; club logbooks excluded (a
club credential is a different design). Periodic Lab copying this
gets the introspection/cache/limiter shape from `auth.rs`; extract
on the third consumer, per the standing rule.

## 2026-12-19 — Notifications: app-local inbox, bell beside the chip

**Pattern.** Events worth surfacing outside the page where they
happened become per-recipient rows in the app's own DB, keyed on the
Janus `sub` (same side-table rule as clubs): kind, title/body/link
snapshots, actor sub + name snapshot, related entity id
(`ON DELETE SET NULL` so the notice outlives its subject), `read_at`,
`created_at`. Links are internal paths validated at insert — a
notification must never become an open-redirect vector. Self-actions
never notify the actor. Privacy choices never notify anyone (club
share toggles): a notification is a broadcast, so only events the
recipient is entitled to know about become rows. API is
recipient-scoped throughout — another user's notification id is a
404, no-leak — with list pagination + unread count, mark one/all
read (idempotent), delete own. UI: bell with unread badge (99+ cap)
immediately left of the user chip, dropdown inbox, click marks read
then navigates (awaited, so the POST cannot race page unload),
keyboard accessible (Escape closes, native tab order), modest
polling — 60 s, on focus/visibility, and a window event after
actions that can generate notifications; no websockets for an inbox.
Standalone mode: empty inbox, bell hidden — a single local user has
nobody to notify them, and faking it would be a second model.

**Where used.** Bandscope `feat/clubs-logbook-api` (migration 015,
`src/notifications.rs`, `NotificationBell.svelte`): club join
requested -> owner; approved/declined -> requester; added/removed/
deactivated/reactivated -> affected member; member left -> owner;
club deleted -> members.

**Divergence.** No email/push delivery, no preferences, no
cross-app inbox in Janus — each app notifies about its own events,
and Janus stays identity-only. If a second app grows a bell, this
table/API/component shape is the copy source; a fleet-wide inbox
would be a Janus design conversation, not an accident.

## 2026-12-19 — Change-backend wizard, second copy (Bandscope)

**Pattern.** Janus Phase 1.5's backend migration (test, migrate,
tell) copied to Bandscope with the divergences its data forces:
column kinds are Int/Text/**Real** (freq_hz, lat/lon — PG side
DOUBLE PRECISION, since REAL is float4 and would lose Hz
precision and break f64 decode through the Any driver);
migrations split into `migrations/sqlite/` (original files moved,
checksums unchanged) + `migrations/postgres/` (identity PKs,
BIGINT) at identical versions; all queries converted to the
portable subset (`?` → `$n`, `last_insert_rowid()` → `RETURNING
id`, `COLLATE NOCASE` → `lower()`); env is `DATABASE_URL` +
`BANDSCOPE_DB_SCHEMA` (named after `JANUS_DB_SCHEMA`); compose
passes both through and still has **no** Postgres service.
Exclusions: `sessions` + `auth_flows` (ephemeral); everything
durable copies as-is, overlay files untouched, Reload keeps
working after the switch. CLI twin `test-db` / `migrate-db`
shares `src/backend.rs` with the wizard, as in Janus.

**Where used.** Bandscope `feat/clubs-logbook-api`
(`src/db.rs`, `src/backend.rs`, Settings "Database backend"
panel). Gating is Travis's call (2026-12-19): wizard on the
Settings page; standalone's implicit local user can run it,
Janus mode requires the app admin role — which falls out of the
existing `/api/settings/` → Admin middleware classification, no
new auth code. No password re-entry (Bandscope has no local
password; identity is Janus's): admin role + CSRF + attempt rate
limiting (10/15 min per admin+IP) is the control. Maintenance
mode blocks writes + `/auth/` (503) during the copy but lets
reads and the status poll through — Janus blocks everything;
Bandscope's public-read half has no reason to go dark, and the
source is unchanged until restart.

**Divergence / lessons carried over.** Existence-first schema
probe (`pg_namespace`, `::text`/`::int` casts for the Any
driver), schema-scoped non-empty check and wipe, single-connection
probe before pool (real error vs pool timeout), categorized
errors with scrubbed detail, typed WIPE, sequence reset via
`setval(pg_get_serial_sequence(...))::bigint`, app never writes
`.env`. New here: `:memory:` SQLite migrates on the real pool
(the throwaway migration pool would migrate a vanishing
database); test pools are unique temp files for the same reason.
Audit fixes (2026-12-19): the source is read fully into memory
BEFORE the target is connected/inspected/wiped (a source-read
failure after a confirmed wipe must not destroy the target, let
alone an aliased only copy — regression-tested); the
target-is-current guard compares normalized identity (default
port, host case/localhost spellings, blank schema = public,
canonicalized SQLite path), never display strings; `search_path`
is always pinned (blank schema = `public`, no `, public`
fallthrough — Postgres's `"$user",public` default could land
tables in a user-named schema inspect/wipe never look in); the
non-empty row count is schema-qualified and its error propagates
instead of reading as 0.
SQLite→SQLite copy is integration-tested (all durable tables,
exclusions, WIPE guard, gating matrix, maintenance); the real
Postgres run is the operator's, as with Janus. Adding a table or
column means extending the `TABLES` spec in `src/backend.rs` in
the same commit — a spec test pins the exclusion list.

## Settings side-panel sections

**Pattern.** A settings page with many cards becomes a left
side-panel nav (Janus profile style): one section visible at a
time, hash deep-link per section (`/settings#database`), roving
tabindex with arrow/Home/End keys, active state, sticky nav that
collapses to a horizontal scroll row on narrow screens. Panels
stay mounted (`hidden`), so in-progress form state survives
section switches. Non-admins get a login/admin-required wall,
never broken panels; auth loading shows a plain loading state.

**Where used.** Janus profile page (origin); Bandscope Settings
(home, collections, notable, glossary, repeaters, codes, links,
database) 2026-12-19.

## Personal vs instance settings: home location

**Pattern.** A setting that describes the *viewer* is personal
data, not an admin setting, even when the first version had one
user and one row. Shape: per-user row keyed on `sub` (standalone
`local`), an instance default as fallback, effective = personal ??
default, and the UI labels which layer answered (`source`) so an
inherited default never masquerades as the viewer's own choice.
Clearing the personal value falls back instead of losing the
feature. The pre-existing singleton becomes the default, preserved
as-is; nobody's data moves and nobody is forced to re-enter it.
Privacy does not widen on rename: a formerly private value stays
private unless an admin explicitly opts it into public-reference
use (default off). Personal values are never public. Editing lives
where the user already is (user chip, inline on the page that uses
it), not behind the admin wall; Settings keeps only the default.

**Where used.** Bandscope home location 2026-12-19 (Travis spotted
it admin-only in Settings): `user_home_locations`, `/api/me/home`,
Settings → Default home location, repeater distances + guide solar
+ regions pin from the viewer's effective home. Supersedes the
"admin = Settings/home" line in the Janus-indoctrination entry
above.

## No-access state: authenticated but not granted

**Pattern.** Signing in and being granted an app are different
states, and the UI must not conflate either with anonymous. A Janus
user with no app role (or only `api`) gets a dedicated state —
"You have not been granted access to this application yet", app
name, their username, "an administrator must grant access in
Janus", Janus-home link, log out / switch user — on every gated
page (personal, settings, clubs, logbook), plus a banner on public
pages, which keep working. Never an empty personal page, never a
401 banner, never "log in" (they already did). The backend owns the
verdict: `/api/me` exposes `has_access` + `roles` so the frontend
never re-derives it from the role vocabulary, and gated 403s carry
the same plain-language reason. The user chip keeps showing
identity; its menu swaps personal links for the explanation.

**Where used.** Bandscope `feat/no-access` 2026-12-19:
`CurrentUser::has_access`, `lib/NoAccess.svelte`, layout banner.
Periodic Lab (and every later fleet app) should copy this shape.

## 2026-12-19 — Back-channel logout receiver (central logout reaches the app)

**Pattern.** Logging out of Janus must log you out of the app too,
even though the app session is a local cookie session that would
otherwise survive. Shape: Janus puts the central session id in the
ID token (`sid` claim); the app stores it on its local session row
(`sessions.janus_sid`, nullable — pre-feature sessions and an older
Janus without `sid` store NULL); on central logout Janus POSTs a
signed logout token (OIDC Back-Channel Logout: EdDSA, `events`
claim naming the backchannel-logout event, `sid`/`sub`, no `nonce`)
form-encoded to the app's registered `backchannel_logout_uri`. The
receiver verifies signature against the cached JWKS (refetch once on
unknown `kid` only — forged tokens must not make the app hammer
Janus), iss/aud/exp, the events claim, sid-and/or-sub present,
nonce absent (that check is what stops an ID token being replayed
as a logout token), then deletes: sid+sub → that user's sessions
from that central session; sid only → that central session's; sub
only → all the user's (the only path that reaches NULL-`janus_sid`
rows). 200 even when nothing matched (idempotent), 400 invalid,
`Cache-Control: no-store` on every response, 404 standalone. The
signature is the authentication: no cookie, no CSRF (the route is
`/auth/`, outside the `/api/` CSRF rule, and middleware-public so
the handler verifies itself). Deleting the session is not enough
for an open tab, which would still *look* logged in: the frontend
re-checks `/api/me` on window focus / visibilitychange→visible
(throttled + in-flight-deduped, Janus-mode-with-user only, a failed
fetch never flashes the UI to logged-out), and replacing the
reactive auth state drops chip/nav/gated UI.

**Where used.** Bandscope `feat/backchannel-logout`
(`POST /auth/backchannel-logout`, migration 017 both dialects,
`verify_logout_token` sharing `verify_signed_claims` with ID-token
verification, `refreshMe`/`installAuthRecheck` in
`web/src/lib/auth.svelte.ts`). Janus sender side built in parallel.

**Divergence / registration gotcha.** The registered URI is
server-to-server, so it is not the public URL: from inside the
Janus container `localhost` is Janus itself. Register
`http://host.docker.internal:8082/auth/backchannel-logout` — host
gateway name + Bandscope's published web port (nginx proxies
`/auth/` to the api) — and allow Janus's bridge subnet through any
host firewall to that port. This mirrors `JANUS_INTERNAL_URL` in
the opposite direction: every container-to-container-via-host hop
needs the gateway name, never localhost. Sessions stay excluded
from the backend-wizard copy spec (ephemeral), `janus_sid` and all:
after a backend migration everyone logs in again and re-links.

## 2026-12-20 — Fleet theme: shared neutrals, per-app accent, per-user choice

**Pattern.** One fleet theme, called *theme* — never "tokens"
(Travis: a token is an API key). Dark neutrals are shared across
apps (bg `#0b0f16`, surface `#111826`, surface-2 `#0e1420`, border
`#1e293b`, text `#e2e8f0`, muted `#94a3b8`) with shared semantic
colours (success `#34d399`, warn `#fbbf24`, danger `#f87171`);
each app keeps its own accent (Bandscope cyan `#22d3ee`). Light
theme is the shared light neutral set (bg `#f5f7fa`, surface
`#ffffff`, surface-2 `#eef1f5`, border `#d0d7de`, text `#1f2328`,
muted `#59636e`) with darker accent/semantic variants for contrast
on white (Bandscope accent `#0891b2`, success `#1a7f37`, warn
`#9a6700`, danger `#cf222e`). App-local variable names may alias
the shared ones (Bandscope `--panel`/`--panel-2` =
`--surface`/`--surface-2`) so existing components converge without
a rename sweep. Chrome colours go through variables; *data*
colours (spectrum lanes, map pins/regions, solar ratings) may stay
hardcoded — they encode meaning, not chrome, and are tuned against
the dark surface they sit on.

**Choice persistence.** The viewer's light/dark choice is personal
data with two layers: localStorage (`theme` key, read pre-paint in
`app.html` so there is no flash) is the cache, and for a granted
Janus user a per-user server row (`user_preferences`, keyed on
`sub`, `theme` CHECK `dark|light`) is authoritative — `/api/me`
reports it and it overrides localStorage on login, toggling
persists via `PUT /api/me/theme` (Personal requirement: any
granted user, never editor/admin) and still writes localStorage
as the pre-login cache. Unset server-side (`null`) keeps the local
choice until the first toggle writes it. Standalone, anonymous
and no-access viewers are localStorage-only: standalone never
calls the endpoint and never applies a stored `local` row over
localStorage (the endpoint still accepts the implicit local user,
uniform with `/api/me/home`, but the UI does not use it — in
standalone the browser is the one user there is). The preference
row migrates with the backend wizard like other per-user data.

**Where used.** Bandscope `feat/theme-harmonization` 2026-12-20
(migration 018 both dialects, `lib/theme.svelte.ts` after Periodic
Lab's reactive-theme shape, header toggle beside the user chip).
Periodic Lab already had the reactive value + localStorage half;
the shared neutrals, light set and server preference are the
harmonization it converges to.
