mod auth;
mod db;

use anyhow::Result;
use auth::{
    generate_totp_secret, hash_password, issue_jwt, random_challenge_b64, totp_otpauth_uri,
    totp_qr_svg, verify_jwt, verify_password, verify_totp_step, AuthRateLimiter, JwtClaims,
    RELAY_JWT_TTL_SECS,
};
use axum::body::{to_bytes, Body};
use axum::extract::ws::{Message as AxumWsMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Utc};
use clap::Parser;
use db::RelayDb;
use futures_util::{SinkExt, StreamExt};
use opensolar_core::{SiteLivePill, SiteRole, TunnelFrame};
use opensolar_tunnel::verify_device_signature;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, RwLock};
use tower_http::cors::{AllowOrigin, CorsLayer};
use uuid::Uuid;

#[derive(Parser, Debug)]
#[command(
    name = "opensolar-relay",
    about = "OpenSolarPi Self-Hostable Zero-Storage Reverse-Tunnel Relay, Auth, RBAC & Push Server (AGPL-3.0)"
)]
struct Args {
    #[arg(long, env = "RELAY_BIND", default_value = "0.0.0.0:8443")]
    bind: String,
    #[arg(long, env = "RELAY_DB", default_value = "./data/relay.db")]
    db_path: PathBuf,
    #[arg(long, env = "RELAY_JWT_SECRET")]
    jwt_secret: Option<String>,
    /// Seconds a previously-online Pi must remain disconnected before firing an offline heartbeat alert.
    #[arg(long, env = "RELAY_OFFLINE_ALERT_S", default_value_t = 120)]
    offline_alert_after_s: u64,
    /// Optional outbound webhook URL to notify when a Pi goes offline / comes back online.
    #[arg(long, env = "RELAY_ALERT_WEBHOOK")]
    alert_webhook_url: Option<String>,
}

fn load_or_generate_jwt_secret(
    configured: Option<&str>,
    db_path: &std::path::Path,
) -> Result<Vec<u8>> {
    if let Some(s) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        if s.len() < 24 {
            anyhow::bail!("RELAY_JWT_SECRET must be at least 24 characters long");
        }
        return Ok(s.as_bytes().to_vec());
    }

    let dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("./data"));
    std::fs::create_dir_all(dir)?;
    let secret_path = dir.join("relay-jwt.secret");
    if secret_path.exists() {
        let existing = std::fs::read_to_string(&secret_path)?;
        let trimmed = existing.trim();
        if trimmed.len() >= 32 {
            return Ok(trimmed.as_bytes().to_vec());
        }
    }

    use rand::RngCore;
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let hex_secret: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&secret_path, format!("{hex_secret}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600));
    }
    tracing::info!(
        "Generated persistent random Relay JWT secret at {}",
        secret_path.display()
    );
    Ok(hex_secret.into_bytes())
}

/// Active outbound tunnel handle for a connected Raspberry Pi (lives purely in RAM — zero telemetry stored).
struct ActiveTunnel {
    site_id: String,
    out_tx: mpsc::Sender<TunnelFrame>,
    pending_http: RwLock<HashMap<String, oneshot::Sender<TunnelFrame>>>,
    ws_streams: RwLock<HashMap<String, mpsc::Sender<TunnelFrame>>>,
    tcp_streams: RwLock<HashMap<String, mpsc::Sender<TunnelFrame>>>,
    connected_at: DateTime<Utc>,
    last_heartbeat: RwLock<DateTime<Utc>>,
    live_pill: RwLock<SiteLivePill>,
    pi_ssh_enabled: bool,
}

struct OfflineTrackerEntry {
    disconnected_at: DateTime<Utc>,
    alert_sent: bool,
}

struct RelayState {
    db: Arc<RelayDb>,
    jwt_secret: Vec<u8>,
    offline_alert_after_s: u64,
    alert_webhook_url: Option<String>,
    tunnels: RwLock<HashMap<String, Arc<ActiveTunnel>>>,
    offline_tracker: RwLock<HashMap<String, OfflineTrackerEntry>>,
    passkey_challenges: RwLock<HashMap<String, String>>,
    /// In-memory pending TOTP secrets per user_id so `/totp/setup` never clobbers
    /// or disables an active 2FA secret before verification.
    pending_totp_secrets: RwLock<HashMap<String, String>>,
    /// Highest consumed 30-second TOTP step per user_id to prevent code replay.
    last_totp_step: std::sync::Mutex<HashMap<String, u64>>,
    revoked_jtis: std::sync::Mutex<HashMap<String, i64>>,
    rate_limiter: AuthRateLimiter,
    claim_failures_by_site: std::sync::Mutex<HashMap<String, u32>>,
    trusted_proxies: Vec<IpAddr>,
}

fn parse_trusted_proxies(env_name: &str) -> Vec<IpAddr> {
    std::env::var(env_name)
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .collect()
}

