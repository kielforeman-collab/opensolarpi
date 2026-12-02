use crate::poller::SharedState;
use anyhow::{anyhow, Context, Result};
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine;
use chrono::{Duration as ChronoDuration, Utc};
use hmac::{Hmac, Mac};
use opensolar_storage::Storage;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::{AllowOrigin, CorsLayer};

type HmacSha256 = Hmac<Sha256>;

const ADMIN_HASH_KV_KEY: &str = "edge_admin_hash";
const SESSION_COOKIE_NAME: &str = "osp_session";
const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;

/// Local Edge API authentication manager.
///
/// Protects all mutating endpoints (`PUT /api/v1/config`, settings writes, OTA apply,
/// Wi-Fi provisioning, AGS control, load overrides, backups) and sensitive GET routes
/// using:
/// 1. A persistent cryptographically random bootstrap admin token stored at
///    `<data_dir>/keys/admin.token` (`0600` permissions), or `OPENSOLAR_ADMIN_TOKEN`.
/// 2. An Argon2id admin password hash stored in SQLite (`kv_config`), optionally seeded
///    via `OPENSOLAR_ADMIN_PASSWORD` or configured on first boot via `/api/v1/auth/setup`.
/// 3. HMAC-SHA256 signed session tokens accepted via `Authorization: Bearer`,
///    `X-OpenSolar-Token`, or `HttpOnly; SameSite=Strict` cookie.
pub struct EdgeAuthManager {
    bootstrap_token: String,
    session_secret: Vec<u8>,
    token_file_path: PathBuf,
    password_hash: RwLock<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionPayload {
    sub: String,
    iat: i64,
    exp: i64,
}

impl EdgeAuthManager {
    pub fn load_or_init(data_dir: &Path, storage: &Storage) -> Result<Self> {
        let keys_dir = data_dir.join("keys");
        std::fs::create_dir_all(&keys_dir)
            .with_context(|| format!("Failed creating keys dir {}", keys_dir.display()))?;

        let token_file_path = keys_dir.join("admin.token");
        let bootstrap_token = load_or_create_secret_file(
            &token_file_path,
            std::env::var("OPENSOLAR_ADMIN_TOKEN").ok().as_deref(),
            "osp_admin_",
        )?;

        let session_secret_path = keys_dir.join("session.secret");
        let session_secret_hex = load_or_create_secret_file(&session_secret_path, None, "")?;
        let session_secret = session_secret_hex.into_bytes();

        let mut password_hash = storage.load_kv(ADMIN_HASH_KV_KEY)?;
        if password_hash.is_none() {
            if let Ok(env_pw) = std::env::var("OPENSOLAR_ADMIN_PASSWORD") {
                let trimmed = env_pw.trim();
                if trimmed.len() >= 8 {
                    let hash = hash_password(trimmed)?;
                    storage.save_kv(ADMIN_HASH_KV_KEY, &hash)?;
                    password_hash = Some(hash);
                    tracing::info!(
                        "Initialized Edge API admin password from OPENSOLAR_ADMIN_PASSWORD"
                    );
                } else if !trimmed.is_empty() {
                    tracing::warn!(
                        "Ignoring OPENSOLAR_ADMIN_PASSWORD because it is shorter than 8 characters"
                    );
                }
            }
        }

        tracing::info!(
            "Edge API authentication enforced (bootstrap token file: {}, password configured: {})",
            token_file_path.display(),
            password_hash.is_some()
        );

        Ok(Self {
            bootstrap_token,
            session_secret,
            token_file_path,
            password_hash: RwLock::new(password_hash),
        })
    }

    pub fn bootstrap_token(&self) -> &str {
        &self.bootstrap_token
    }

    pub fn token_file_path(&self) -> &Path {
        &self.token_file_path
    }

    pub async fn setup_required(&self) -> bool {
        self.password_hash.read().await.is_none()
    }

    pub fn matches_bootstrap_token(&self, candidate: &str) -> bool {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return false;
        }
        constant_time_eq(&self.session_secret, trimmed.as_bytes(), self.bootstrap_token.as_bytes())
    }

