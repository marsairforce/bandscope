//! Janus indoctrination: AUTH_MODE=standalone|janus.
//!
//! Standalone is a feature, not a dev escape hatch: a fresh clone is
//! a working single-user app with an implicit local admin and no
//! identity server required. Janus mode makes the reference half
//! public-read, gates writes/settings behind roles, and partitions
//! the station logbook per user (owner = Janus `sub`).
//!
//! Central logout propagates back here: the ID token's `sid`
//! claim (Janus central session id) is stored on the local session
//! row, and `POST /auth/backchannel-logout` accepts Janus's signed
//! logout token (OIDC Back-Channel Logout) to delete the matching
//! local sessions server-to-server. The signature is the
//! authentication there — no cookie, no CSRF token (see the
//! handler). Standalone mode has no central session: 404.
//!
//! Rust note for Travis: authorization lives in ONE middleware that
//! classifies (method, path) -> Requirement and inserts a
//! `CurrentUser` extension. Handlers keep taking `State<Pool>` (the Any pool, src/db.rs)
//! as before; only the logbook handlers also take the extension.
//! That avoided rewriting every handler signature to carry auth.

use axum::{
    Json, Router,
    extract::{Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use crate::db::Pool;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

pub const SESSION_COOKIE: &str = "bandscope_session";
pub const CSRF_COOKIE: &str = "bandscope_csrf";
const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;
const FLOW_TTL_SECS: i64 = 600;
pub const LOCAL_SUB: &str = "local";
/// Server-to-server Janus calls (discovery, JWKS, token exchange,
/// API-key introspection) must fail, not hang, when the internal
/// URL blackholes: introspection then returns its documented 502.
const JANUS_HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn janus_http_client(timeout: std::time::Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .expect("build Janus HTTP client")
}

#[derive(Debug, Clone, PartialEq)]
pub enum AuthMode {
    Standalone,
    Janus,
}

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub mode: AuthMode,
    /// Public issuer: what browsers see, what `iss` must equal, and
    /// where chip deep-links point. Must match Janus `ISSUER_URL`.
    pub issuer_url: String,
    /// Server-to-server base for discovery/token/JWKS. Defaults to
    /// the issuer; set `JANUS_INTERNAL_URL` when the public issuer
    /// is not reachable from inside this container (the classic
    /// case: issuer `http://localhost:8085` is the browser's host,
    /// but `localhost` inside the api container is itself — use
    /// `http://host.docker.internal:8085` there instead).
    pub internal_url: String,
    pub client_id: String,
    pub client_secret: String,
    pub public_url: String,
    pub cookie_secure: bool,
}

impl AuthConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let mode = match std::env::var("AUTH_MODE")
            .unwrap_or_else(|_| "standalone".into())
            .to_ascii_lowercase()
            .as_str()
        {
            "standalone" => AuthMode::Standalone,
            "janus" => AuthMode::Janus,
            other => anyhow::bail!("AUTH_MODE must be standalone or janus, got '{other}'"),
        };
        let issuer_url = env_trim("JANUS_ISSUER_URL");
        let internal_url = {
            let v = env_trim("JANUS_INTERNAL_URL");
            if v.is_empty() { issuer_url.clone() } else { v }
        };
        let cfg = Self {
            mode,
            issuer_url,
            internal_url,
            client_id: std::env::var("JANUS_CLIENT_ID").unwrap_or_else(|_| "bandscope".into()),
            client_secret: std::env::var("JANUS_CLIENT_SECRET").unwrap_or_default(),
            public_url: env_trim("PUBLIC_URL"),
            cookie_secure: std::env::var("COOKIE_SECURE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false),
        };
        if cfg.mode == AuthMode::Janus {
            anyhow::ensure!(!cfg.issuer_url.is_empty(), "AUTH_MODE=janus needs JANUS_ISSUER_URL");
            anyhow::ensure!(!cfg.client_secret.is_empty(), "AUTH_MODE=janus needs JANUS_CLIENT_SECRET");
            anyhow::ensure!(!cfg.public_url.is_empty(), "AUTH_MODE=janus needs PUBLIC_URL");
        }
        Ok(cfg)
    }
    fn redirect_uri(&self) -> String {
        format!("{}/auth/callback", self.public_url)
    }
}