/// Resolves client IP for rate limiting: ONLY trusts `X-Forwarded-For`/`X-Real-IP` when the
/// direct TCP peer IP is in `trusted_proxies` (`RELAY_TRUSTED_PROXIES`). Otherwise uses the peer IP.
fn relay_client_ip(peer: SocketAddr, headers: &HeaderMap, trusted_proxies: &[IpAddr]) -> String {
    let peer_ip = peer.ip();
    if trusted_proxies.contains(&peer_ip) {
        if let Some(xff) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
        {
            let hops: Vec<&str> = xff
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            for hop in hops.iter().rev() {
                if let Ok(ip) = hop.parse::<IpAddr>() {
                    if !trusted_proxies.contains(&ip) {
                        return ip.to_string();
                    }
                }
            }
            if let Some(first) = hops.first() {
                return (*first).to_string();
            }
        }
        if let Some(xri) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            let trimmed = xri.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    peer_ip.to_string()
}

fn revoke_relay_jti(state: &RelayState, jti: &str, exp: i64) {
    let now_ts = Utc::now().timestamp();
    {
        let mut map = state.revoked_jtis.lock().unwrap();
        map.retain(|_, &mut e| e > now_ts);
        map.insert(jti.to_string(), exp);
    }
    if let Err(e) = state.db.revoke_jti(jti, exp) {
        tracing::error!("Failed persisting Relay JWT revocation: {e}");
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "opensolar_relay=info".into()),
        )
        .init();

    let args = Args::parse();
    let db = Arc::new(RelayDb::open(&args.db_path)?);
    let jwt_secret = load_or_generate_jwt_secret(args.jwt_secret.as_deref(), &args.db_path)?;
    let persisted_revoked = db
        .load_active_revoked_jtis(Utc::now().timestamp())
        .unwrap_or_default();
    let trusted_proxies = parse_trusted_proxies("RELAY_TRUSTED_PROXIES");

    let state = Arc::new(RelayState {
        db,
        jwt_secret,
        offline_alert_after_s: args.offline_alert_after_s,
        alert_webhook_url: args.alert_webhook_url,
        tunnels: RwLock::new(HashMap::new()),
        offline_tracker: RwLock::new(HashMap::new()),
        passkey_challenges: RwLock::new(HashMap::new()),
        pending_totp_secrets: RwLock::new(HashMap::new()),
        last_totp_step: std::sync::Mutex::new(HashMap::new()),
        revoked_jtis: std::sync::Mutex::new(persisted_revoked),
        rate_limiter: AuthRateLimiter::default(),
        claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
        trusted_proxies,
    });

    spawn_offline_heartbeat_monitor(Arc::clone(&state));

    let app = Router::new()
        .route("/health", get(get_health))
        // Auth, TOTP 2FA & Passkeys
        .route("/api/v1/auth/register", post(post_register))
        .route("/api/v1/auth/login", post(post_login))
        .route("/api/v1/auth/refresh", post(post_refresh))
        .route("/api/v1/auth/logout", post(post_logout))
        .route("/api/v1/auth/me", get(get_me))
        .route("/api/v1/auth/totp/setup", post(post_totp_setup))
        .route("/api/v1/auth/totp/enable", post(post_totp_enable))
        .route("/api/v1/auth/totp/disable", post(post_totp_disable))
        .route("/api/v1/auth/passkeys/challenge", post(post_passkey_challenge))
        .route(
            "/api/v1/auth/passkeys",
            get(get_passkeys).post(post_register_passkey),
        )
        // Multi-Site Directory, Pairing & RBAC
        .route("/api/v1/sites", get(get_sites))
        .route("/api/v1/sites/claim", post(post_claim_site))
        .route(
            "/api/v1/sites/:site_id/members",
            get(get_site_members).post(post_upsert_member),
        )
        .route(
            "/api/v1/sites/:site_id/members/:email",
            delete(delete_site_member),
        )
        // Alerts & Web Push
        .route("/api/v1/alerts", get(get_alerts))
        .route(
            "/api/v1/push/subscriptions",
            get(get_push_subscriptions).post(post_push_subscribe),
        )
        .route("/api/v1/push/test", post(post_push_test))
        // Outbound Pi Tunnel
        .route("/tunnel/connect", get(ws_tunnel_connect))
        // Zero-Storage Authenticated Proxies (WS Stream, E2EE SSH, HTTP REST)
        .route("/proxy/:site_id/api/v1/ws/stream", get(proxy_ws_stream))
        .route("/proxy/:site_id/ssh", get(proxy_ssh_ws))
        .route("/proxy/:site_id/*rest", any(proxy_http))
        .layer(build_relay_cors_layer())
        .with_state(Arc::clone(&state));

    // NOTE: TLS termination is expected at a reverse proxy (see `deploy/relay/Caddyfile`)
    // in front of this listener so browsers and Pi tunnels communicate over HTTPS/WSS.
    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(
        "OpenSolarPi Relay Server (Zero-Storage) listening on http://{}",
        args.bind
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Strict CORS policy for the Relay API replacing `CorsLayer::permissive()`.
/// Allows localhost/127.0.0.1 dev origins plus any explicit origins configured in
/// `RELAY_CORS_ORIGINS` (comma-separated, e.g. `https://app.opensolarpi.com`).
fn build_relay_cors_layer() -> CorsLayer {
    let extra_origins: Arc<Vec<String>> = Arc::new(
        std::env::var("RELAY_CORS_ORIGINS")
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
        is_allowed_relay_default_origin(&norm)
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
        ])
        .allow_credentials(true)
}

fn is_allowed_relay_default_origin(norm: &str) -> bool {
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

// --- Health ---

async fn get_health(State(state): State<Arc<RelayState>>) -> impl IntoResponse {
    let online_pis = state.tunnels.read().await.len();
    Json(serde_json::json!({
        "status": "ok",
        "service": "opensolar-relay",
        "version": env!("CARGO_PKG_VERSION"),
        "zero_telemetry_storage": true,
        "connected_pis": online_pis,
        "timestamp": Utc::now().to_rfc3339(),
    }))
}

// --- Auth Helpers ---

const WS_APP_SUBPROTOCOL: &str = "opensolar.v1";
const WS_AUTH_SUBPROTOCOL_PREFIX: &str = "opensolar-auth.";

fn extract_jwt(headers: &HeaderMap, allow_ws_subprotocol: bool) -> Option<String> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(tok) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            let trimmed = tok.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if allow_ws_subprotocol {
        if let Some(proto_hdr) = headers
            .get(header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|v| v.to_str().ok())
        {
            for part in proto_hdr.split(',') {
                let p = part.trim();
                if let Some(tok) = p.strip_prefix(WS_AUTH_SUBPROTOCOL_PREFIX) {
                    let trimmed = tok.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

fn ws_requests_app_subprotocol(headers: &HeaderMap) -> bool {
    headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .map(|raw| raw.split(',').any(|p| p.trim() == WS_APP_SUBPROTOCOL))
        .unwrap_or(false)
}

fn require_user(
    state: &RelayState,
    headers: &HeaderMap,
    _ignored_query_token: Option<&str>,
) -> Result<JwtClaims, Response> {
    require_user_with_ws(state, headers, false)
}

fn require_user_with_ws(
    state: &RelayState,
    headers: &HeaderMap,
    allow_ws_subprotocol: bool,
) -> Result<JwtClaims, Response> {
    let Some(tok) = extract_jwt(headers, allow_ws_subprotocol) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Missing Bearer JWT token"})),
        )
            .into_response());
    };
    let claims = verify_jwt(&tok, &state.jwt_secret).map_err(|e| {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response()
    })?;
    if state.revoked_jtis.lock().unwrap().contains_key(&claims.jti) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Token has been revoked"})),
        )
            .into_response());
    }
    Ok(claims)
}

// --- Auth, TOTP 2FA & Passkey Endpoints ---

#[derive(Deserialize)]
struct RegisterReq {
    email: String,
    password: String,
}

async fn post_register(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<RegisterReq>,
) -> Response {
    let ip_key = format!("ip:{}", relay_client_ip(peer, &headers, &state.trusted_proxies));
    let acct_key = format!("reg:{}", req.email.trim().to_ascii_lowercase());
    let keys = [ip_key.as_str(), acct_key.as_str()];
    if let Err(retry_after) = state.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many registration attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    if !req.email.contains('@') {
        state.rate_limiter.record_failure(&keys);
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "Valid email required"})),
        )
            .into_response();
    }
    let hash = match hash_password(&req.password) {
        Ok(h) => h,
        Err(e) => {
            state.rate_limiter.record_failure(&keys);
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    let user = match state.db.create_user(&req.email, &hash) {
        Ok(u) => u,
        Err(e) => {
            state.rate_limiter.record_failure(&keys);
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    let token = match issue_jwt(&user.id, &user.email, &state.jwt_secret, RELAY_JWT_TTL_SECS) {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    state.rate_limiter.record_success(&keys);
    Json(serde_json::json!({
        "token": token,
        "ttl_seconds": RELAY_JWT_TTL_SECS,
        "user": {
            "id": user.id,
            "email": user.email,
            "totp_enabled": user.totp_enabled,
        }
    }))
    .into_response()
}

#[derive(Deserialize)]
struct LoginReq {
    email: String,
    password: String,
    #[serde(default)]
    totp_code: Option<String>,
}

async fn post_login(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> Response {
    let ip_key = format!("ip:{}", relay_client_ip(peer, &headers, &state.trusted_proxies));
    let acct_key = format!("login:{}", req.email.trim().to_ascii_lowercase());
    let keys = [ip_key.as_str(), acct_key.as_str()];
    if let Err(retry_after) = state.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed login attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    let Ok(Some(user)) = state.db.find_user_by_email(&req.email) else {
        state.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid email or password"})),
        )
            .into_response();
    };
    if !verify_password(&req.password, &user.password_hash) {
        state.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid email or password"})),
        )
            .into_response();
    }
    if user.totp_enabled {
        let Some(secret) = user.totp_secret.as_deref() else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": "TOTP misconfigured"})),
            )
                .into_response();
        };
        let Some(code) = req.totp_code.as_deref() else {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": "2FA TOTP code required",
                    "totp_required": true
                })),
            )
                .into_response();
        };
        let Some(matched_step) = verify_totp_step(secret, code) else {
            state.rate_limiter.record_failure(&keys);
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "Invalid 2FA TOTP code"})),
            )
                .into_response();
        };
        {
            let mut last = state.last_totp_step.lock().unwrap();
            if let Some(&prev) = last.get(&user.id) {
                if matched_step <= prev {
                    state.rate_limiter.record_failure(&keys);
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({
                            "error": "TOTP code already used — wait for next 30s code"
                        })),
                    )
                        .into_response();
                }
            }
            last.insert(user.id.clone(), matched_step);
        }
    }
    let token = match issue_jwt(&user.id, &user.email, &state.jwt_secret, RELAY_JWT_TTL_SECS) {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    state.rate_limiter.record_success(&keys);
    Json(serde_json::json!({
        "token": token,
        "ttl_seconds": RELAY_JWT_TTL_SECS,
        "user": {
            "id": user.id,
            "email": user.email,
            "totp_enabled": user.totp_enabled,
        }
    }))
    .into_response()
}