    pub async fn verify_password_or_bootstrap(&self, candidate: &str) -> bool {
        if self.matches_bootstrap_token(candidate) {
            return true;
        }
        let guard = self.password_hash.read().await;
        if let Some(phc) = guard.as_deref() {
            return verify_password(candidate, phc);
        }
        false
    }

    pub async fn set_password(&self, storage: &Storage, new_password: &str) -> Result<()> {
        if new_password.len() < 8 {
            return Err(anyhow!("Password must be at least 8 characters long"));
        }
        let hash = hash_password(new_password)?;
        storage.save_kv(ADMIN_HASH_KV_KEY, &hash)?;
        *self.password_hash.write().await = Some(hash);
        Ok(())
    }

    pub fn issue_session_token(&self) -> Result<(String, String)> {
        let now = Utc::now();
        let exp = now + ChronoDuration::seconds(SESSION_TTL_SECS);
        let payload = SessionPayload {
            sub: "admin".into(),
            iat: now.timestamp(),
            exp: exp.timestamp(),
        };
        let payload_b64 = B64URL.encode(serde_json::to_vec(&payload)?);
        let mut mac =
            HmacSha256::new_from_slice(&self.session_secret).map_err(|e| anyhow!("{e}"))?;
        mac.update(b"osp1.");
        mac.update(payload_b64.as_bytes());
        let sig_b64 = B64URL.encode(mac.finalize().into_bytes());
        Ok((format!("osp1.{payload_b64}.{sig_b64}"), exp.to_rfc3339()))
    }

    pub fn verify_session_token(&self, token: &str) -> bool {
        let trimmed = token.trim();
        if self.matches_bootstrap_token(trimmed) {
            return true;
        }
        let mut parts = trimmed.split('.');
        let Some(ver) = parts.next() else {
            return false;
        };
        let Some(payload_b64) = parts.next() else {
            return false;
        };
        let Some(sig_b64) = parts.next() else {
            return false;
        };
        if ver != "osp1" || parts.next().is_some() {
            return false;
        }
        let Ok(sig_bytes) = B64URL.decode(sig_b64) else {
            return false;
        };
        let Ok(mut mac) = HmacSha256::new_from_slice(&self.session_secret) else {
            return false;
        };
        mac.update(b"osp1.");
        mac.update(payload_b64.as_bytes());
        if mac.verify_slice(&sig_bytes).is_err() {
            return false;
        }
        let Ok(payload_bytes) = B64URL.decode(payload_b64) else {
            return false;
        };
        let Ok(payload) = serde_json::from_slice::<SessionPayload>(&payload_bytes) else {
            return false;
        };
        payload.sub == "admin" && payload.exp > Utc::now().timestamp()
    }

    pub fn is_request_authenticated(&self, headers: &HeaderMap) -> bool {
        if let Some(tok) = extract_token_from_headers(headers) {
            return self.verify_session_token(&tok);
        }
        false
    }
}

fn load_or_create_secret_file(
    path: &Path,
    env_override: Option<&str>,
    prefix: &str,
) -> Result<String> {
    if let Some(val) = env_override {
        let trimmed = val.trim();
        if trimmed.len() >= 16 {
            write_secret_file_0600(path, trimmed)?;
            return Ok(trimmed.to_string());
        } else if !trimmed.is_empty() {
            return Err(anyhow!(
                "Configured secret for {} must be at least 16 characters",
                path.display()
            ));
        }
    }
    if path.exists() {
        let existing = std::fs::read_to_string(path)
            .with_context(|| format!("Failed reading secret {}", path.display()))?;
        let trimmed = existing.trim();
        if trimmed.len() >= 16 {
            return Ok(trimmed.to_string());
        }
    }
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let secret = format!("{prefix}{hex}");
    write_secret_file_0600(path, &secret)?;
    Ok(secret)
}

