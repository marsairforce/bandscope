//! Janus indoctrination: AUTH_MODE=standalone|janus.
//!
//! Standalone is a feature, not a dev escape hatch: a fresh clone is
//! a working single-user app with an implicit local admin and no
//! identity server required. Janus mode makes the reference half
//! public-read, gates writes/settings behind roles, and partitions
//! the station logbook per user (owner = Janus `sub`).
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
    routing::{get, post},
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
    if path == "/api/me/home" {
        // Home is personal data keyed on the viewer's sub; any
        // personal-layer role may read/write/clear their own.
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
    anyhow::ensure!(
        claims["iss"].as_str().map(|s| s.trim_end_matches('/')) == Some(issuer),
        "issuer mismatch"
    );
    anyhow::ensure!(claims["aud"].as_str() == Some(audience), "audience mismatch");
    anyhow::ensure!(claims["exp"].as_i64().unwrap_or(0) > at, "token expired");
    anyhow::ensure!(claims["nonce"].as_str() == Some(nonce), "nonce mismatch");
    anyhow::ensure!(claims["sub"].as_str().is_some_and(|s| !s.is_empty()), "no subject");
    Ok(claims)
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
    // Verify; on unknown kid refetch JWKS once (key rotation).
    let claims = match verify_id_token(
        id_token,
        &disc.jwks,
        &state.config.issuer_url,
        &state.config.client_id,
        &nonce,
        now(),
    ) {
        Ok(c) => c,
        Err(first) => match discovery(&state, true).await {
            Ok(fresh) => match verify_id_token(
                id_token,
                &fresh.jwks,
                &state.config.issuer_url,
                &state.config.client_id,
                &nonce,
                now(),
            ) {
                Ok(c) => c,
                Err(_) => return html_error(&format!("ID token rejected: {first}")),
            },
            Err(_) => return html_error(&format!("ID token rejected: {first}")),
        },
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
    if let Err(e) = sqlx::query(
        "INSERT INTO sessions (token_hash, sub, csrf_hash, created_at, expires_at, last_seen_at) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(hash_token(&session_token))
    .bind(&claims.sub)
    .bind(hash_token(&csrf_token))
    .bind(t)
    .bind(t + SESSION_TTL_SECS)
    .bind(t)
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
        "user": user,
    }))
}

pub fn auth_routes() -> Router<AuthState> {
    Router::new()
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/logout", post(logout))
        .route("/api/me", get(me))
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
}