fn env_trim(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/')
        .to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct CurrentUser {
    pub sub: String,
    pub username: String,
    pub display_name: String,
    pub picture: Option<String>,
    pub colour: String,
    pub roles: Vec<String>,
}

impl CurrentUser {
    pub fn local() -> Self {
        Self {
            sub: LOCAL_SUB.into(),
            username: "local".into(),
            display_name: "Local user".into(),
            picture: None,
            colour: "#22d3ee".into(),
            roles: vec!["admin".into(), "edit".into(), "read".into(), "login".into()],
        }
    }
    fn has(&self, names: &[&str]) -> bool {
        self.roles.iter().any(|r| names.contains(&r.as_str()))
    }
    pub fn is_admin(&self) -> bool {
        self.has(&["admin"])
    }
    pub fn can_edit(&self) -> bool {
        self.has(&["edit", "editor", "admin"])
    }
    /// Any app role that means "may use the personal layer". `api`
    /// alone does not: it gates API keys, not a browser session.
    pub fn can_use_personal(&self) -> bool {
        self.has(&["login", "read", "viewer", "edit", "editor", "admin"])
    }
    /// "Has access to this application" for /api/me: an
    /// authenticated Janus user without any personal-layer role
    /// (no roles at all, or only `api`) has signed in but not been
    /// granted Bandscope yet — the UI shows a dedicated no-access
    /// state for them instead of empty personal pages / 403s.
    pub fn has_access(&self) -> bool {
        self.can_use_personal()
    }
    /// API-key scopes (Phase C): the `api` role gates the key
    /// itself; read vs write rides on the ordinary app roles.
    pub fn can_read_via_api(&self) -> bool {
        self.can_use_personal()
    }
    pub fn can_write_via_api(&self) -> bool {
        self.can_edit()
    }
}

#[derive(Clone)]
pub struct AuthState {
    pub pool: Pool,
    pub config: Arc<AuthConfig>,
    discovery: Arc<RwLock<Option<Discovery>>>,
    /// Positive API-key introspection results, keyed by SHA-256 of
    /// the key (never the key itself), 60 s TTL. A revoked key can
    /// therefore live up to a minute here — the documented trade for
    /// not calling Janus on every ham-software request.
    introspection_cache: Arc<RwLock<HashMap<String, (i64, CurrentUser)>>>,
    /// Fixed-window rate limiter for /api/v1: key -> (window, count).
    rate_limits: Arc<std::sync::Mutex<HashMap<String, (i64, i64)>>>,
    /// Shared Janus HTTP client (connection reuse + timeout above);
    /// reqwest::Client is an Arc inside, so cloning state is cheap.
    http: reqwest::Client,
}

impl AuthState {
    pub fn new(pool: Pool, config: AuthConfig) -> Self {
        Self {
            pool,
            config: Arc::new(config),
            discovery: Arc::new(RwLock::new(None)),
            introspection_cache: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(std::sync::Mutex::new(HashMap::new())),
            http: janus_http_client(JANUS_HTTP_TIMEOUT),
        }
    }

    pub fn is_janus(&self) -> bool {
        self.config.mode == AuthMode::Janus
    }

    /// Fixed-window limiter: `limit` requests per 60 s window per
    /// key (API-key hash, user sub, or IP — caller chooses). Returns
    /// false when the caller should answer 429.
    pub fn rate_limit_ok(&self, key: &str, limit: i64) -> bool {
        let window = now() / 60;
        let mut map = self.rate_limits.lock().unwrap();
        // Opportunistic prune so the map cannot grow unboundedly.
        if map.len() > 4096 {
            map.retain(|_, (w, _)| *w == window);
        }
        let entry = map.entry(key.to_string()).or_insert((window, 0));
        if entry.0 != window {
            *entry = (window, 0);
        }
        entry.1 += 1;
        entry.1 <= limit
    }

    /// Verify a Janus personal API key (`janus_...`) via RFC 7662
    /// introspection, authenticating as this app with the client
    /// secret (Basic). The key must belong to *this* application
    /// (client_id check — Janus enforces it too, belt and braces)
    /// and its owner must still hold the `api` role here.
    /// Errors: 401 inactive/unknown/wrong-app key, 403 active key
    /// without the api role, 502 Janus unreachable or our client
    /// credentials refused. The key is never logged.
    pub async fn introspect_api_key(&self, key: &str) -> Result<CurrentUser, StatusCode> {
        if !key.starts_with("janus_") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let cache_key = hash_token(key);
        if let Some((expires, user)) = self.introspection_cache.read().await.get(&cache_key) {
            if *expires > now() {
                return Ok(user.clone());
            }
        }
        let url = format!("{}/oauth/introspect", self.config.internal_url);
        let basic = base64::engine::general_purpose::STANDARD.encode(format!(
            "{}:{}",
            self.config.client_id, self.config.client_secret
        ));
        let resp = self
            .http
            .post(&url)
            .header(header::AUTHORIZATION, format!("Basic {basic}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(format!("token={}", pct(key)))
            .send()
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        if !resp.status().is_success() {
            // invalid_client etc. is our configuration, not the
            // caller's key — do not blame the key.
            return Err(StatusCode::BAD_GATEWAY);
        }
        let text = resp.text().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        let body: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| StatusCode::BAD_GATEWAY)?;
        if body["active"].as_bool() != Some(true) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if body["client_id"].as_str() != Some(self.config.client_id.as_str()) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let sub = body["sub"].as_str().unwrap_or("").to_string();
        if sub.is_empty() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let roles: Vec<String> = body["roles"]
            .as_array()
            .map(|a| a.iter().filter_map(|r| r.as_str().map(String::from)).collect())
            .unwrap_or_default();
        if !roles.iter().any(|r| r == "api") {
            return Err(StatusCode::FORBIDDEN);
        }
        let username = body["username"].as_str().unwrap_or("").to_string();
        // Enrich from the local side table when this user has ever
        // logged in through the browser; an API-only user still works.
        let local: Option<(String, String, Option<String>, String)> = sqlx::query_as(
            "SELECT username, display_name, picture, colour FROM app_users WHERE sub = $1",
        )
        .bind(&sub)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let user = match local {
            Some((u, display_name, picture, colour)) => CurrentUser {
                sub,
                username: if u.is_empty() { username } else { u },
                display_name,
                picture,
                colour,
                roles,
            },
            None => CurrentUser {
                sub,
                display_name: username.clone(),
                username,
                picture: None,
                colour: "#22d3ee".into(),
                roles,
            },
        };
        self.introspection_cache
            .write()
            .await
            .insert(cache_key, (now() + 60, user.clone()));
        Ok(user)
    }
}

#[derive(Debug, Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    end_session_endpoint: Option<String>,
    #[serde(skip)]
    jwks: serde_json::Value,
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn random_token() -> String {
    let mut buf = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

pub(crate) fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

fn set_cookie(name: &str, value: &str, http_only: bool, secure: bool, max_age: i64) -> String {
    let mut c = format!("{name}={value}; Path=/; SameSite=Lax; Max-Age={max_age}");
    if http_only {
        c.push_str("; HttpOnly");
    }
    if secure {
        c.push_str("; Secure");
    }
    c
}

// ---------- route classification ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    Public,
    /// Logged in with a personal-layer role (logbook, repeaters,
    /// own home location).
    Personal,
    /// Reference-data mutations.
    Editor,
    /// Settings + instance-default home-location writes.
    Admin,
}

pub fn classify(method: &Method, path: &str, query: Option<&str>) -> Requirement {
    if path == "/api/health" || path == "/api/me" || path.starts_with("/auth/") {
        return Requirement::Public;
    }
    let write = !matches!(*method, Method::GET | Method::HEAD);
    // Deleted-row views are an editor tool, not public reference.
    let include_deleted = query
        .map(|q| q.split('&').any(|p| p == "include_deleted=1"))
        .unwrap_or(false);

    // Phase C logbook API: authentication is bearer-key OR session,
    // enforced in the handler (src/logbook_api.rs) because it needs
    // Janus introspection, which classification cannot do. Public
    // here means "middleware does not decide", not "open" — the
    // handler 401s anonymous callers in Janus mode.
    if path.starts_with("/api/v1/") {
        return Requirement::Public;
    }
    // Clubs (Phase B): discovery and everything else needs a login
    // with a personal-layer role; finer rules (owner, active member,
    // share flag) live in src/clubs.rs. In standalone mode the
    // handlers answer 403 "clubs require Janus mode".
    if path.starts_with("/api/clubs") || path == "/api/club-users" {
        return Requirement::Personal;
    }
    // Notifications are a personal inbox: any personal-layer role,
    // recipient-scoped in src/notifications.rs. Standalone answers
    // empty there (single local user, bell hidden).
    if path.starts_with("/api/notifications") {
        return Requirement::Personal;
    }
    if path.starts_with("/api/log") || path.starts_with("/api/repeaters") {
        return if write { Requirement::Editor } else { Requirement::Personal }
            .max_personal_for_log(path);
    }
    if path == "/api/me/home" || path == "/api/me/theme" {
        // Home and theme are personal data keyed on the viewer's
        // sub; any personal-layer role may read/write their own.
        // (Theme reads ride on the public /api/me; only the write
        // is classified here, but Personal covers both verbs.)
        return Requirement::Personal;
    }
    if path == "/api/settings/home" {
        // The instance default. Writes are admin-only. Reads pass
        // the middleware so the handler can apply the privacy rule:
        // personal-layer users may see the fallback, anonymous
        // visitors only when an admin explicitly marked it a
        // public reference point (default off; coordinates that
        // were private stay private).
        return if write { Requirement::Admin } else { Requirement::Public };
    }
    if path.starts_with("/api/settings/") {
        return Requirement::Admin;
    }
    if path.starts_with("/api/") {
        if write || include_deleted {
            return Requirement::Editor;
        }
        return Requirement::Public;
    }
    Requirement::Public
}

impl Requirement {
    /// Logbook writes are personal, not editor: any logged-in user
    /// keeps their own log even with read-level access. Repeater
    /// writes stay editor (shared user-layer reference data).
    fn max_personal_for_log(self, path: &str) -> Requirement {
        if path.starts_with("/api/log") {
            Requirement::Personal
        } else {
            self
        }
    }
}

pub fn authorize(req: Requirement, user: Option<&CurrentUser>) -> Result<(), StatusCode> {
    match req {
        Requirement::Public => Ok(()),
        Requirement::Personal => match user {
            None => Err(StatusCode::UNAUTHORIZED),
            Some(u) if u.can_use_personal() => Ok(()),
            Some(_) => Err(StatusCode::FORBIDDEN),
        },
        Requirement::Editor => match user {
            None => Err(StatusCode::UNAUTHORIZED),
            Some(u) if u.can_edit() => Ok(()),
            Some(_) => Err(StatusCode::FORBIDDEN),
        },
        Requirement::Admin => match user {
            None => Err(StatusCode::UNAUTHORIZED),
            Some(u) if u.is_admin() => Ok(()),
            Some(_) => Err(StatusCode::FORBIDDEN),
        },
    }
}

// ---------- sessions ----------

async fn resolve_session(state: &AuthState, headers: &HeaderMap) -> Option<(CurrentUser, String)> {
    let token = cookie_value(headers, SESSION_COOKIE)?;
    let row: Option<(String, String, String, Option<String>, String, String, String, i64)> =
        sqlx::query_as(
            "SELECT s.sub, u.username, u.display_name, u.picture, u.colour, u.roles_json, \
             s.csrf_hash, s.expires_at FROM sessions s JOIN app_users u ON u.sub = s.sub \
             WHERE s.token_hash = $1",
        )
        .bind(hash_token(&token))
        .fetch_optional(&state.pool)
        .await
        .ok()?;
    let (sub, username, display_name, picture, colour, roles_json, csrf_hash, expires_at) = row?;
    if expires_at <= now() {
        let _ = sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(hash_token(&token))
            .execute(&state.pool)
            .await;
        return None;
    }
    let _ = sqlx::query("UPDATE sessions SET last_seen_at = $1 WHERE token_hash = $2")
        .bind(now())
        .bind(hash_token(&token))
        .execute(&state.pool)
        .await;
    Some((
        CurrentUser {
            sub,
            username,
            display_name,
            picture,
            colour,
            roles: serde_json::from_str(&roles_json).unwrap_or_default(),
        },
        csrf_hash,
    ))
}

/// The one CSRF exemption: a non-empty bearer API key on the
/// handler-authenticated `/api/v1/` surface. A key is not ambient
/// authority (no browser attaches it automatically) and the handler
/// authenticates it, ignoring any session cookie. Everywhere else
/// a stray `Authorization: Bearer ...` header must not disarm CSRF
/// for a cookie-authenticated write, and an empty bearer on
/// `/api/v1/` falls back to the session — ambient again, so CSRF
/// applies. Token parsing mirrors logbook_api::caller (strip the
/// scheme, trim, require non-empty).
fn csrf_exempt(path: &str, authorization: Option<&str>) -> bool {
    path.starts_with("/api/v1/")
        && authorization
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|token| !token.trim().is_empty())
}

pub async fn auth_middleware(
    State(state): State<AuthState>,
    mut req: Request,
    next: Next,
) -> Response {
    if state.config.mode == AuthMode::Standalone {
        // Clubs are Janus-only; answer here so even a body-less POST
        // gets the documented 403 instead of an extractor 415.
        let path = req.uri().path();
        if path.starts_with("/api/clubs") || path == "/api/club-users" {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "clubs require Janus mode (AUTH_MODE=janus); standalone is single-user"
                })),
            )
                .into_response();
        }
        req.extensions_mut().insert(CurrentUser::local());
        return next.run(req).await;
    }
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(|s| s.to_string());
    let resolved = resolve_session(&state, req.headers()).await;
    let user = resolved.as_ref().map(|(u, _)| u.clone());

    let requirement = classify(&method, &path, query.as_deref());
    if let Err(status) = authorize(requirement, user.as_ref()) {
        let msg = if status == StatusCode::UNAUTHORIZED {
            "login required"
        } else if user.as_ref().is_some_and(|u| !u.has_access()) {
            // Signed in, but no Bandscope role granted yet: say
            // so plainly instead of a bare "insufficient role".
            "You have not been granted access to this application yet"
        } else {
            "insufficient role"
        };
        return (status, Json(serde_json::json!({ "error": msg }))).into_response();
    }
    // CSRF: cookie sessions are ambient authority, so mutating API
    // calls must echo the csrf cookie in a header (double-submit),
    // bound to the session row's hash.
    let write = !matches!(method, Method::GET | Method::HEAD);
    let csrf_exempt = csrf_exempt(
        &path,
        req.headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    );
    if write && path.starts_with("/api/") && !csrf_exempt {
        if let Some((_, csrf_hash)) = &resolved {
            let header_token = req
                .headers()
                .get("x-csrf-token")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let cookie_token = cookie_value(req.headers(), CSRF_COOKIE).unwrap_or_default();
            if header_token.is_empty()
                || header_token != cookie_token
                || hash_token(header_token) != *csrf_hash
            {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({ "error": "csrf check failed" })),
                )
                    .into_response();
            }
        }
    }
    if let Some(u) = user {
        req.extensions_mut().insert(u);
    }
    next.run(req).await
}