fn write_secret_file_0600(path: &Path, content: &str) -> Result<()> {
    std::fs::write(path, format!("{content}\n"))
        .with_context(|| format!("Failed writing secret {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow!("Argon2 password hashing failed: {e}"))?;
    Ok(hash.to_string())
}

fn verify_password(password: &str, phc: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn constant_time_eq(key: &[u8], a: &[u8], b: &[u8]) -> bool {
    let Ok(mut mac_a) = HmacSha256::new_from_slice(key) else {
        return false;
    };
    mac_a.update(a);
    let digest_a = mac_a.finalize().into_bytes();

    let Ok(mut mac_b) = HmacSha256::new_from_slice(key) else {
        return false;
    };
    mac_b.update(b);
    mac_b.verify_slice(&digest_a).is_ok() && a.len() == b.len()
}

fn extract_token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            let trimmed = bearer.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(tok) = headers
        .get("x-opensolar-token")
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_hdr.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
                let tok = val.trim();
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    None
}

/// Default-deny allowlist for `/api/` routes.
///
/// Only explicit read-only telemetry, health, and authentication bootstrap/login endpoints
/// are accessible without a valid admin session or bootstrap token. Every mutating route
/// and every sensitive GET (config, settings, remote pairing, system/OTA, off-grid control)
/// requires authentication.
pub fn is_public_route(method: &Method, path: &str) -> bool {
    if *method == Method::OPTIONS {
        return true;
    }
    if !path.starts_with("/api/") {
        return true;
    }
    if *method == Method::POST {
        return matches!(
            path,
            "/api/v1/auth/setup" | "/api/v1/auth/login" | "/api/v1/auth/logout"
        );
    }
    if *method == Method::GET || *method == Method::HEAD {
        return matches!(
            path,
            "/api/v1/health"
                | "/api/v1/auth/status"
                | "/api/v1/metrics"
                | "/api/v1/metrics/topics"
                | "/api/v1/history"
                | "/api/v1/totals"
                | "/api/v1/forecast"
                | "/api/v1/profiles"
                | "/api/v1/tariffs"
                | "/api/v1/tariffs/presets"
        );
    }
    false
}

/// Axum middleware enforcing Edge API authentication on all protected routes.
pub async fn require_edge_auth(
    State(state): State<Arc<SharedState>>,
    req: Request<Body>,
    next: Next,
) -> Response {
    if is_public_route(req.method(), req.uri().path()) {
        return next.run(req).await;
    }
    if state.auth.is_request_authenticated(req.headers()) {
        return next.run(req).await;
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer realm=\"OpenSolarPi\"")],
        Json(serde_json::json!({
            "error": "Authentication required. Sign in via POST /api/v1/auth/login or provide Authorization: Bearer <token>.",
            "auth_required": true,
            "setup_required": state.auth.setup_required().await,
        })),
    )
        .into_response()
}

/// Strict CORS policy replacing `CorsLayer::permissive()`.
///
/// Same-origin browser requests to the Pi's LAN IP work natively without CORS.
/// Cross-origin access is restricted to local development / mDNS / Capacitor origins plus
/// any explicit origins configured in `OPENSOLAR_CORS_ORIGINS` (comma-separated).
pub fn build_cors_layer() -> CorsLayer {
    let extra_origins: Arc<Vec<String>> = Arc::new(
        std::env::var("OPENSOLAR_CORS_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect(),
    );

    let origin_predicate = AllowOrigin::predicate(move |origin: &HeaderValue, _req_parts| {
        let Ok(raw) = origin.to_str() else {
            return false;
        };
        let norm = raw.trim().trim_end_matches('/').to_ascii_lowercase();
        if extra_origins.iter().any(|allowed| allowed == &norm) {
            return true;
        }
        is_allowed_default_origin(&norm)
    });

    CorsLayer::new()
        .allow_origin(origin_predicate)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            HeaderName::from_static("x-opensolar-token"),
        ])
        .allow_credentials(true)
}

fn is_allowed_default_origin(norm: &str) -> bool {
    matches!(
        norm,
        "http://localhost"
            | "https://localhost"
            | "capacitor://localhost"
            | "http://127.0.0.1"
            | "http://opensolar.local"
    ) || norm.starts_with("http://localhost:")
        || norm.starts_with("http://127.0.0.1:")
        || norm.starts_with("http://opensolar.local:")
}

pub async fn get_auth_status(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let authenticated = state.auth.is_request_authenticated(&headers);
    let setup_required = state.auth.setup_required().await;
    Json(serde_json::json!({
        "auth_enforced": true,
        "setup_required": setup_required,
        "authenticated": authenticated,
        "username": if authenticated { Some("admin") } else { None },
        "token_file": state.auth.token_file_path().display().to_string(),
    }))
}