/// Rotates a valid Relay JWT: revokes the old `jti` immediately and issues a fresh 24h JWT.
async fn post_refresh(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    revoke_relay_jti(&state, &claims.jti, claims.exp);
    match issue_jwt(&claims.sub, &claims.email, &state.jwt_secret, RELAY_JWT_TTL_SECS) {
        Ok(token) => Json(serde_json::json!({
            "token": token,
            "ttl_seconds": RELAY_JWT_TTL_SECS,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

/// Revokes the active Relay JWT `jti` immediately so it can no longer be used.
async fn post_logout(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    revoke_relay_jti(&state, &claims.jti, claims.exp);
    Json(serde_json::json!({"ok": true, "revoked": true})).into_response()
}

async fn get_me(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some(user)) = state.db.find_user_by_id(&claims.sub) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let passkeys = state.db.list_passkeys(&user.id).unwrap_or_default();
    Json(serde_json::json!({
        "id": user.id,
        "email": user.email,
        "totp_enabled": user.totp_enabled,
        "passkey_count": passkeys.len(),
        "created_at": user.created_at,
    }))
    .into_response()
}

async fn post_totp_setup(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some(user)) = state.db.find_user_by_id(&claims.sub) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if user.totp_enabled {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your password before re-enrolling"
            })),
        )
            .into_response();
    }
    let secret = generate_totp_secret();
    // Keep enrolment secret in memory ONLY — never clobber or disable the DB secret before verification.
    state
        .pending_totp_secrets
        .write()
        .await
        .insert(claims.sub.clone(), secret.clone());
    let uri = totp_otpauth_uri(&claims.email, &secret);
    let qr_svg = totp_qr_svg(&uri).unwrap_or_default();
    Json(serde_json::json!({
        "secret": secret,
        "otpauth_uri": uri,
        "qr_svg": qr_svg,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct TotpVerifyReq {
    code: String,
}

async fn post_totp_enable(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpVerifyReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let ip_key = format!("ip:{}", relay_client_ip(peer, &headers, &state.trusted_proxies));
    let acct_key = format!("totp:{}", claims.sub);
    let keys = [ip_key.as_str(), acct_key.as_str()];
    if let Err(retry_after) = state.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed TOTP attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    let Ok(Some(user)) = state.db.find_user_by_id(&claims.sub) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if user.totp_enabled {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your password before re-enrolling"
            })),
        )
            .into_response();
    }
    let Some(secret) = state
        .pending_totp_secrets
        .read()
        .await
        .get(&claims.sub)
        .cloned()
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "Call /totp/setup first"})),
        )
            .into_response();
    };
    let Some(matched_step) = verify_totp_step(&secret, &req.code) else {
        state.rate_limiter.record_failure(&keys);
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "Invalid 6-digit TOTP code"})),
        )
            .into_response();
    };
    state.rate_limiter.record_success(&keys);
    let _ = state.db.set_totp_secret(&user.id, Some(&secret), true);
    state.pending_totp_secrets.write().await.remove(&claims.sub);
    state
        .last_totp_step
        .lock()
        .unwrap()
        .insert(user.id.clone(), matched_step);
    Json(serde_json::json!({"ok": true, "totp_enabled": true})).into_response()
}

#[derive(Deserialize)]
struct TotpDisableReq {
    password: String,
}

async fn post_totp_disable(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpDisableReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let ip_key = format!("ip:{}", relay_client_ip(peer, &headers, &state.trusted_proxies));
    let acct_key = format!("totp-disable:{}", claims.sub);
    let keys = [ip_key.as_str(), acct_key.as_str()];
    if let Err(retry_after) = state.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed 2FA disable attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    let Ok(Some(user)) = state.db.find_user_by_id(&claims.sub) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !verify_password(&req.password, &user.password_hash) {
        state.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Current account password is required to disable 2FA"})),
        )
            .into_response();
    }
    state.rate_limiter.record_success(&keys);
    let _ = state.db.set_totp_secret(&claims.sub, None, false);
    state.pending_totp_secrets.write().await.remove(&claims.sub);
    state.last_totp_step.lock().unwrap().remove(&claims.sub);
    revoke_relay_jti(&state, &claims.jti, claims.exp);
    match issue_jwt(&user.id, &user.email, &state.jwt_secret, RELAY_JWT_TTL_SECS) {
        Ok(token) => Json(serde_json::json!({
            "ok": true,
            "totp_enabled": false,
            "token": token,
            "ttl_seconds": RELAY_JWT_TTL_SECS,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn post_passkey_challenge(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let challenge = random_challenge_b64();
    state
        .passkey_challenges
        .write()
        .await
        .insert(claims.sub.clone(), challenge.clone());
    Json(serde_json::json!({
        "challenge": challenge,
        "rp": { "name": "OpenSolarPi Relay" },
        "user": { "id": claims.sub, "name": claims.email },
    }))
    .into_response()
}

#[derive(Deserialize)]
struct RegisterPasskeyReq {
    label: String,
    credential_id: String,
    public_key_b64: String,
}

async fn post_register_passkey(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Json(req): Json<RegisterPasskeyReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match state.db.register_passkey(
        &claims.sub,
        &req.label,
        &req.credential_id,
        &req.public_key_b64,
    ) {
        Ok(pk) => Json(pk).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn get_passkeys(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let list = state.db.list_passkeys(&claims.sub).unwrap_or_default();
    Json(list).into_response()
}

// --- Multi-Site Directory, Claiming & RBAC ---

#[derive(Serialize)]
struct SiteDirectoryEntry {
    site_id: String,
    site_name: String,
    online: bool,
    role: SiteRole,
    ssh_enabled: bool,
    pi_ssh_enabled: bool,
    lan_hint: Option<String>,
    version: String,
    last_seen_at: Option<String>,
    connected_since: Option<String>,
    live_pill: Option<SiteLivePill>,
}

async fn get_sites(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let rows = state.db.list_user_sites(&claims.sub).unwrap_or_default();
    let tunnels = state.tunnels.read().await;
    let mut entries = Vec::with_capacity(rows.len());

    for (site, role, member_ssh) in rows {
        let active = tunnels.get(&site.site_id);
        let (online, connected_since, live_pill) = if let Some(t) = active {
            (
                true,
                Some(t.connected_at.to_rfc3339()),
                Some(t.live_pill.read().await.clone()),
            )
        } else {
            (false, None, None)
        };
        entries.push(SiteDirectoryEntry {
            site_id: site.site_id,
            site_name: site.site_name,
            online,
            role,
            ssh_enabled: member_ssh,
            pi_ssh_enabled: site.pi_ssh_enabled,
            lan_hint: site.lan_hint,
            version: site.version,
            last_seen_at: site.last_seen_at,
            connected_since,
            live_pill,
        });
    }

    Json(serde_json::json!({ "sites": entries })).into_response()
}

#[derive(Deserialize)]
struct ClaimSiteReq {
    claim_code: String,
    #[serde(default)]
    site_id: Option<String>,
    #[serde(default)]
    site_name: Option<String>,
}

const CLAIM_ROTATE_AFTER_FAILURES: u32 = 5;

async fn post_claim_site(
    State(state): State<Arc<RelayState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<ClaimSiteReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let ip_key = format!("ip:{}", relay_client_ip(peer, &headers, &state.trusted_proxies));
    let acct_key = format!("claim:{}", claims.sub);
    let keys = [ip_key.as_str(), acct_key.as_str()];
    if let Err(retry_after) = state.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed claim attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    match state.db.claim_site_by_code_for_site(
        &req.claim_code,
        req.site_id.as_deref(),
        &claims.sub,
        req.site_name.as_deref(),
    ) {
        Ok(site) => {
            state.rate_limiter.record_success(&keys);
            state
                .claim_failures_by_site
                .lock()
                .unwrap()
                .remove(&site.site_id);
            Json(serde_json::json!({ "ok": true, "site": site })).into_response()
        }
        Err(_e) => {
            state.rate_limiter.record_failure(&keys);
            // Scope claim-code rotation strictly to the targeted site_id so a failed
            // guess against one site can never DoS unrelated unclaimed Pis.
            if let Some(target_site_id) = req
                .site_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let should_rotate = {
                    let mut fails = state.claim_failures_by_site.lock().unwrap();
                    let entry = fails.entry(target_site_id.to_string()).or_insert(0);
                    *entry = entry.saturating_add(1);
                    if *entry >= CLAIM_ROTATE_AFTER_FAILURES {
                        *entry = 0;
                        true
                    } else {
                        false
                    }
                };
                if should_rotate {
                    if let Ok(true) = state.db.rotate_site_claim_code(target_site_id) {
                        tracing::warn!(
                            "Rotated claim code for unclaimed site '{target_site_id}' after {CLAIM_ROTATE_AFTER_FAILURES} failed claim attempts"
                        );
                    }
                }
            }
            // Generic error message prevents claim-code oracle (never distinguishes unknown vs already-claimed)
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "error": "Unable to claim site — verify the claim code and try again."
                })),
            )
                .into_response()
        }
    }
}

async fn get_site_members(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some((role, _))) = state.db.get_membership(&site_id, &claims.sub) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let members = state.db.list_site_members(&site_id).unwrap_or_default();
    Json(serde_json::json!({
        "site_id": site_id,
        "caller_role": role,
        "members": members,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct UpsertMemberReq {
    email: String,
    role: SiteRole,
    #[serde(default)]
    ssh_enabled: bool,
}

async fn post_upsert_member(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Json(req): Json<UpsertMemberReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some((caller_role, _))) = state.db.get_membership(&site_id, &claims.sub) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if !caller_role.can_manage_members() {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "Only site Owners can manage RBAC members"})),
        )
            .into_response();
    }
    let Ok(Some(target)) = state.db.find_user_by_email(&req.email) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": format!("No registered account for '{}'", req.email)})),
        )
            .into_response();
    };
    if let Err(e) = state
        .db
        .upsert_site_member(&site_id, &target.id, req.role, req.ssh_enabled)
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    let members = state.db.list_site_members(&site_id).unwrap_or_default();
    Json(serde_json::json!({ "ok": true, "members": members })).into_response()
}