// ---------- OIDC ----------

/// Rewrite a discovery endpoint from the public issuer origin to
/// the internal base, for endpoints this server calls itself
/// (token, JWKS). Browser-facing endpoints (authorize, end-session)
/// keep the public origin. Endpoints not under the issuer are left
/// untouched.
fn rewrite_to_internal(endpoint: &str, issuer: &str, internal: &str) -> String {
    if internal == issuer {
        return endpoint.to_string();
    }
    match endpoint.strip_prefix(issuer) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            format!("{internal}{rest}")
        }
        _ => endpoint.to_string(),
    }
}

async fn discovery(state: &AuthState, force: bool) -> anyhow::Result<Discovery> {
    if !force {
        if let Some(d) = state.discovery.read().await.clone() {
            return Ok(d);
        }
    }
    // Fetch via the internal base (reachable from this container),
    // but the document must still name the public issuer — that is
    // the identity tokens are checked against.
    let url = format!(
        "{}/.well-known/openid-configuration",
        state.config.internal_url
    );
    let text = state
        .http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let mut disc: Discovery = serde_json::from_str(&text)?;
    anyhow::ensure!(
        disc.issuer.trim_end_matches('/') == state.config.issuer_url,
        "discovery issuer mismatch: Janus says '{}', JANUS_ISSUER_URL is '{}'",
        disc.issuer,
        state.config.issuer_url
    );
    disc.token_endpoint = rewrite_to_internal(
        &disc.token_endpoint,
        &state.config.issuer_url,
        &state.config.internal_url,
    );
    disc.jwks_uri = rewrite_to_internal(
        &disc.jwks_uri,
        &state.config.issuer_url,
        &state.config.internal_url,
    );
    let jwks_text = state
        .http
        .get(&disc.jwks_uri)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    disc.jwks = serde_json::from_str(&jwks_text)?;
    *state.discovery.write().await = Some(disc.clone());
    Ok(disc)
}

/// Verify a Janus-signed token against the cached JWKS, refetching
/// discovery/JWKS exactly once when the `kid` is unknown (key
/// rotation) — and only then, so forged tokens cannot make us
/// hammer Janus. The error's bool is "discovery itself failed"
/// (Janus unreachable: the token was never judged) versus "token
/// invalid", because callers answer those differently. Discovery
/// rides `JANUS_INTERNAL_URL` like every server-to-server call.
async fn verify_with_jwks_refetch<T>(
    state: &AuthState,
    verify: impl Fn(&serde_json::Value) -> anyhow::Result<T>,
) -> Result<T, (bool, anyhow::Error)> {
    let disc = discovery(state, false).await.map_err(|e| (true, e))?;
    match verify(&disc.jwks) {
        Ok(v) => Ok(v),
        Err(first) if first.to_string() == "unknown kid" => {
            let fresh = discovery(state, true).await.map_err(|e| (true, e))?;
            verify(&fresh.jwks).map_err(|_| (false, first))
        }
        Err(e) => Err((false, e)),
    }
}

// iss/aud/exp/nonce already verified in verify_id_token; kept in
// the struct so the claim shape is documented in one place.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct Claims {
    iss: String,
    sub: String,
    aud: String,
    exp: i64,
    #[serde(default)]
    nonce: Option<String>,
    /// Janus central session id, stored on the local session so a
    /// back-channel logout token can find it again. Optional: an
    /// older Janus sends no `sid`, and those sessions simply have
    /// no central-session link (sub-only logout still reaches them).
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    preferred_username: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    picture: Option<String>,
    #[serde(default)]
    colour: Option<String>,
    #[serde(default)]
    roles: Vec<String>,
}

/// Verify an EdDSA JWT's signature against a JWKS document and
/// return its claims, unchecked beyond the signature. Shared by
/// ID tokens and back-channel logout tokens — the claim rules
/// differ, the cryptography must not. An unknown `kid` is reported
/// with that exact phrase so callers can refetch JWKS once (key
/// rotation) instead of refetching on every forged token.
fn verify_signed_claims(
    token: &str,
    jwks: &serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    let parts: Vec<&str> = token.split('.').collect();
    anyhow::ensure!(parts.len() == 3, "malformed JWT");
    let header: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0])?)?;
    anyhow::ensure!(header["alg"] == "EdDSA", "unexpected alg");
    let kid = header["kid"].as_str().unwrap_or("");
    let key = jwks["keys"]
        .as_array()
        .and_then(|keys| keys.iter().find(|k| k["kid"].as_str() == Some(kid)))
        .ok_or_else(|| anyhow::anyhow!("unknown kid"))?;
    anyhow::ensure!(key["kty"] == "OKP" && key["crv"] == "Ed25519", "unexpected key type");
    let x = key["x"].as_str().ok_or_else(|| anyhow::anyhow!("key has no x"))?;
    let key_bytes: [u8; 32] = URL_SAFE_NO_PAD
        .decode(x)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("bad key length"))?;
    let verifying = VerifyingKey::from_bytes(&key_bytes)?;
    let sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(parts[2])?
        .try_into()
        .map_err(|_| anyhow::anyhow!("bad signature length"))?;
    verifying.verify_strict(
        format!("{}.{}", parts[0], parts[1]).as_bytes(),
        &Signature::from_bytes(&sig_bytes),
    )?;
    let claims: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1])?)?;
    Ok(claims)
}

fn check_iss_aud_exp(
    claims: &serde_json::Value,
    issuer: &str,
    audience: &str,
    at: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        claims["iss"].as_str().map(|s| s.trim_end_matches('/')) == Some(issuer),
        "issuer mismatch"
    );
    anyhow::ensure!(claims["aud"].as_str() == Some(audience), "audience mismatch");
    anyhow::ensure!(claims["exp"].as_i64().unwrap_or(0) > at, "token expired");
    Ok(())
}