#[derive(Deserialize)]
pub struct AuthSetupRequest {
    pub password: String,
    #[serde(default)]
    pub bootstrap_token: Option<String>,
}

pub async fn post_auth_setup(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Json(req): Json<AuthSetupRequest>,
) -> Response {
    let setup_required = state.auth.setup_required().await;
    let header_authed = state.auth.is_request_authenticated(&headers);
    let body_token_ok = req
        .bootstrap_token
        .as_deref()
        .map(|t| state.auth.matches_bootstrap_token(t))
        .unwrap_or(false);

    if setup_required {
        if !header_authed && !body_token_ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": format!(
                        "First-boot setup requires the bootstrap admin token from {} (pass bootstrap_token or Authorization: Bearer <token>)",
                        state.auth.token_file_path().display()
                    )
                })),
            )
                .into_response();
        }
    } else if !header_authed {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "Admin password is already configured. Authenticate first to rotate it."
            })),
        )
            .into_response();
    }

    if let Err(e) = state.auth.set_password(&state.storage, req.password.trim()).await {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }

    build_session_response(&state.auth)
}

#[derive(Deserialize)]
pub struct AuthLoginRequest {
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub token: Option<String>,
}

pub async fn post_auth_login(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<AuthLoginRequest>,
) -> Response {
    let candidate = req
        .token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(&req.password);

    if !state.auth.verify_password_or_bootstrap(candidate).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid admin password or bootstrap token"})),
        )
            .into_response();
    }

    build_session_response(&state.auth)
}

pub async fn post_auth_logout() -> Response {
    let clear_cookie = format!(
        "{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
    );
    (
        StatusCode::OK,
        [(header::SET_COOKIE, clear_cookie)],
        Json(serde_json::json!({"ok": true, "authenticated": false})),
    )
        .into_response()
}

fn build_session_response(auth: &EdgeAuthManager) -> Response {
    match auth.issue_session_token() {
        Ok((token, expires_at)) => {
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION_TTL_SECS}"
            );
            (
                StatusCode::OK,
                [(header::SET_COOKIE, cookie)],
                Json(serde_json::json!({
                    "ok": true,
                    "authenticated": true,
                    "username": "admin",
                    "token": token,
                    "expires_at": expires_at,
                })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn edge_auth_bootstrap_argon2_and_hmac_session_roundtrip() {
        let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();

        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr.setup_required().await);
        assert!(mgr.matches_bootstrap_token(mgr.bootstrap_token()));
        assert!(!mgr.matches_bootstrap_token("wrong-token"));

        // Reject short password
        assert!(mgr.set_password(&storage, "short").await.is_err());

        // Set strong password and verify Argon2id hash
        mgr.set_password(&storage, "OffGridSolar2026!").await.unwrap();
        assert!(!mgr.setup_required().await);
        assert!(mgr.verify_password_or_bootstrap("OffGridSolar2026!").await);
        assert!(!mgr.verify_password_or_bootstrap("WrongPassword123").await);

        // Issue and verify signed session token; reject tampered token
        let (tok, _) = mgr.issue_session_token().unwrap();
        assert!(mgr.verify_session_token(&tok));
        assert!(!mgr.verify_session_token(&format!("{tok}tamper")));

        // Verify default-deny route policy
        assert!(is_public_route(&Method::GET, "/api/v1/health"));
        assert!(is_public_route(&Method::GET, "/api/v1/metrics"));
        assert!(!is_public_route(&Method::PUT, "/api/v1/config"));
        assert!(!is_public_route(&Method::GET, "/api/v1/config"));
        assert!(!is_public_route(&Method::POST, "/api/v1/settings/write"));
        assert!(!is_public_route(&Method::POST, "/api/v1/sys/ota/apply"));
        assert!(!is_public_route(&Method::POST, "/api/v1/sys/wifi/provision"));
        assert!(!is_public_route(&Method::POST, "/api/v1/offgrid/ags/command"));
        assert!(!is_public_route(&Method::GET, "/api/v1/ws/stream"));

        // Verify strict CORS defaults
        assert!(is_allowed_default_origin("http://localhost:5173"));
        assert!(is_allowed_default_origin("http://opensolar.local:8080"));
        assert!(!is_allowed_default_origin("https://evil.example"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