async fn delete_site_member(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Path((site_id, email)): Path<(String, String)>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some((caller_role, _))) = state.db.get_membership(&site_id, &claims.sub) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if !caller_role.can_manage_members() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if claims.email.eq_ignore_ascii_case(&email) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "Owners cannot remove themselves"})),
        )
            .into_response();
    }
    let Ok(Some(target)) = state.db.find_user_by_email(&email) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let deleted = state
        .db
        .remove_site_member(&site_id, &target.id)
        .unwrap_or(false);
    Json(serde_json::json!({ "deleted": deleted })).into_response()
}

// --- Alerts & Web Push ---

async fn get_alerts(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let alerts = state
        .db
        .recent_alerts_for_user(&claims.sub, 50)
        .unwrap_or_default();
    Json(alerts).into_response()
}

#[derive(Deserialize)]
struct PushSubscribeReq {
    endpoint: String,
    p256dh: String,
    auth: String,
    #[serde(default)]
    label: Option<String>,
}

async fn post_push_subscribe(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Json(req): Json<PushSubscribeReq>,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match state.db.upsert_push_subscription(
        &claims.sub,
        &req.endpoint,
        &req.p256dh,
        &req.auth,
        req.label.as_deref(),
    ) {
        Ok(sub) => Json(sub).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn get_push_subscriptions(
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let list = state
        .db
        .list_push_subscriptions(&claims.sub)
        .unwrap_or_default();
    Json(list).into_response()
}

async fn post_push_test(State(state): State<Arc<RelayState>>, headers: HeaderMap) -> Response {
    let claims = match require_user(&state, &headers, None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let subs = state
        .db
        .list_push_subscriptions(&claims.sub)
        .unwrap_or_default();
    Json(serde_json::json!({
        "ok": true,
        "subscriptions_targeted": subs.len(),
        "message": "Web Push test queued for registered endpoints."
    }))
    .into_response()
}

// --- Outbound Pi Reverse-Tunnel Handler ---

async fn ws_tunnel_connect(
    ws: WebSocketUpgrade,
    State(state): State<Arc<RelayState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_pi_tunnel(socket, state))
}

async fn handle_pi_tunnel(socket: WebSocket, state: Arc<RelayState>) {
    let (mut sink, mut source) = socket.split();

    // 1. Send Ed25519 challenge nonce
    let nonce = random_challenge_b64();
    let challenge = TunnelFrame::AuthChallenge {
        nonce: nonce.clone(),
    };
    if let Ok(txt) = serde_json::to_string(&challenge) {
        if sink.send(AxumWsMsg::Text(txt)).await.is_err() {
            return;
        }
    }

    // 2. Receive AuthResponse & verify Ed25519 signature
    let site_record = match tokio::time::timeout(Duration::from_secs(15), source.next()).await {
        Ok(Some(Ok(AxumWsMsg::Text(txt)))) => match serde_json::from_str::<TunnelFrame>(&txt) {
            Ok(TunnelFrame::AuthResponse {
                site_id,
                site_name,
                device_public_key,
                claim_code,
                lan_hint,
                ssh_enabled,
                version,
                signature_b64,
            }) => {
                if let Err(e) =
                    verify_device_signature(&device_public_key, nonce.as_bytes(), &signature_b64)
                {
                    let err = TunnelFrame::AuthError {
                        reason: format!("Ed25519 verification failed: {e}"),
                    };
                    let _ = sink
                        .send(AxumWsMsg::Text(serde_json::to_string(&err).unwrap_or_default()))
                        .await;
                    return;
                }
                match state.db.upsert_device(
                    &site_id,
                    &site_name,
                    &device_public_key,
                    &claim_code,
                    lan_hint.as_deref(),
                    ssh_enabled,
                    &version,
                ) {
                    Ok(rec) => rec,
                    Err(e) => {
                        let err = TunnelFrame::AuthError {
                            reason: e.to_string(),
                        };
                        let _ = sink
                            .send(AxumWsMsg::Text(serde_json::to_string(&err).unwrap_or_default()))
                            .await;
                        return;
                    }
                }
            }
            _ => return,
        },
        _ => return,
    };

    let assigned_site_id = site_record.site_id.clone();
    let auth_ok = TunnelFrame::AuthOk {
        assigned_site_id: assigned_site_id.clone(),
        claimed: site_record.claimed,
        offline_alert_after_s: state.offline_alert_after_s,
    };
    if let Ok(txt) = serde_json::to_string(&auth_ok) {
        if sink.send(AxumWsMsg::Text(txt)).await.is_err() {
            return;
        }
    }

    tracing::info!(
        "Pi tunnel connected: site_id={} claimed={} ssh={}",
        assigned_site_id,
        site_record.claimed,
        site_record.pi_ssh_enabled
    );

    // If this site previously triggered an offline alert, record recovery!
    if let Some(prev) = state.offline_tracker.write().await.remove(&assigned_site_id) {
        if prev.alert_sent {
            let msg = format!("Raspberry Pi '{}' reconnected to Relay.", site_record.site_name);
            let _ = state
                .db
                .record_relay_alert(&assigned_site_id, "info", "Pi Reconnected", &msg);
            dispatch_relay_webhook(&state.alert_webhook_url, &assigned_site_id, "info", "Pi Reconnected", &msg).await;
        }
    }

    let (out_tx, mut out_rx) = mpsc::channel::<TunnelFrame>(256);
    let tunnel = Arc::new(ActiveTunnel {
        site_id: assigned_site_id.clone(),
        out_tx: out_tx.clone(),
        pending_http: RwLock::new(HashMap::new()),
        ws_streams: RwLock::new(HashMap::new()),
        tcp_streams: RwLock::new(HashMap::new()),
        connected_at: Utc::now(),
        last_heartbeat: RwLock::new(Utc::now()),
        live_pill: RwLock::new(SiteLivePill::default()),
        pi_ssh_enabled: site_record.pi_ssh_enabled,
    });

    state
        .tunnels
        .write()
        .await
        .insert(assigned_site_id.clone(), Arc::clone(&tunnel));

    let writer = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if let Ok(txt) = serde_json::to_string(&frame) {
                if sink.send(AxumWsMsg::Text(txt)).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = source.next().await {
        match msg {
            AxumWsMsg::Text(txt) => {
                let Ok(frame) = serde_json::from_str::<TunnelFrame>(&txt) else {
                    continue;
                };
                match frame {
                    TunnelFrame::Heartbeat { ts_ms, pill } => {
                        *tunnel.last_heartbeat.write().await = Utc::now();
                        *tunnel.live_pill.write().await = pill;
                        let _ = state.db.touch_site_seen(&tunnel.site_id);
                        let _ = out_tx.send(TunnelFrame::HeartbeatAck { ts_ms }).await;
                    }
                    TunnelFrame::HttpResponse { ref req_id, .. } => {
                        if let Some(tx) = tunnel.pending_http.write().await.remove(req_id) {
                            let _ = tx.send(frame);
                        }
                    }
                    TunnelFrame::WsData { ref stream_id, .. }
                    | TunnelFrame::WsClose { ref stream_id, .. } => {
                        let sid = stream_id.clone();
                        let is_close = matches!(frame, TunnelFrame::WsClose { .. });
                        let maybe = tunnel.ws_streams.read().await.get(&sid).cloned();
                        if let Some(stx) = maybe {
                            let _ = stx.send(frame).await;
                        }
                        if is_close {
                            tunnel.ws_streams.write().await.remove(&sid);
                        }
                    }
                    TunnelFrame::TcpData { ref stream_id, .. }
                    | TunnelFrame::TcpClose { ref stream_id, .. } => {
                        let sid = stream_id.clone();
                        let is_close = matches!(frame, TunnelFrame::TcpClose { .. });
                        let maybe = tunnel.tcp_streams.read().await.get(&sid).cloned();
                        if let Some(stx) = maybe {
                            let _ = stx.send(frame).await;
                        }
                        if is_close {
                            tunnel.tcp_streams.write().await.remove(&sid);
                        }
                    }
                    _ => {}
                }
            }
            AxumWsMsg::Close(_) => break,
            _ => {}
        }
    }

    writer.abort();
    // Only remove if our Arc is still the current registered tunnel
    let mut map = state.tunnels.write().await;
    if map
        .get(&assigned_site_id)
        .map(|cur| Arc::ptr_eq(cur, &tunnel))
        .unwrap_or(false)
    {
        map.remove(&assigned_site_id);
        drop(map);
        tracing::warn!("Pi tunnel disconnected: site_id={assigned_site_id}");
        if let Ok(Some(s)) = state.db.get_site(&assigned_site_id) {
            if s.claimed {
                state.offline_tracker.write().await.insert(
                    assigned_site_id,
                    OfflineTrackerEntry {
                        disconnected_at: Utc::now(),
                        alert_sent: false,
                    },
                );
            }
        }
    }
}

// --- Zero-Storage Proxies (HTTP, WS Stream, E2EE SSH) ---

async fn proxy_http(
    State(state): State<Arc<RelayState>>,
    Path((site_id, rest)): Path<(String, String)>,
    req: Request<Body>,
) -> Response {
    let query_str = req.uri().query().map(String::from);
    let claims = match require_user(&state, req.headers(), None) {
        Ok(c) => c,
        Err(resp) => return resp,
    };

    let Ok(Some((role, _))) = state.db.get_membership(&site_id, &claims.sub) else {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "You do not have access to this site"})),
        )
            .into_response();
    };

    let method = req.method().clone();
    let candidate_path = format!("/{rest}");
    if !role.can_access_proxy_request(method.as_str(), &candidate_path) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "Forbidden: Viewer role cannot modify settings or read admin/configuration endpoints."
            })),
        )
            .into_response();
    }

    let Some(tunnel) = state.tunnels.read().await.get(&site_id).cloned() else {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": format!("Site '{site_id}' is currently offline")})),
        )
            .into_response();
    };

    let mut forward_headers = BTreeMap::new();
    for (k, v) in req.headers() {
        let lower = k.as_str().to_ascii_lowercase();
        if matches!(lower.as_str(), "content-type" | "accept") {
            if let Ok(s) = v.to_str() {
                forward_headers.insert(lower, s.to_string());
            }
        }
    }

    // Strip `token=` query param before forwarding to Pi
    let clean_query = query_str.map(|q| strip_token_param(&q)).filter(|q| !q.is_empty());
    let path_and_query = match clean_query {
        Some(q) => format!("/{rest}?{q}"),
        None => format!("/{rest}"),
    };

    let body_bytes = to_bytes(req.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap_or_default();

    let req_id = Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    tunnel.pending_http.write().await.insert(req_id.clone(), tx);

    let frame = TunnelFrame::HttpRequest {
        req_id: req_id.clone(),
        method: method.to_string(),
        path_and_query,
        headers: forward_headers,
        body_b64: B64.encode(&body_bytes),
        actor_role: role,
    };

    if tunnel.out_tx.send(frame).await.is_err() {
        tunnel.pending_http.write().await.remove(&req_id);
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": "Tunnel write failed"})),
        )
            .into_response();
    }

    match tokio::time::timeout(Duration::from_secs(20), rx).await {
        Ok(Ok(TunnelFrame::HttpResponse {
            status,
            headers,
            body_b64,
            ..
        })) => {
            let bytes = B64.decode(&body_b64).unwrap_or_default();
            let code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            let mut resp = Response::builder().status(code);
            for (k, v) in headers {
                if let (Ok(hn), Ok(hv)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&v),
                ) {
                    resp = resp.header(hn, hv);
                }
            }
            resp.body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        _ => {
            tunnel.pending_http.write().await.remove(&req_id);
            (
                StatusCode::GATEWAY_TIMEOUT,
                Json(serde_json::json!({"error": "Timed out waiting for Raspberry Pi response"})),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct ProxyWsQuery {
    topics: Option<String>,
}

async fn proxy_ws_stream(
    ws: WebSocketUpgrade,
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Query(q): Query<ProxyWsQuery>,
) -> Response {
    let claims = match require_user_with_ws(&state, &headers, true) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some((role, _))) = state.db.get_membership(&site_id, &claims.sub) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Some(tunnel) = state.tunnels.read().await.get(&site_id).cloned() else {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": "Site is offline"})),
        )
            .into_response();
    };

    let path = match q.topics {
        Some(t) if !t.is_empty() => format!("/api/v1/ws/stream?topics={t}"),
        _ => "/api/v1/ws/stream".into(),
    };

    if ws_requests_app_subprotocol(&headers) {
        ws.protocols([WS_APP_SUBPROTOCOL])
            .on_upgrade(move |socket| handle_proxy_ws(socket, tunnel, path, role))
    } else {
        ws.on_upgrade(move |socket| handle_proxy_ws(socket, tunnel, path, role))
    }
}

async fn handle_proxy_ws(
    socket: WebSocket,
    tunnel: Arc<ActiveTunnel>,
    path_and_query: String,
    role: SiteRole,
) {
    let (mut client_sink, mut client_source) = socket.split();
    let stream_id = Uuid::new_v4().to_string();
    let (from_pi_tx, mut from_pi_rx) = mpsc::channel::<TunnelFrame>(128);
    tunnel
        .ws_streams
        .write()
        .await
        .insert(stream_id.clone(), from_pi_tx);

    if tunnel
        .out_tx
        .send(TunnelFrame::WsOpen {
            stream_id: stream_id.clone(),
            path_and_query,
            actor_role: role,
        })
        .await
        .is_err()
    {
        tunnel.ws_streams.write().await.remove(&stream_id);
        return;
    }

    loop {
        tokio::select! {
            pi_frame = from_pi_rx.recv() => {
                match pi_frame {
                    Some(TunnelFrame::WsData { text, .. }) => {
                        if client_sink.send(AxumWsMsg::Text(text)).await.is_err() {
                            break;
                        }
                    }
                    Some(TunnelFrame::WsClose { .. }) | None => break,
                    _ => {}
                }
            }
            client_msg = client_source.next() => {
                match client_msg {
                    Some(Ok(AxumWsMsg::Text(text))) => {
                        if !role.can_control() {
                            let _ = client_sink.send(AxumWsMsg::Text(
                                serde_json::json!({"kind":"error","error":"Viewer role is read-only"}).to_string()
                            )).await;
                            continue;
                        }
                        if tunnel.out_tx.send(TunnelFrame::WsData {
                            stream_id: stream_id.clone(),
                            text,
                        }).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMsg::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }

    tunnel.ws_streams.write().await.remove(&stream_id);
    let _ = tunnel
        .out_tx
        .send(TunnelFrame::WsClose {
            stream_id,
            reason: None,
        })
        .await;
}

#[derive(Deserialize)]
struct ProxySshQuery {
    #[serde(default)]
    port: u16,
}

/// E2EE Remote SSH raw TCP forwarder: Relay never sees SSH keys or decrypted session contents.
async fn proxy_ssh_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<RelayState>>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Query(q): Query<ProxySshQuery>,
) -> Response {
    let claims = match require_user_with_ws(&state, &headers, true) {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Some((_role, member_ssh))) = state.db.get_membership(&site_id, &claims.sub) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    if !member_ssh {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "SSH access is not enabled for your user on this site"})),
        )
            .into_response();
    }
    let Some(tunnel) = state.tunnels.read().await.get(&site_id).cloned() else {
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": "Site is offline"})),
        )
            .into_response();
    };
    if !tunnel.pi_ssh_enabled {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "E2EE Remote SSH is disabled on the Raspberry Pi"})),
        )
            .into_response();
    }

    if ws_requests_app_subprotocol(&headers) {
        ws.protocols([WS_APP_SUBPROTOCOL])
            .on_upgrade(move |socket| handle_proxy_ssh(socket, tunnel, q.port))
    } else {
        ws.on_upgrade(move |socket| handle_proxy_ssh(socket, tunnel, q.port))
    }
}