/// Verify an EdDSA ID token against a JWKS document. Pure function:
/// the test suite signs with a throwaway keypair and checks every
/// rejection path (bad signature, aud, exp, nonce, alg confusion).
pub fn verify_id_token(
    token: &str,
    jwks: &serde_json::Value,
    issuer: &str,
    audience: &str,
    nonce: &str,
    at: i64,
) -> anyhow::Result<serde_json::Value> {
    let claims = verify_signed_claims(token, jwks)?;
    check_iss_aud_exp(&claims, issuer, audience, at)?;
    anyhow::ensure!(claims["nonce"].as_str() == Some(nonce), "nonce mismatch");
    anyhow::ensure!(claims["sub"].as_str().is_some_and(|s| !s.is_empty()), "no subject");
    Ok(claims)
}

/// The one event a back-channel logout token must carry
/// (OIDC Back-Channel Logout 1.0 §2.4).
pub const BACKCHANNEL_LOGOUT_EVENT: &str =
    "http://schemas.openid.net/event/backchannel-logout";

/// What a verified logout token asks us to delete: a central
/// session (`sid`), a whole user (`sub`), or both. At least one
/// is always present — verification enforces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoutRequest {
    pub sid: Option<String>,
    pub sub: Option<String>,
}

/// Verify a back-channel logout token against a JWKS document.
/// Pure, like `verify_id_token`. Beyond signature/iss/aud/exp, the
/// spec's receiver rules (§2.6): the `events` claim must contain
/// the back-channel-logout event, `sid` and/or `sub` must be
/// present (non-empty strings when present), and a `nonce` claim
/// must NOT be present — that last one is what stops an ID token
/// being replayed here as a logout token.
pub fn verify_logout_token(
    token: &str,
    jwks: &serde_json::Value,
    issuer: &str,
    audience: &str,
    at: i64,
) -> anyhow::Result<LogoutRequest> {
    let claims = verify_signed_claims(token, jwks)?;
    check_iss_aud_exp(&claims, issuer, audience, at)?;
    anyhow::ensure!(
        claims.get("nonce").is_none(),
        "logout token must not carry a nonce"
    );
    anyhow::ensure!(
        claims["events"]
            .as_object()
            .is_some_and(|events| events.contains_key(BACKCHANNEL_LOGOUT_EVENT)),
        "missing backchannel-logout event"
    );
    let claim = |name: &str| -> anyhow::Result<Option<String>> {
        match claims.get(name) {
            None => Ok(None),
            Some(v) => v
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| Some(s.to_string()))
                .ok_or_else(|| anyhow::anyhow!("{name} is not a non-empty string")),
        }
    };
    let sid = claim("sid")?;
    let sub = claim("sub")?;
    anyhow::ensure!(sid.is_some() || sub.is_some(), "logout token has neither sid nor sub");
    Ok(LogoutRequest { sid, sub })
}

/// Delete the local sessions a verified logout token names.
/// `sid` present: exactly the sessions minted from that central
/// session (and, when `sub` is also present, only that user's —
/// a sid must never delete another user's row). `sub` only: every
/// session that user holds here, including pre-`sid` rows whose
/// `janus_sid` is NULL. Zero rows deleted is success: the session
/// may already be gone, and logout is idempotent.
async fn delete_sessions_for_logout(
    pool: &Pool,
    request: &LogoutRequest,
) -> sqlx::Result<u64> {
    let result = match (&request.sid, &request.sub) {
        (Some(sid), Some(sub)) => {
            sqlx::query("DELETE FROM sessions WHERE janus_sid = $1 AND sub = $2")
                .bind(sid)
                .bind(sub)
                .execute(pool)
                .await?
        }
        (Some(sid), None) => {
            sqlx::query("DELETE FROM sessions WHERE janus_sid = $1")
                .bind(sid)
                .execute(pool)
                .await?
        }
        (None, Some(sub)) => {
            sqlx::query("DELETE FROM sessions WHERE sub = $1")
                .bind(sub)
                .execute(pool)
                .await?
        }
        // verify_logout_token rejects this; unreachable in practice.
        (None, None) => return Ok(0),
    };
    Ok(result.rows_affected())
}

fn html_error(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        axum::response::Html(format!(
            "<!doctype html><html><head><meta charset=utf-8><title>Login failed</title></head>\
             <body style=\"font-family:system-ui;background:#0b0f16;color:#e2e8f0;padding:3rem\">\
             <h1>Login failed</h1><p>{message}</p><p><a href=\"/\" style=\"color:#22d3ee\">Back to Bandscope</a></p></body></html>"
        )),
    )
        .into_response()
}

async fn login(State(state): State<AuthState>) -> Response {
    if state.config.mode == AuthMode::Standalone {
        return Redirect::to("/").into_response();
    }
    let disc = match discovery(&state, false).await {
        Ok(d) => d,
        Err(e) => return html_error(&format!("Cannot reach Janus: {e}")),
    };
    let flow_state = random_token();
    let nonce = random_token();
    let verifier = random_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let t = now();
    let _ = sqlx::query("DELETE FROM auth_flows WHERE expires_at <= $1")
        .bind(t)
        .execute(&state.pool)
        .await;
    if let Err(e) = sqlx::query(
        "INSERT INTO auth_flows (state_hash, nonce, code_verifier, created_at, expires_at) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(hash_token(&flow_state))
    .bind(&nonce)
    .bind(&verifier)
    .bind(t)
    .bind(t + FLOW_TTL_SECS)
    .execute(&state.pool)
    .await
    {
        return html_error(&format!("Could not start login: {e}"));
    }
    let url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&nonce={}\
         &code_challenge={}&code_challenge_method=S256",
        disc.authorization_endpoint,
        pct(&state.config.client_id),
        pct(&state.config.redirect_uri()),
        pct("openid profile email"),
        pct(&flow_state),
        pct(&nonce),
        pct(&challenge),
    );
    Redirect::to(&url).into_response()
}

async fn callback(
    State(state): State<AuthState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    if state.config.mode == AuthMode::Standalone {
        return Redirect::to("/").into_response();
    }
    if let Some(err) = params.get("error") {
        return html_error(&format!("Janus refused the login ({err})."));
    }
    let (Some(code), Some(flow_state)) = (params.get("code"), params.get("state")) else {
        return html_error("Missing code or state.");
    };
    // Single-use flow row: delete as we read it.
    let flow: Option<(String, String, i64)> = sqlx::query_as(
        "DELETE FROM auth_flows WHERE state_hash = $1 RETURNING nonce, code_verifier, expires_at",
    )
    .bind(hash_token(flow_state))
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((nonce, verifier, expires_at)) = flow else {
        return html_error("Login session expired or already used. Try again.");
    };
    if expires_at <= now() {
        return html_error("Login session expired. Try again.");
    }
    let disc = match discovery(&state, false).await {
        Ok(d) => d,
        Err(e) => return html_error(&format!("Cannot reach Janus: {e}")),
    };
    // Code exchange, server to server, client secret as Basic auth —
    // the pre-shared app key proving this really is Bandscope.
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&code_verifier={}",
        pct(code),
        pct(&state.config.redirect_uri()),
        pct(&verifier),
    );
    let basic = base64::engine::general_purpose::STANDARD.encode(format!(
        "{}:{}",
        state.config.client_id, state.config.client_secret
    ));
    let token_resp = state
        .http
        .post(&disc.token_endpoint)
        .header(header::AUTHORIZATION, format!("Basic {basic}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await;
    let token_json: serde_json::Value = match token_resp {
        Ok(r) if r.status().is_success() => match r.text().await {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => return html_error(&format!("Bad token response: {e}")),
            },
            Err(e) => return html_error(&format!("Bad token response: {e}")),
        },
        Ok(r) => {
            let status = r.status();
            let text = r.text().await.unwrap_or_default();
            return html_error(&format!("Token exchange failed ({status}): {text}"));
        }
        Err(e) => return html_error(&format!("Cannot reach Janus token endpoint: {e}")),
    };
    let Some(id_token) = token_json["id_token"].as_str() else {
        return html_error("Token response had no id_token.");
    };
    // Verify against the cached JWKS; on unknown kid refetch once
    // (key rotation). See verify_with_jwks_refetch.
    let claims = match verify_with_jwks_refetch(&state, |jwks| {
        verify_id_token(
            id_token,
            jwks,
            &state.config.issuer_url,
            &state.config.client_id,
            &nonce,
            now(),
        )
    })
    .await
    {
        Ok(c) => c,
        Err((_, e)) => return html_error(&format!("ID token rejected: {e}")),
    };
    let claims: Claims = match serde_json::from_value(claims) {
        Ok(c) => c,
        Err(e) => return html_error(&format!("Unusable claims: {e}")),
    };
    let username = claims.preferred_username.clone().unwrap_or_default();
    let display_name = claims
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| username.clone());
    let colour = claims.colour.clone().unwrap_or_else(|| "#22d3ee".into());
    let t = now();
    let upsert = sqlx::query(
        "INSERT INTO app_users (sub, username, display_name, picture, colour, roles_json, \
         first_seen_at, last_login_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT(sub) DO UPDATE SET username = excluded.username, \
           display_name = excluded.display_name, picture = excluded.picture, \
           colour = excluded.colour, roles_json = excluded.roles_json, \
           last_login_at = excluded.last_login_at",
    )
    .bind(&claims.sub)
    .bind(&username)
    .bind(&display_name)
    .bind(&claims.picture)
    .bind(&colour)
    .bind(serde_json::json!(claims.roles).to_string())
    .bind(t)
    .bind(t)
    .execute(&state.pool)
    .await;
    if let Err(e) = upsert {
        return html_error(&format!("Could not record user: {e}"));
    }
    // Claim path: pre-Janus logbook entries belong to 'local'. The
    // first admin to log in adopts them; after that none remain.
    if claims.roles.iter().any(|r| r == "admin") {
        if let Ok(claimed) = adopt_pre_janus_entries(&state.pool, &claims.sub).await {
            if claimed > 0 {
                println!(
                    "auth: admin {} claimed {} pre-Janus logbook entries",
                    username, claimed
                );
            }
        }
    }
    let session_token = random_token();
    let csrf_token = random_token();
    // Record the Janus central session id (`sid`) when Janus sent
    // one, so a later back-channel logout token can delete exactly
    // this session. Missing/empty sid (older Janus) stores NULL.
    let janus_sid = claims.sid.clone().filter(|s| !s.is_empty());
    if let Err(e) = sqlx::query(
        "INSERT INTO sessions (token_hash, sub, csrf_hash, created_at, expires_at, \
         last_seen_at, janus_sid) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(hash_token(&session_token))
    .bind(&claims.sub)
    .bind(hash_token(&csrf_token))
    .bind(t)
    .bind(t + SESSION_TTL_SECS)
    .bind(t)
    .bind(&janus_sid)
    .execute(&state.pool)
    .await
    {
        return html_error(&format!("Could not create session: {e}"));
    }
    let mut resp = Redirect::to("/").into_response();
    let h = resp.headers_mut();
    h.append(
        header::SET_COOKIE,
        set_cookie(SESSION_COOKIE, &session_token, true, state.config.cookie_secure, SESSION_TTL_SECS)
            .parse()
            .unwrap(),
    );
    h.append(
        header::SET_COOKIE,
        set_cookie(CSRF_COOKIE, &csrf_token, false, state.config.cookie_secure, SESSION_TTL_SECS)
            .parse()
            .unwrap(),
    );
    resp
}

/// Adopt pre-Janus personal entries (`owner_sub = 'local'`, no
/// club) for the first admin. `author_sub = 'local'` on those rows
/// becomes the adopter too, so shared/club views can show "Logged
/// by" instead of nobody; a non-'local' author is preserved, and
/// rows owned by anyone else (or club rows) are untouched.
async fn adopt_pre_janus_entries(pool: &Pool, adopter_sub: &str) -> sqlx::Result<u64> {
    let result = sqlx::query(
        "UPDATE log_entries SET owner_sub = $1,          author_sub = CASE WHEN author_sub = $2 THEN $3 ELSE author_sub END          WHERE owner_sub = $4 AND club_id IS NULL",
    )
    .bind(adopter_sub)
    .bind(LOCAL_SUB)
    .bind(adopter_sub)
    .bind(LOCAL_SUB)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

async fn logout(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie_value(&headers, SESSION_COOKIE) {
        let _ = sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(hash_token(&token))
            .execute(&state.pool)
            .await;
    }
    // End the Janus central session too, landing back here via the
    // registered post-logout redirect.
    let target = if state.config.mode == AuthMode::Janus {
        match discovery(&state, false).await {
            Ok(disc) => {
                let end = disc
                    .end_session_endpoint
                    .unwrap_or_else(|| format!("{}/logout", state.config.issuer_url));
                format!(
                    "{}?post_logout_redirect_uri={}",
                    end,
                    pct(&format!("{}/", state.config.public_url))
                )
            }
            Err(_) => "/".to_string(),
        }
    } else {
        "/".to_string()
    };
    let mut resp = Json(serde_json::json!({ "ok": true, "redirect": target })).into_response();
    let h = resp.headers_mut();
    h.append(
        header::SET_COOKIE,
        set_cookie(SESSION_COOKIE, "", true, state.config.cookie_secure, 0)
            .parse()
            .unwrap(),
    );
    h.append(
        header::SET_COOKIE,
        set_cookie(CSRF_COOKIE, "", false, state.config.cookie_secure, 0)
            .parse()
            .unwrap(),
    );
    resp
}

/// Percent-decode one `application/x-www-form-urlencoded` value
/// (`+` is a space in this encoding). None on a malformed escape
/// or non-UTF-8 result — the caller answers 400 either way.
fn form_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Pull `logout_token` out of a form-encoded body. Parsed by hand
/// (not axum's Form extractor) so a missing/garbled field is our
/// documented 400, not an extractor 422.
fn logout_token_from_form(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    text.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (form_decode(key)? == "logout_token")
            .then(|| form_decode(value))
            .flatten()
            .filter(|v| !v.is_empty())
    })
}

fn backchannel_response(status: StatusCode, error: Option<&str>) -> Response {
    // Spec §2.8: every response carries Cache-Control: no-store.
    let body = match error {
        Some(e) => serde_json::json!({ "error": e }),
        None => serde_json::json!({ "ok": true }),
    };
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    resp
}

/// `POST /auth/backchannel-logout` — OIDC Back-Channel Logout
/// receiver. Janus calls this server-to-server when a central
/// session ends, POSTing `logout_token=<signed JWT>` form-encoded
/// to the URI registered for Bandscope in Janus. The token's
/// signature is the authentication: no session cookie is (or could
/// be) presented, and CSRF does not apply — the middleware only
/// CSRF-checks `/api/` writes, and `classify` marks `/auth/` public
/// precisely so this handler can do its own verification. That is
/// safe because nothing here trusts the caller: an unsigned or
/// wrongly-signed token deletes nothing and earns a 400.
///
/// Answers: 200 (sessions deleted, or none matched — idempotent),
/// 400 invalid token, 502 Janus unreachable for JWKS / DB failure
/// (the token was never judged; Janus may retry), 404 standalone.
async fn backchannel_logout(
    State(state): State<AuthState>,
    body: axum::body::Bytes,
) -> Response {
    if state.config.mode == AuthMode::Standalone {
        // No Janus, no central session, nothing to log out of.
        return backchannel_response(StatusCode::NOT_FOUND, Some("not found"));
    }
    let Some(token) = logout_token_from_form(&body) else {
        return backchannel_response(
            StatusCode::BAD_REQUEST,
            Some("missing logout_token"),
        );
    };
    let request = match verify_with_jwks_refetch(&state, |jwks| {
        verify_logout_token(
            &token,
            jwks,
            &state.config.issuer_url,
            &state.config.client_id,
            now(),
        )
    })
    .await
    {
        Ok(r) => r,
        Err((true, e)) => {
            eprintln!("auth: backchannel logout: cannot reach Janus for JWKS: {e}");
            return backchannel_response(
                StatusCode::BAD_GATEWAY,
                Some("cannot verify logout token"),
            );
        }
        Err((false, e)) => {
            eprintln!("auth: backchannel logout token rejected: {e}");
            return backchannel_response(
                StatusCode::BAD_REQUEST,
                Some("invalid logout token"),
            );
        }
    };
    match delete_sessions_for_logout(&state.pool, &request).await {
        Ok(deleted) => {
            println!(
                "auth: backchannel logout (sid={}, sub={}) deleted {deleted} local session(s)",
                request.sid.as_deref().unwrap_or("-"),
                request.sub.as_deref().unwrap_or("-"),
            );
            backchannel_response(StatusCode::OK, None)
        }
        Err(e) => {
            eprintln!("auth: backchannel logout session delete failed: {e}");
            backchannel_response(
                StatusCode::BAD_GATEWAY,
                Some("could not delete sessions"),
            )
        }
    }
}