async fn handle_proxy_ssh(socket: WebSocket, tunnel: Arc<ActiveTunnel>, target_port: u16) {
    let (mut client_sink, mut client_source) = socket.split();
    let stream_id = Uuid::new_v4().to_string();
    let (from_pi_tx, mut from_pi_rx) = mpsc::channel::<TunnelFrame>(256);
    tunnel
        .tcp_streams
        .write()
        .await
        .insert(stream_id.clone(), from_pi_tx);

    if tunnel
        .out_tx
        .send(TunnelFrame::TcpOpen {
            stream_id: stream_id.clone(),
            target_port,
        })
        .await
        .is_err()
    {
        tunnel.tcp_streams.write().await.remove(&stream_id);
        return;
    }

    loop {
        tokio::select! {
            pi_frame = from_pi_rx.recv() => {
                match pi_frame {
                    Some(TunnelFrame::TcpData { data_b64, .. }) => {
                        if let Ok(bytes) = B64.decode(&data_b64) {
                            if client_sink.send(AxumWsMsg::Binary(bytes)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Some(TunnelFrame::TcpClose { .. }) | None => break,
                    _ => {}
                }
            }
            client_msg = client_source.next() => {
                match client_msg {
                    Some(Ok(AxumWsMsg::Binary(bytes))) => {
                        if tunnel.out_tx.send(TunnelFrame::TcpData {
                            stream_id: stream_id.clone(),
                            data_b64: B64.encode(&bytes),
                        }).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMsg::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }

    tunnel.tcp_streams.write().await.remove(&stream_id);
    let _ = tunnel
        .out_tx
        .send(TunnelFrame::TcpClose {
            stream_id,
            reason: None,
        })
        .await;
}

// --- Pi Offline Heartbeat Monitor ---

fn spawn_offline_heartbeat_monitor(state: Arc<RelayState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            let now = Utc::now();
            let threshold = state.offline_alert_after_s as i64;
            let mut to_alert = Vec::new();
            {
                let mut tracker = state.offline_tracker.write().await;
                for (site_id, entry) in tracker.iter_mut() {
                    if !entry.alert_sent && (now - entry.disconnected_at).num_seconds() >= threshold {
                        entry.alert_sent = true;
                        to_alert.push(site_id.clone());
                    }
                }
            }

            for site_id in to_alert {
                let name = state
                    .db
                    .get_site(&site_id)
                    .ok()
                    .flatten()
                    .map(|s| s.site_name)
                    .unwrap_or_else(|| site_id.clone());
                let msg = format!(
                    "Raspberry Pi '{name}' ({site_id}) has been unreachable for >{}s.",
                    state.offline_alert_after_s
                );
                let _ = state
                    .db
                    .record_relay_alert(&site_id, "critical", "Pi Offline Heartbeat Alert", &msg);
                dispatch_relay_webhook(
                    &state.alert_webhook_url,
                    &site_id,
                    "critical",
                    "Pi Offline Heartbeat Alert",
                    &msg,
                )
                .await;
            }
        }
    })
}

async fn dispatch_relay_webhook(
    webhook_url: &Option<String>,
    site_id: &str,
    severity: &str,
    title: &str,
    message: &str,
) {
    let Some(url) = webhook_url.as_deref().filter(|u| !u.is_empty()) else {
        return;
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build();
    if let Ok(c) = client {
        let _ = c
            .post(url)
            .json(&serde_json::json!({
                "source": "opensolar-relay",
                "site_id": site_id,
                "severity": severity,
                "title": title,
                "message": message,
                "timestamp": Utc::now().to_rfc3339(),
            }))
            .send()
            .await;
    }
}

fn strip_token_param(query: &str) -> String {
    query
        .split('&')
        .filter(|p| !p.starts_with("token="))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn viewer_get_config_returns_403_on_relay_proxy() {
        let dir = std::env::temp_dir().join(format!("osp_relay_rbac_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(RelayDb::open(&dir.join("relay.db")).unwrap());
        let user = db
            .create_user("viewer@example.com", "placeholder-hash")
            .unwrap();
        let site = db
            .upsert_device(
                "site-1",
                "Test Site",
                "ed25519:testkey",
                "OSP-1234-ABCD",
                None,
                false,
                "0.1.0",
            )
            .unwrap();
        db.upsert_site_member(&site.site_id, &user.id, SiteRole::Viewer, false)
            .unwrap();

        let secret = b"test-relay-jwt-secret-0123456789abcdef".to_vec();
        let jwt = issue_jwt(&user.id, &user.email, &secret, 1).unwrap();
        let state = Arc::new(RelayState {
            db,
            jwt_secret: secret,
            offline_alert_after_s: 120,
            alert_webhook_url: None,
            tunnels: RwLock::new(HashMap::new()),
            offline_tracker: RwLock::new(HashMap::new()),
            passkey_challenges: RwLock::new(HashMap::new()),
            pending_totp_secrets: RwLock::new(HashMap::new()),
            last_totp_step: std::sync::Mutex::new(HashMap::new()),
            revoked_jtis: std::sync::Mutex::new(HashMap::new()),
            rate_limiter: AuthRateLimiter::default(),
            claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
            trusted_proxies: Vec::new(),
        });

        let app = Router::new()
            .route("/proxy/:site_id/*rest", any(proxy_http))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();
        for path in [
            "api/v1/config",
            "api/v1/remote/status",
            "api/v1/integrations/mqtt-bridge",
            "api/v1/settings",
            "api/v1/sys/status",
            "api/v1/diagnostics/modbus-scan",
            "api/v1/profiles/custom",
            "api/v1/offgrid/status",
        ] {
            let resp = client
                .get(format!("http://{addr}/proxy/{}/{path}", site.site_id))
                .bearer_auth(&jwt)
                .send()
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "Expected 403 for Viewer GET /{path}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn relay_rate_limits_login_revokes_jwt_on_logout_and_rotates_claim_code() {
        let dir = std::env::temp_dir().join(format!("osp_relay_sec_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(RelayDb::open(&dir.join("relay.db")).unwrap());
        let pw_hash = hash_password("RelaySecretPass2026!").unwrap();
        let _user = db.create_user("owner@example.com", &pw_hash).unwrap();
        let original_code = "OSP-AAAA-BBBB";
        let untouched_code = "OSP-CCCC-DDDD";
        let _site = db
            .upsert_device(
                "site-unclaimed",
                "Cabin Pi",
                "ed25519:cabin",
                original_code,
                None,
                false,
                "0.1.0",
            )
            .unwrap();
        let _untouched = db
            .upsert_device(
                "site-untouched",
                "Barn Pi",
                "ed25519:barn",
                untouched_code,
                None,
                false,
                "0.1.0",
            )
            .unwrap();

        let secret = b"test-relay-jwt-secret-0123456789abcdef".to_vec();
        let state = Arc::new(RelayState {
            db: Arc::clone(&db),
            jwt_secret: secret.clone(),
            offline_alert_after_s: 120,
            alert_webhook_url: None,
            tunnels: RwLock::new(HashMap::new()),
            offline_tracker: RwLock::new(HashMap::new()),
            passkey_challenges: RwLock::new(HashMap::new()),
            pending_totp_secrets: RwLock::new(HashMap::new()),
            last_totp_step: std::sync::Mutex::new(HashMap::new()),
            revoked_jtis: std::sync::Mutex::new(
                db.load_active_revoked_jtis(Utc::now().timestamp())
                    .unwrap_or_default(),
            ),
            rate_limiter: AuthRateLimiter::default(),
            claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
            trusted_proxies: Vec::new(),
        });

        let app = Router::new()
            .route("/api/v1/auth/login", post(post_login))
            .route("/api/v1/auth/refresh", post(post_refresh))
            .route("/api/v1/auth/logout", post(post_logout))
            .route("/api/v1/auth/me", get(get_me))
            .route("/api/v1/sites/claim", post(post_claim_site))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();

        // 1. Login -> 24h JWT
        let login_json: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({
                "email": "owner@example.com",
                "password": "RelaySecretPass2026!"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(login_json["ttl_seconds"], 86400);
        let jwt1 = login_json["token"].as_str().unwrap().to_string();

        // 2. Refresh revokes jwt1 and issues jwt2
        let ref_json: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/auth/refresh"))
            .bearer_auth(&jwt1)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let jwt2 = ref_json["token"].as_str().unwrap().to_string();
        assert_ne!(jwt1, jwt2);
        let r_old = client
            .get(format!("http://{addr}/api/v1/auth/me"))
            .bearer_auth(&jwt1)
            .send()
            .await
            .unwrap();
        assert_eq!(r_old.status(), StatusCode::UNAUTHORIZED);

        // 3. Five failed claim attempts targeting site-unclaimed rotate ONLY site-unclaimed,
        //    leaving site-untouched's claim code completely unchanged (no global DoS).
        for i in 0..5 {
            let c_resp = client
                .post(format!("http://{addr}/api/v1/sites/claim"))
                .bearer_auth(&jwt2)
                .json(&serde_json::json!({
                    "site_id": "site-unclaimed",
                    "claim_code": format!("OSP-BAD{i}-0000")
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(c_resp.status(), StatusCode::BAD_REQUEST);
            let txt = c_resp.text().await.unwrap();
            assert!(txt.contains("Unable to claim site"));
            assert!(!txt.contains("No Raspberry Pi found"));
        }
        let updated_site = db.get_site("site-unclaimed").unwrap().unwrap();
        assert_ne!(
            updated_site.claim_code, original_code,
            "Targeted site claim code must rotate after 5 failed attempts"
        );
        let untouched_site = db.get_site("site-untouched").unwrap().unwrap();
        assert_eq!(
            untouched_site.claim_code, untouched_code,
            "Unrelated unclaimed site must NOT have its claim code rotated"
        );

        // 4. Logout revokes jwt2 immediately AND persists across simulated Relay restart
        let lo = client
            .post(format!("http://{addr}/api/v1/auth/logout"))
            .bearer_auth(&jwt2)
            .send()
            .await
            .unwrap();
        assert_eq!(lo.status(), StatusCode::OK);
        let r_after = client
            .get(format!("http://{addr}/api/v1/auth/me"))
            .bearer_auth(&jwt2)
            .send()
            .await
            .unwrap();
        assert_eq!(r_after.status(), StatusCode::UNAUTHORIZED);

        // Simulate Relay restart: rebuild RelayState from the same SQLite DB
        let restarted_state = Arc::new(RelayState {
            db: Arc::clone(&db),
            jwt_secret: secret,
            offline_alert_after_s: 120,
            alert_webhook_url: None,
            tunnels: RwLock::new(HashMap::new()),
            offline_tracker: RwLock::new(HashMap::new()),
            passkey_challenges: RwLock::new(HashMap::new()),
            pending_totp_secrets: RwLock::new(HashMap::new()),
            last_totp_step: std::sync::Mutex::new(HashMap::new()),
            revoked_jtis: std::sync::Mutex::new(
                db.load_active_revoked_jtis(Utc::now().timestamp())
                    .unwrap_or_default(),
            ),
            rate_limiter: AuthRateLimiter::default(),
            claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
            trusted_proxies: Vec::new(),
        });
        let mut auth_headers = HeaderMap::new();
        auth_headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {jwt2}")).unwrap(),
        );
        assert!(
            require_user(&restarted_state, &auth_headers, None).is_err(),
            "Revoked JWT must remain rejected after Relay restart"
        );

        // 5. Spoofing X-Forwarded-For from an untrusted peer CANNOT bypass IP rate-limiting
        //    (Note: the 5 claim failures above already filled the 127.0.0.1 IP bucket on `addr`,
        //     so let's also verify directly on a fresh server instance with distinct spoofed XFFs.)
        let restarted_app = Router::new()
            .route("/api/v1/auth/login", post(post_login))
            .with_state(restarted_state);
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener2,
                restarted_app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        for i in 0..5 {
            let bad = client
                .post(format!("http://{addr2}/api/v1/auth/login"))
                .header("x-forwarded-for", format!("198.51.100.{}", i + 10))
                .json(&serde_json::json!({
                    "email": format!("victim{i}@example.com"),
                    "password": "wrong-password"
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
        }
        // 6th attempt uses yet another spoofed X-Forwarded-For AND a valid account, but must still
        // get 429 because untrusted XFF is ignored and the real peer IP (127.0.0.1) is locked out.
        let locked = client
            .post(format!("http://{addr2}/api/v1/auth/login"))
            .header("x-forwarded-for", "203.0.113.250")
            .json(&serde_json::json!({
                "email": "owner@example.com",
                "password": "RelaySecretPass2026!"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

        // 6. Verify trusted proxy helper only honors X-Forwarded-For when peer is trusted
        let peer_direct: SocketAddr = "127.0.0.1:54321".parse().unwrap();
        let mut xff_headers = HeaderMap::new();
        xff_headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.42, 127.0.0.1"),
        );
        assert_eq!(relay_client_ip(peer_direct, &xff_headers, &[]), "127.0.0.1");
        assert_eq!(
            relay_client_ip(peer_direct, &xff_headers, &[peer_direct.ip()]),
            "198.51.100.42"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn relay_rejects_query_token_accepts_ws_subprotocol_and_enforces_cors() {
        let dir = std::env::temp_dir().join(format!("osp_relay_cors_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(RelayDb::open(&dir.join("relay.db")).unwrap());
        let user = db
            .create_user("owner@example.com", "placeholder-hash")
            .unwrap();
        let site = db
            .upsert_device(
                "site-cors",
                "CORS Site",
                "ed25519:corskey",
                "OSP-9999-XXXX",
                None,
                false,
                "0.1.0",
            )
            .unwrap();
        db.upsert_site_member(&site.site_id, &user.id, SiteRole::Owner, true)
            .unwrap();

        let secret = b"test-relay-jwt-secret-0123456789abcdef".to_vec();
        let jwt = issue_jwt(&user.id, &user.email, &secret, 3600).unwrap();
        let state = Arc::new(RelayState {
            db,
            jwt_secret: secret,
            offline_alert_after_s: 120,
            alert_webhook_url: None,
            tunnels: RwLock::new(HashMap::new()),
            offline_tracker: RwLock::new(HashMap::new()),
            passkey_challenges: RwLock::new(HashMap::new()),
            pending_totp_secrets: RwLock::new(HashMap::new()),
            last_totp_step: std::sync::Mutex::new(HashMap::new()),
            revoked_jtis: std::sync::Mutex::new(HashMap::new()),
            rate_limiter: AuthRateLimiter::default(),
            claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
            trusted_proxies: Vec::new(),
        });

        let app = Router::new()
            .route("/api/v1/health", get(get_health))
            .route("/proxy/:site_id/api/v1/ws/stream", get(proxy_ws_stream))
            .route("/proxy/:site_id/*rest", any(proxy_http))
            .layer(build_relay_cors_layer())
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();

        // 1. ?token= query parameter MUST be rejected (401) on HTTP proxy and WS routes
        let q_http = client
            .get(format!(
                "http://{addr}/proxy/{}/api/v1/metrics?token={jwt}",
                site.site_id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(
            q_http.status(),
            StatusCode::UNAUTHORIZED,
            "Relay HTTP proxy must reject ?token= query auth"
        );

        let q_ws = client
            .get(format!(
                "http://{addr}/proxy/{}/api/v1/ws/stream?token={jwt}",
                site.site_id
            ))
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .send()
            .await
            .unwrap();
        assert_eq!(
            q_ws.status(),
            StatusCode::UNAUTHORIZED,
            "Relay WS proxy must reject ?token= query auth"
        );

        // 2. Sec-WebSocket-Protocol: opensolar.v1, opensolar-auth.<jwt> authenticates on WS
        //    (reaches BAD_GATEWAY because site tunnel is offline, NOT 401!)
        let sub_ws = client
            .get(format!(
                "http://{addr}/proxy/{}/api/v1/ws/stream",
                site.site_id
            ))
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header(
                header::SEC_WEBSOCKET_PROTOCOL,
                format!("opensolar.v1, opensolar-auth.{jwt}"),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(
            sub_ws.status(),
            StatusCode::BAD_GATEWAY,
            "Valid Sec-WebSocket-Protocol JWT must pass Relay auth"
        );

        // 3. Strict CORS rejects arbitrary origins and allows localhost
        let evil_cors = client
            .get(format!("http://{addr}/api/v1/health"))
            .header(header::ORIGIN, "https://evil.example")
            .send()
            .await
            .unwrap();
        assert!(
            evil_cors
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "Arbitrary third-party Origin must NOT be granted Access-Control-Allow-Origin"
        );

        let local_cors = client
            .get(format!("http://{addr}/api/v1/health"))
            .header(header::ORIGIN, "http://localhost:5173")
            .send()
            .await
            .unwrap();
        assert_eq!(
            local_cors
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("http://localhost:5173")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn relay_totp_prevents_clobber_replay_and_requires_password_to_disable() {
        use auth::totp_code_for_step;
        let dir = std::env::temp_dir().join(format!("osp_relay_totp_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(RelayDb::open(&dir.join("relay.db")).unwrap());
        let pw_hash = hash_password("RelayTotpPass2026!").unwrap();
        let _user = db.create_user("totp@example.com", &pw_hash).unwrap();

        let secret = b"test-relay-jwt-secret-0123456789abcdef".to_vec();
        let state = Arc::new(RelayState {
            db: Arc::clone(&db),
            jwt_secret: secret,
            offline_alert_after_s: 120,
            alert_webhook_url: None,
            tunnels: RwLock::new(HashMap::new()),
            offline_tracker: RwLock::new(HashMap::new()),
            passkey_challenges: RwLock::new(HashMap::new()),
            pending_totp_secrets: RwLock::new(HashMap::new()),
            last_totp_step: std::sync::Mutex::new(HashMap::new()),
            revoked_jtis: std::sync::Mutex::new(HashMap::new()),
            rate_limiter: AuthRateLimiter::default(),
            claim_failures_by_site: std::sync::Mutex::new(HashMap::new()),
            trusted_proxies: Vec::new(),
        });

        let app = Router::new()
            .route("/api/v1/auth/login", post(post_login))
            .route("/api/v1/auth/me", get(get_me))
            .route("/api/v1/auth/totp/setup", post(post_totp_setup))
            .route("/api/v1/auth/totp/enable", post(post_totp_enable))
            .route("/api/v1/auth/totp/disable", post(post_totp_disable))
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let client = reqwest::Client::new();
        let now_step = || (Utc::now().timestamp().max(0) as u64) / 30;

        // 1. Login and start TOTP setup (pending only, DB still totp_enabled=false)
        let login: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({
                "email": "totp@example.com",
                "password": "RelayTotpPass2026!"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let jwt = login["token"].as_str().unwrap().to_string();

        let setup: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/auth/totp/setup"))
            .bearer_auth(&jwt)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let totp_secret = setup["secret"].as_str().unwrap().to_string();

        // 2. Confirm enrolment with step - 1
        let enrol_code = totp_code_for_step(&totp_secret, now_step() - 1).unwrap();
        let en_resp = client
            .post(format!("http://{addr}/api/v1/auth/totp/enable"))
            .bearer_auth(&jwt)
            .json(&serde_json::json!({"code": enrol_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(en_resp.status(), StatusCode::OK);

        // 3. Re-calling /totp/setup while 2FA is active MUST return 409 and NOT disable/clobber 2FA!
        let re_setup = client
            .post(format!("http://{addr}/api/v1/auth/totp/setup"))
            .bearer_auth(&jwt)
            .send()
            .await
            .unwrap();
        assert_eq!(re_setup.status(), StatusCode::CONFLICT);
        let u_check = db.find_user_by_email("totp@example.com").unwrap().unwrap();
        assert!(
            u_check.totp_enabled && u_check.totp_secret.as_deref() == Some(totp_secret.as_str()),
            "Calling /totp/setup while active must never disable or clobber TOTP secret"
        );

        // 4. Login with next step succeeds, but replaying that same code fails (401)!
        let code_now = totp_code_for_step(&totp_secret, now_step()).unwrap();
        let ok_login = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({
                "email": "totp@example.com",
                "password": "RelayTotpPass2026!",
                "totp_code": code_now
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok_login.status(), StatusCode::OK);

        let replay_login = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({
                "email": "totp@example.com",
                "password": "RelayTotpPass2026!",
                "totp_code": code_now
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            replay_login.status(),
            StatusCode::UNAUTHORIZED,
            "Replayed TOTP code on Relay login must be rejected"
        );

        // 5. Disabling TOTP without password -> 422; wrong password -> 401; right password -> 200 & revokes old JWT
        let no_pw = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&jwt)
            .send()
            .await
            .unwrap();
        assert!(no_pw.status().is_client_error());

        let bad_pw = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&jwt)
            .json(&serde_json::json!({"password": "WrongPassword!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_pw.status(), StatusCode::UNAUTHORIZED);

        let dis_ok = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&jwt)
            .json(&serde_json::json!({"password": "RelayTotpPass2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(dis_ok.status(), StatusCode::OK);
        let dis_json: serde_json::Value = dis_ok.json().await.unwrap();
        assert_eq!(dis_json["totp_enabled"], false);
        assert!(dis_json["token"].as_str().is_some());

        // Old JWT was revoked on disable
        let old_jwt_check = client
            .get(format!("http://{addr}/api/v1/auth/me"))
            .bearer_auth(&jwt)
            .send()
            .await
            .unwrap();
        assert_eq!(old_jwt_check.status(), StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