async fn me(
    State(state): State<AuthState>,
    req: Request,
) -> Json<serde_json::Value> {
    let user = req.extensions().get::<CurrentUser>().cloned();
    // has_access/roles are spelled out at the top level so the UI
    // never has to re-derive "signed in but not granted yet" from
    // the role vocabulary: standalone's implicit local user always
    // has access, anonymous Janus visitors never do, and a Janus
    // user needs a personal-layer role (see CurrentUser::has_access).
    let has_access = user.as_ref().is_some_and(|u| u.has_access());
    let roles = user.as_ref().map(|u| u.roles.clone()).unwrap_or_default();
    // Per-user theme preference (migration 018), null when never
    // set — the frontend then keeps its localStorage choice. A
    // stored preference must never break /api/me itself, so a DB
    // error degrades to null rather than failing identity. The
    // standalone 'local' row is reported too if one was ever
    // written via the API, but the standalone UI ignores it:
    // localStorage is authoritative there (see theme.svelte.ts).
    let theme: Option<String> = match &user {
        Some(u) => sqlx::query_scalar(
            "SELECT theme FROM user_preferences WHERE user_sub = $1",
        )
        .bind(&u.sub)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten(),
        None => None,
    };
    Json(serde_json::json!({
        "app_name": "Bandscope",
        "mode": if state.config.mode == AuthMode::Janus { "janus" } else { "standalone" },
        "issuer_url": if state.config.mode == AuthMode::Janus {
            serde_json::Value::String(state.config.issuer_url.clone())
        } else {
            serde_json::Value::Null
        },
        "has_access": has_access,
        "roles": roles,
        "theme": theme,
        "user": user,
    }))
}

#[derive(Debug, Deserialize)]
struct ThemeInput {
    theme: String,
}

/// `PUT /api/me/theme` — store the viewer's theme preference
/// (Personal requirement: Janus mode needs a personal-layer role,
/// anonymous 401 / no-access 403 from the middleware, CSRF like
/// every cookie-authenticated write). Standalone's implicit local
/// user may write a 'local' row too — the API stays uniform with
/// /api/me/home — but the standalone UI never calls this:
/// localStorage only there, so a fresh clone needs no identity
/// round-trip to remember a theme.
async fn set_my_theme(
    State(state): State<AuthState>,
    axum::Extension(user): axum::Extension<CurrentUser>,
    Json(input): Json<ThemeInput>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    if !matches!(input.theme.as_str(), "dark" | "light") {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "theme must be 'dark' or 'light'" })),
        ));
    }
    sqlx::query(
        "INSERT INTO user_preferences (user_sub, theme, updated_at) \
         VALUES ($1, $2, $3) \
         ON CONFLICT(user_sub) DO UPDATE SET theme = excluded.theme, \
           updated_at = excluded.updated_at",
    )
    .bind(&user.sub)
    .bind(&input.theme)
    .bind(now())
    .execute(&state.pool)
    .await
    .map_err(|e| {
        eprintln!("auth: theme preference write failed: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "could not store theme preference" })),
        )
    })?;
    Ok(Json(serde_json::json!({ "theme": input.theme })))
}

pub fn auth_routes() -> Router<AuthState> {
    Router::new()
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/logout", post(logout))
        .route("/auth/backchannel-logout", post(backchannel_logout))
        .route("/api/me", get(me))
        .route("/api/me/theme", put(set_my_theme))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn user(roles: &[&str]) -> CurrentUser {
        CurrentUser {
            sub: "sub-1".into(),
            username: "u".into(),
            display_name: "U".into(),
            picture: None,
            colour: "#fff".into(),
            roles: roles.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn classify_public_gated_split() {
        let g = Method::GET;
        let p = Method::POST;
        assert_eq!(classify(&g, "/api/allocations", None), Requirement::Public);
        assert_eq!(classify(&g, "/api/glossary", None), Requirement::Public);
        assert_eq!(
            classify(&g, "/api/glossary", Some("include_deleted=1")),
            Requirement::Editor
        );
        assert_eq!(classify(&p, "/api/glossary", None), Requirement::Editor);
        assert_eq!(classify(&g, "/api/log", None), Requirement::Personal);
        assert_eq!(classify(&p, "/api/log", None), Requirement::Personal);
        assert_eq!(classify(&g, "/api/repeaters", None), Requirement::Personal);
        assert_eq!(classify(&p, "/api/repeaters/import", None), Requirement::Editor);
        assert_eq!(classify(&g, "/api/me/home", None), Requirement::Personal);
        assert_eq!(classify(&Method::PUT, "/api/me/home", None), Requirement::Personal);
        assert_eq!(classify(&Method::DELETE, "/api/me/home", None), Requirement::Personal);
        // Theme preference write is personal, never editor/admin:
        // any granted user picks their own light/dark.
        assert_eq!(classify(&Method::PUT, "/api/me/theme", None), Requirement::Personal);
        assert_eq!(classify(&g, "/api/me/theme", None), Requirement::Personal);
        // Default-home read is handler-gated (public-reference opt-in).
        assert_eq!(classify(&g, "/api/settings/home", None), Requirement::Public);
        assert_eq!(
            classify(&Method::PUT, "/api/settings/home", None),
            Requirement::Admin
        );
        assert_eq!(classify(&p, "/api/settings/reset", None), Requirement::Admin);
        assert_eq!(classify(&g, "/api/settings/collections", None), Requirement::Admin);
        assert_eq!(classify(&g, "/api/me", None), Requirement::Public);
        assert_eq!(classify(&g, "/api/clubs", None), Requirement::Personal);
        assert_eq!(classify(&p, "/api/clubs/x/join-requests", None), Requirement::Personal);
        assert_eq!(classify(&g, "/api/club-users", None), Requirement::Personal);
        assert_eq!(classify(&g, "/api/notifications", None), Requirement::Personal);
        assert_eq!(classify(&p, "/api/notifications/3/read", None), Requirement::Personal);
        // Handler-enforced (bearer or session); see logbook_api.rs.
        assert_eq!(classify(&g, "/api/v1/logbook", None), Requirement::Public);
        assert_eq!(classify(&p, "/api/v1/logbook", None), Requirement::Public);
        // Back-channel logout: public to the middleware, the
        // handler verifies the logout token's signature itself
        // (no cookie/CSRF — Janus calls server-to-server).
        assert_eq!(
            classify(&p, "/auth/backchannel-logout", None),
            Requirement::Public
        );
    }

    #[test]
    fn authorize_matrix() {
        let anon: Option<&CurrentUser> = None;
        let read = user(&["login", "read"]);
        let edit = user(&["login", "read", "edit"]);
        let admin = user(&["admin"]);
        let api_only = user(&["api"]);
        for req in [Requirement::Personal, Requirement::Editor, Requirement::Admin] {
            assert_eq!(authorize(req, anon), Err(StatusCode::UNAUTHORIZED));
        }
        assert!(authorize(Requirement::Personal, Some(&read)).is_ok());
        assert_eq!(authorize(Requirement::Editor, Some(&read)), Err(StatusCode::FORBIDDEN));
        assert_eq!(authorize(Requirement::Admin, Some(&edit)), Err(StatusCode::FORBIDDEN));
        assert!(authorize(Requirement::Editor, Some(&edit)).is_ok());
        assert!(authorize(Requirement::Admin, Some(&admin)).is_ok());
        assert_eq!(
            authorize(Requirement::Personal, Some(&api_only)),
            Err(StatusCode::FORBIDDEN)
        );
    }

    #[tokio::test]
    async fn rate_limiter_fixed_window() {
        let pool = crate::db::test_pool().await;
        let state = AuthState::new(
            pool,
            AuthConfig {
                mode: AuthMode::Janus,
                issuer_url: "http://janus.test".into(),
                internal_url: "http://janus.test".into(),
                client_id: "bandscope".into(),
                client_secret: "x".into(),
                public_url: "http://localhost:8080".into(),
                cookie_secure: false,
            },
        );
        assert!(state.rate_limit_ok("key:a", 3));
        assert!(state.rate_limit_ok("key:a", 3));
        assert!(state.rate_limit_ok("key:a", 3));
        assert!(!state.rate_limit_ok("key:a", 3));
        // A different key has its own window.
        assert!(state.rate_limit_ok("key:b", 3));
    }

    #[test]
    fn csrf_exemption_only_for_bearer_on_v1() {
        // The exemption: non-empty bearer on /api/v1/ only.
        assert!(csrf_exempt("/api/v1/logbook", Some("Bearer janus_abc")));
        assert!(csrf_exempt("/api/v1/logbook/3", Some("Bearer  janus_abc ")));
        // A stray bearer must not disarm CSRF on cookie writes
        // elsewhere (the audit finding).
        assert!(!csrf_exempt("/api/log", Some("Bearer janus_abc")));
        assert!(!csrf_exempt("/api/clubs/x/members", Some("Bearer janus_abc")));
        assert!(!csrf_exempt("/api/settings/reset", Some("Bearer janus_abc")));
        assert!(!csrf_exempt("/api/v1", Some("Bearer janus_abc")));
        // Empty/blank bearer falls back to the session: CSRF applies.
        assert!(!csrf_exempt("/api/v1/logbook", Some("Bearer ")));
        assert!(!csrf_exempt("/api/v1/logbook", Some("Bearer    ")));
        assert!(!csrf_exempt("/api/v1/logbook", Some("Bearer")));
        assert!(!csrf_exempt("/api/v1/logbook", Some("Basic abc")));
        assert!(!csrf_exempt("/api/v1/logbook", None));
    }

    async fn memory_pool() -> Pool {
        let pool = crate::db::test_pool().await;
        pool
    }

    fn test_state(pool: Pool, internal_url: &str) -> AuthState {
        AuthState::new(
            pool,
            AuthConfig {
                mode: AuthMode::Janus,
                issuer_url: "http://janus.test".into(),
                internal_url: internal_url.into(),
                client_id: "bandscope".into(),
                client_secret: "x".into(),
                public_url: "http://localhost:8080".into(),
                cookie_secure: false,
            },
        )
    }

    #[tokio::test]
    async fn adoption_rewrites_local_author_only_on_adopted_rows() {
        let pool = memory_pool().await;
        sqlx::query(
            "INSERT INTO clubs (id, slug, name, created_by_sub, created_at) \
             VALUES (1, 'c1', 'C1', 'someone', 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        // (station, owner, author, club): adopted, adopted-but-other
        // author, someone else's row, club row.
        for (station, owner, author, club) in [
            ("VE3ADOPT", "local", Some("local"), None),
            ("VE3OTHER", "local", Some("other-sub"), None),
            ("VE3THEIRS", "other-sub", Some("local"), None),
            ("VE3CLUB", "local", Some("local"), Some(1i64)),
            ("VE3NOAUTHOR", "local", None, None),
        ] {
            sqlx::query(
                "INSERT INTO log_entries (heard_at, freq_hz, station, owner_sub, \
                 author_sub, club_id) VALUES ('2026-12-19T00:00:00Z', 7074000, $1, $2, $3, $4)",
            )
            .bind(station)
            .bind(owner)
            .bind(author)
            .bind(club)
            .execute(&pool)
            .await
            .unwrap();
        }
        assert_eq!(adopt_pre_janus_entries(&pool, "admin-sub").await.unwrap(), 3);
        let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT station, owner_sub, author_sub FROM log_entries ORDER BY station",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let by_station = |name: &str| rows.iter().find(|r| r.0 == name).unwrap();
        // Adopted: owner and 'local' author both become the adopter,
        // so shared/club views can show "Logged by".
        assert_eq!(by_station("VE3ADOPT").1, "admin-sub");
        assert_eq!(by_station("VE3ADOPT").2.as_deref(), Some("admin-sub"));
        // A non-'local' author on an adopted row is preserved.
        assert_eq!(by_station("VE3OTHER").1, "admin-sub");
        assert_eq!(by_station("VE3OTHER").2.as_deref(), Some("other-sub"));
        assert_eq!(by_station("VE3NOAUTHOR").2, None);
        // Not adopted: untouched, even with author 'local'.
        assert_eq!(by_station("VE3THEIRS").1, "other-sub");
        assert_eq!(by_station("VE3THEIRS").2.as_deref(), Some("local"));
        assert_eq!(by_station("VE3CLUB").1, "local");
        assert_eq!(by_station("VE3CLUB").2.as_deref(), Some("local"));
        // Second admin adopts nothing.
        assert_eq!(adopt_pre_janus_entries(&pool, "admin-2").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn introspection_times_out_instead_of_hanging() {
        assert_eq!(JANUS_HTTP_TIMEOUT, std::time::Duration::from_secs(5));
        // Blackhole: accept the connection, never answer.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let mut state = test_state(memory_pool().await, &format!("http://{addr}"));
        // Same client construction, test-scale timeout.
        state.http = janus_http_client(std::time::Duration::from_millis(200));
        let started = std::time::Instant::now();
        let result = state.introspect_api_key("janus_blackholed").await;
        assert_eq!(result.unwrap_err(), StatusCode::BAD_GATEWAY);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "introspection hung for {:?}",
            started.elapsed()
        );
    }

    fn sign(key: &SigningKey, kid: &str, claims: serde_json::Value) -> String {
        let header = URL_SAFE_NO_PAD
            .encode(serde_json::json!({"alg":"EdDSA","typ":"JWT","kid":kid}).to_string());
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signing = format!("{header}.{payload}");
        let sig = key.sign(signing.as_bytes());
        format!("{signing}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
    }

    #[test]
    fn internal_endpoint_rewrite() {
        // Public issuer is the browser's localhost; server-to-server
        // calls go via the host gateway instead.
        assert_eq!(
            rewrite_to_internal(
                "http://localhost:8085/token",
                "http://localhost:8085",
                "http://host.docker.internal:8085"
            ),
            "http://host.docker.internal:8085/token"
        );
        // No internal override: untouched.
        assert_eq!(
            rewrite_to_internal(
                "http://localhost:8085/jwks",
                "http://localhost:8085",
                "http://localhost:8085"
            ),
            "http://localhost:8085/jwks"
        );
        // Endpoint under a different origin: untouched, and a mere
        // string prefix (localhost:80855) must not match.
        assert_eq!(
            rewrite_to_internal(
                "http://localhost:80855/token",
                "http://localhost:8085",
                "http://host.docker.internal:8085"
            ),
            "http://localhost:80855/token"
        );
    }

    #[test]
    fn id_token_verification() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let jwks = serde_json::json!({"keys": [{
            "kty": "OKP", "crv": "Ed25519", "kid": "k1", "alg": "EdDSA",
            "x": URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes()),
        }]});
        let claims = serde_json::json!({
            "iss": "https://janus.example", "sub": "abc", "aud": "bandscope",
            "exp": 2000, "nonce": "n1", "roles": ["admin"],
        });
        let token = sign(&key, "k1", claims.clone());
        assert!(verify_id_token(&token, &jwks, "https://janus.example", "bandscope", "n1", 1000).is_ok());
        // Wrong audience / nonce / expired.
        assert!(verify_id_token(&token, &jwks, "https://janus.example", "other", "n1", 1000).is_err());
        assert!(verify_id_token(&token, &jwks, "https://janus.example", "bandscope", "nope", 1000).is_err());
        assert!(verify_id_token(&token, &jwks, "https://janus.example", "bandscope", "n1", 3000).is_err());
        // Tampered payload.
        let mut parts: Vec<&str> = token.split('.').collect();
        let forged = URL_SAFE_NO_PAD.encode(
            serde_json::json!({"iss":"https://janus.example","sub":"abc","aud":"bandscope","exp":2000,"nonce":"n1","roles":["admin","super"]}).to_string(),
        );
        parts[1] = &forged;
        assert!(verify_id_token(&parts.join("."), &jwks, "https://janus.example", "bandscope", "n1", 1000).is_err());
        // Unknown kid.
        let token2 = sign(&key, "k2", claims);
        assert!(verify_id_token(&token2, &jwks, "https://janus.example", "bandscope", "n1", 1000).is_err());
    }

    fn jwks_for(key: &SigningKey) -> serde_json::Value {
        serde_json::json!({"keys": [{
            "kty": "OKP", "crv": "Ed25519", "kid": "k1", "alg": "EdDSA",
            "x": URL_SAFE_NO_PAD.encode(key.verifying_key().to_bytes()),
        }]})
    }

    fn logout_claims() -> serde_json::Value {
        serde_json::json!({
            "iss": "http://janus.test", "aud": "bandscope",
            "iat": 1000, "exp": 2000, "jti": "j1",
            "events": { BACKCHANNEL_LOGOUT_EVENT: {} },
            "sid": "sid-1", "sub": "alice",
        })
    }

    #[test]
    fn logout_token_verification() {
        let key = SigningKey::from_bytes(&[9u8; 32]);
        let jwks = jwks_for(&key);
        let verify = |token: &str| {
            verify_logout_token(token, &jwks, "http://janus.test", "bandscope", 1500)
        };
        // Valid: sid + sub, and each alone.
        let token = sign(&key, "k1", logout_claims());
        assert_eq!(
            verify(&token).unwrap(),
            LogoutRequest { sid: Some("sid-1".into()), sub: Some("alice".into()) }
        );
        let mut sid_only = logout_claims();
        sid_only.as_object_mut().unwrap().remove("sub");
        assert_eq!(verify(&sign(&key, "k1", sid_only)).unwrap().sub, None);
        let mut sub_only = logout_claims();
        sub_only.as_object_mut().unwrap().remove("sid");
        assert_eq!(verify(&sign(&key, "k1", sub_only)).unwrap().sid, None);

        // Bad signature (different key, same kid).
        let other = SigningKey::from_bytes(&[10u8; 32]);
        assert!(verify(&sign(&other, "k1", logout_claims())).is_err());
        // Wrong audience / issuer / expired.
        let mut c = logout_claims();
        c["aud"] = "otherapp".into();
        assert!(verify(&sign(&key, "k1", c)).is_err());
        let mut c = logout_claims();
        c["iss"] = "http://evil.test".into();
        assert!(verify(&sign(&key, "k1", c)).is_err());
        assert!(verify_logout_token(&token, &jwks, "http://janus.test", "bandscope", 3000).is_err());
        // Missing/wrong events claim.
        let mut c = logout_claims();
        c.as_object_mut().unwrap().remove("events");
        assert!(verify(&sign(&key, "k1", c)).is_err());
        let mut c = logout_claims();
        c["events"] = serde_json::json!({ "http://example.com/other-event": {} });
        assert!(verify(&sign(&key, "k1", c)).is_err());
        // A nonce means this is (a replayed) ID token, not a logout token.
        let mut c = logout_claims();
        c["nonce"] = "n1".into();
        assert!(verify(&sign(&key, "k1", c)).is_err());
        // Neither sid nor sub; empty sid.
        let mut c = logout_claims();
        c.as_object_mut().unwrap().remove("sid");
        c.as_object_mut().unwrap().remove("sub");
        assert!(verify(&sign(&key, "k1", c)).is_err());
        let mut c = logout_claims();
        c["sid"] = "".into();
        assert!(verify(&sign(&key, "k1", c)).is_err());
    }

    async fn seed_session(pool: &Pool, label: &str, sub: &str, janus_sid: Option<&str>) {
        sqlx::query(
            "INSERT INTO app_users (sub, username, first_seen_at, last_login_at) \
             VALUES ($1, $2, 1, 1) ON CONFLICT(sub) DO NOTHING",
        )
        .bind(sub)
        .bind(sub)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sessions (token_hash, sub, csrf_hash, created_at, expires_at, \
             last_seen_at, janus_sid) VALUES ($1, $2, 'c', 1, 4102444800, 1, $3)",
        )
        .bind(label)
        .bind(sub)
        .bind(janus_sid)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn remaining_sessions(pool: &Pool) -> Vec<String> {
        sqlx::query_scalar("SELECT token_hash FROM sessions ORDER BY token_hash")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    /// AuthState with discovery/JWKS pre-cached, so the handler
    /// verifies against the throwaway key without a mock Janus.
    async fn backchannel_state(pool: Pool, key: &SigningKey) -> AuthState {
        let state = test_state(pool, "http://janus.test");
        *state.discovery.write().await = Some(Discovery {
            issuer: "http://janus.test".into(),
            authorization_endpoint: "http://janus.test/authorize".into(),
            token_endpoint: "http://janus.test/token".into(),
            jwks_uri: "http://janus.test/jwks".into(),
            end_session_endpoint: None,
            jwks: jwks_for(key),
        });
        state
    }

    /// POST through the real router + auth middleware, no cookies
    /// and no CSRF header — exactly how Janus calls it.
    async fn post_backchannel(
        state: AuthState,
        body: String,
    ) -> (StatusCode, Option<String>) {
        use tower::ServiceExt;
        let app = Router::new()
            .merge(auth_routes().with_state(state.clone()))
            .layer(axum::middleware::from_fn_with_state(state, auth_middleware));
        let req = axum::http::Request::builder()
            .method("POST")
            .uri("/auth/backchannel-logout")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(body))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let cache = resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        (resp.status(), cache)
    }

    fn live_logout_token(key: &SigningKey, mut claims: serde_json::Value) -> String {
        claims["exp"] = (now() + 3600).into();
        claims["iat"] = now().into();
        sign(key, "k1", claims)
    }

    #[tokio::test]
    async fn backchannel_logout_deletes_only_matching_sessions() {
        let pool = memory_pool().await;
        let key = SigningKey::from_bytes(&[9u8; 32]);
        // Alice: two local sessions from central sid-1, one from
        // sid-2, one pre-sid (NULL). Bob: a row with the same sid
        // string (isolation: sub must also match) and his own sid.
        seed_session(&pool, "alice-sid1-a", "alice", Some("sid-1")).await;
        seed_session(&pool, "alice-sid1-b", "alice", Some("sid-1")).await;
        seed_session(&pool, "alice-sid2", "alice", Some("sid-2")).await;
        seed_session(&pool, "alice-nosid", "alice", None).await;
        seed_session(&pool, "bob-sid1", "bob", Some("sid-1")).await;
        seed_session(&pool, "bob-sid9", "bob", Some("sid-9")).await;

        // Invalid tokens first: 400, nothing deleted. (Bad aud,
        // bad events, bad signature, nonce — the pure test covers
        // the full matrix; here they must not delete via HTTP.)
        let state = backchannel_state(pool.clone(), &key).await;
        let mut bad_aud = logout_claims();
        bad_aud["aud"] = "otherapp".into();
        let mut bad_events = logout_claims();
        bad_events["events"] = serde_json::json!({});
        let mut with_nonce = logout_claims();
        with_nonce["nonce"] = "n1".into();
        let other_key = SigningKey::from_bytes(&[10u8; 32]);
        for token in [
            live_logout_token(&key, bad_aud),
            live_logout_token(&key, bad_events),
            live_logout_token(&key, with_nonce),
            live_logout_token(&other_key, logout_claims()),
            "not-a-jwt".to_string(),
        ] {
            let (status, cache) =
                post_backchannel(state.clone(), format!("logout_token={}", pct(&token))).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "token {token}");
            assert_eq!(cache.as_deref(), Some("no-store"));
        }
        let (status, _) = post_backchannel(state.clone(), "other=1".into()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "missing logout_token");
        assert_eq!(remaining_sessions(&pool).await.len(), 6, "nothing deleted yet");

        // Valid sid+sub: only Alice's sid-1 sessions go.
        let token = live_logout_token(&key, logout_claims());
        let (status, cache) =
            post_backchannel(state.clone(), format!("logout_token={}", pct(&token))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some("no-store"));
        assert_eq!(
            remaining_sessions(&pool).await,
            ["alice-nosid", "alice-sid2", "bob-sid1", "bob-sid9"]
        );

        // Idempotent: the same token again, and an unknown sid,
        // are still 200.
        let (status, _) =
            post_backchannel(state.clone(), format!("logout_token={}", pct(&token))).await;
        assert_eq!(status, StatusCode::OK);
        let mut unknown = logout_claims();
        unknown["sid"] = "sid-never-seen".into();
        let token = live_logout_token(&key, unknown);
        let (status, _) =
            post_backchannel(state.clone(), format!("logout_token={}", pct(&token))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(remaining_sessions(&pool).await.len(), 4);

        // Sub-only: every remaining Alice session (incl. NULL sid),
        // Bob untouched.
        let mut sub_only = logout_claims();
        sub_only.as_object_mut().unwrap().remove("sid");
        let token = live_logout_token(&key, sub_only);
        let (status, _) =
            post_backchannel(state.clone(), format!("logout_token={}", pct(&token))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(remaining_sessions(&pool).await, ["bob-sid1", "bob-sid9"]);
    }

    #[tokio::test]
    async fn backchannel_logout_standalone_is_404() {
        let pool = memory_pool().await;
        seed_session(&pool, "local-ish", "alice", Some("sid-1")).await;
        let mut config = test_state(pool.clone(), "http://janus.test").config.as_ref().clone();
        config.mode = AuthMode::Standalone;
        let state = AuthState::new(pool.clone(), config);
        let key = SigningKey::from_bytes(&[9u8; 32]);
        let token = live_logout_token(&key, logout_claims());
        let (status, cache) =
            post_backchannel(state, format!("logout_token={}", pct(&token))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(cache.as_deref(), Some("no-store"));
        assert_eq!(remaining_sessions(&pool).await, ["local-ish"]);
    }
}
