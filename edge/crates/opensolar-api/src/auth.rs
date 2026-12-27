use crate::poller::SharedState;
use anyhow::{anyhow, Context, Result};
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::Body;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine;
use chacha20poly1305::aead::Aead;
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use chrono::{Duration as ChronoDuration, Utc};
use hmac::{Hmac, Mac};
use opensolar_core::DeviceIdentity;
use opensolar_storage::Storage;
use qrcode::render::svg;
use qrcode::QrCode;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use tokio::sync::RwLock;
use tower_http::cors::{AllowOrigin, CorsLayer};
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;
type HmacSha512 = Hmac<Sha512>;

/// CNSA 2.0 highest-category algorithm suite for owner auth (Kiel's
/// direction, Dec 11 2026). Applied now: opaque 256-bit device tokens
/// hashed at rest with SHA-512, HMAC-SHA-512 session tokens, AES-256-GCM
/// for the TOTP secret at rest. Staged for later, named here so the
/// versioned credential format can slot them in without breaking paired
/// devices: ML-KEM-1024 hybrid key establishment (PQ TLS) and ML-DSA-87
/// signatures (already the OTA release-signing choice, PR #47). Passkeys
/// (WebAuthn) are also later — they need HTTPS, which raw LAN HTTP lacks.
/// No classically-signed token (Ed25519/ECDSA JWT) is ever the credential:
/// symmetric tokens are already post-quantum resistant.
pub const CNSA_SYMMETRIC_ALG: &str = "aes-256-gcm";
pub const CNSA_HASH_ALG: &str = "sha-512";
pub const CNSA_KEM_ALG: &str = "ml-kem-1024";
pub const CNSA_SIGNATURE_ALG: &str = "ml-dsa-87";
/// Current device-credential format version. v1 tokens look like
/// `osp_dev_v1.sha-512.<64 hex chars>` — version and hash algorithm are
/// explicit in the token and in the stored record (crypto agility).
/// Legacy Phase 1 tokens (`osp_dev_<64 hex>`, SHA-256 at rest) still
/// verify and are upgraded to v1/SHA-512 on first use.
pub const DEVICE_CREDENTIAL_VERSION: u32 = 1;
const DEVICE_TOKEN_PREFIX_V1: &str = "osp_dev_v1.sha-512.";
const DEVICE_TOKEN_PREFIX_LEGACY: &str = "osp_dev_";

const ADMIN_HASH_KV_KEY: &str = "edge_admin_hash";
const TOKEN_EPOCH_KV_KEY: &str = "edge_token_epoch";
const REVOKED_JTIS_KV_KEY: &str = "edge_revoked_jtis_json";
const BOOTSTRAP_CREATED_AT_KV_KEY: &str = "edge_bootstrap_created_at_ts";
/// Persisted TOTP (RFC 6238) second factor for the single Edge admin.
///
/// The secret is stored **encrypted** in the SQLite KV
/// (`edge_totp_secret_enc`, XChaCha20-Poly1305, see
/// [`encrypt_totp_secret`]): the wrapping key is derived from the
/// on-device Ed25519 identity key (`DeviceIdentity::derive_wrapping_key`),
/// so a bare database leak no longer hands out the secret. The legacy
/// plaintext key (`edge_totp_secret`) is only ever *read* — on startup an
/// existing plaintext secret is migrated to the encrypted form and the
/// plaintext KV entry is cleared (see `load_or_init`); nothing ever writes
/// plaintext again. The pending (not-yet-verified) enrolment secret is kept
/// only in memory so an abandoned enrolment never lands on disk.
const TOTP_SECRET_KV_KEY: &str = "edge_totp_secret";
const TOTP_SECRET_ENC_KV_KEY: &str = "edge_totp_secret_enc";
const TOTP_ENABLED_KV_KEY: &str = "edge_totp_enabled";
/// Domain-separation label for the TOTP wrapping key derived from the
/// device Ed25519 private key.
const TOTP_WRAP_LABEL: &str = "opensolarpi/totp-secret-wrap/v1";
/// Single-use TOTP recovery codes for the Edge admin (Phase 4 #22): JSON
/// list of [`RecoveryCodeRecord`]s. Only SHA-512 hashes are stored — the
/// raw codes are shown to the admin exactly once, when generated.
const TOTP_RECOVERY_CODES_KV_KEY: &str = "edge_totp_recovery_codes_json";
/// How many recovery codes a fresh set contains.
pub const RECOVERY_CODE_COUNT: usize = 10;
/// Paired phones from the first-boot QR claim flow (Phase 1 #5): JSON list
/// of [`PairedDevice`] records. Only SHA-512 hashes of the device tokens
/// are stored — the token itself is shown once, to the phone that claimed.
const PAIRED_DEVICES_KV_KEY: &str = "edge_paired_devices_json";
/// Google account owner (Dec 14 2026 direction): the owner's Gmail address
/// is the username. Online sign-in is Google OIDC; the existing Argon2id
/// admin-password hash becomes the *local fallback password* for offline
/// sign-in with that same Gmail address. Only the email + Google `sub`
/// are stored — never a Google password or refresh token.
const OWNER_EMAIL_KV_KEY: &str = "edge_owner_email";
const OWNER_GOOGLE_SUB_KV_KEY: &str = "edge_owner_google_sub";
/// GUI-saved Google OIDC client config (Settings → Security): one JSON KV
/// value holding client id, redirect URIs, optional allowed email, and the
/// client secret **encrypted** (AES-256-GCM under the same independent
/// wrap key as the TOTP secret — see [`encrypt_secret_at_rest`]). The
/// plaintext secret is never returned to a client, logged, or committed.
/// A saved config takes precedence; the `OPENSOLAR_GOOGLE_*` env vars are
/// the fallback when nothing is saved (deleting the saved config reverts
/// to them).
const GOOGLE_CONFIG_KV_KEY: &str = "edge_google_config_json";
/// The one callback path every redirect URI must end with.
pub const GOOGLE_CALLBACK_PATH: &str = "/api/v1/auth/google/callback";
/// RFC 6265bis `__Host-` cookie prefix requires `Secure`, `Path=/`, and no `Domain`.
/// TLS termination is expected at a reverse proxy (e.g., Caddy/nginx) in front of `:8080`.
pub const SESSION_COOKIE_NAME: &str = "__Host-osp_session";
/// Edge session token TTL: 1 hour (paired with `POST /api/v1/auth/refresh`).
pub const SESSION_TTL_SECS: i64 = 3600;
/// Bootstrap-token rotation interval while the device is UNCLAIMED:
/// on startup, a token older than this is rotated (fresh token file +
/// timestamp) so a stale leaked copy dies — but expiry must never
/// brick setup, so while no owner exists the bootstrap path and the
/// token-free local setup stay available indefinitely (the claim
/// code/QR already rotates every 10 minutes; the panel is the root
/// of trust). Once an owner exists the token retires immediately,
/// unless explicitly pinned via `OPENSOLAR_ADMIN_TOKEN`.
const BOOTSTRAP_TOKEN_TTL_SECS: i64 = 24 * 3600;
const RATE_LIMIT_FREE_ATTEMPTS: u32 = 5;
const RATE_LIMIT_MAX_BACKOFF_SECS: u64 = 900;
/// Hard cap on rate-limiter buckets (Phase 0.1, audit 1.9): distinct
/// client IPs must not grow the map without bound. Eviction prefers
/// expired, then oldest-unlocked buckets, so an actively locked-out
/// global key (`edge:admin`, `edge:device-token`, …) is evicted last.
const RATE_LIMIT_MAX_BUCKETS: usize = 4096;
/// A bucket idle this long (and not locked) is forgotten: stale failure
/// counts must not lock the owner out months later.
const RATE_LIMIT_BUCKET_TTL: StdDuration = StdDuration::from_secs(3600);
/// Cap/TTL for in-flight Google OAuth flows (Phase 0.1, audit 1.9).
/// Single-owner daemon: a handful of concurrent flows is plenty; the
/// public start endpoint must not be a memory-flood vector.
const GOOGLE_PENDING_MAX: usize = 32;
const GOOGLE_PENDING_TTL_SECS: i64 = 600;
/// Google sign-in starts allowed per IP (and globally) per minute.
const GOOGLE_START_MAX_PER_MIN: u32 = 10;
/// Cap on cached `tailscale whois` verdicts (5-minute TTL per entry).
const WHOIS_CACHE_MAX: usize = 256;
const WHOIS_CACHE_TTL: StdDuration = StdDuration::from_secs(300);
/// Paired-device `last_seen_at` persistence debounce: at most one
/// background write per hour (legacy-credential upgrade excepted).
const PAIRED_PERSIST_INTERVAL_SECS: i64 = 3600;
const PAIRED_PERSIST_RETRY_SECS: i64 = 60;

/// The one truthiness rule for `OPENSOLAR_DISABLE_AUTH` (Phase 0.1,
/// audit 1.4). Auth gating and the non-loopback bind guard MUST agree:
/// previously auth accepted `true`/`yes`/`on` while the bind guard only
/// recognised `1`, so `OPENSOLAR_DISABLE_AUTH=true` on `0.0.0.0` served
/// the whole API unauthenticated.
pub(crate) fn auth_disabled_value(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Shared `OPENSOLAR_DISABLE_AUTH` check — the only place the env var
/// is read, so every caller sees the same verdict.
pub(crate) fn auth_disabled_from_env() -> bool {
    std::env::var("OPENSOLAR_DISABLE_AUTH")
        .map(|v| auth_disabled_value(&v))
        .unwrap_or(false)
}

/// True when `bind` (`host:port`, as passed to `TcpListener::bind`) is
/// loopback-only: a loopback IP (127.0.0.0/8, ::1, IPv4-mapped forms)
/// or `localhost`. Anything unparseable is NOT loopback (fail closed).
pub(crate) fn bind_is_loopback(bind: &str) -> bool {
    let bind = bind.trim();
    if let Ok(addr) = bind.parse::<SocketAddr>() {
        return ip_is_loopback(addr.ip());
    }
    // host:port with a hostname (SocketAddr parse rejects those).
    let host = match bind.rsplit_once(':') {
        Some((host, _port)) => host.trim().trim_start_matches('[').trim_end_matches(']'),
        None => bind,
    };
    if host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    host.parse::<IpAddr>().map(ip_is_loopback).unwrap_or(false)
}

fn ip_is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback())
                    .unwrap_or(false)
        }
    }
}

/// The bind guard: auth disabled + non-loopback bind is refused, for
/// every truthy spelling of the env var.
pub(crate) fn auth_disabled_bind_refused(bind: &str, auth_disabled: bool) -> bool {
    auth_disabled && !bind_is_loopback(bind)
}

#[derive(Debug)]
struct RateBucket {
    failures: u32,
    locked_until: Option<Instant>,
    updated_at: Instant,
    /// Fixed-window attempt counter (Google sign-in start limit).
    attempts: u32,
    attempts_window_start: Option<Instant>,
}

impl RateBucket {
    fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            locked_until: None,
            updated_at: now,
            attempts: 0,
            attempts_window_start: None,
        }
    }

    fn is_locked(&self, now: Instant) -> bool {
        self.locked_until.map(|until| until > now).unwrap_or(false)
    }

    fn is_expired(&self, now: Instant) -> bool {
        !self.is_locked(now) && now.duration_since(self.updated_at) >= RATE_LIMIT_BUCKET_TTL
    }
}

/// Per-IP and per-account exponential backoff lockout tracker.
/// Buckets are capped (`RATE_LIMIT_MAX_BUCKETS`) and expire after
/// `RATE_LIMIT_BUCKET_TTL` idle — a flood of distinct client IPs can
/// neither grow memory without bound nor evict an active lockout.
#[derive(Debug, Default)]
pub struct AuthRateLimiter {
    buckets: Mutex<HashMap<String, RateBucket>>,
}

impl AuthRateLimiter {
    /// Makes room for `keys` in a full map, evicting in batches (down
    /// to `RATE_LIMIT_MAX_BUCKETS - 256`) so a flood cannot force a
    /// full scan per request. Eviction order: expired buckets first,
    /// then oldest unlocked, locked buckets only as a last resort.
    /// Keys in the current call are never evicted.
    fn ensure_capacity(map: &mut HashMap<String, RateBucket>, keys: &[&str], now: Instant) {
        let new_keys = keys.iter().filter(|k| !map.contains_key(**k)).count();
        if map.len() + new_keys <= RATE_LIMIT_MAX_BUCKETS {
            return;
        }
        let target = RATE_LIMIT_MAX_BUCKETS - 256;
        let evict_count = (map.len() + new_keys).saturating_sub(target);
        let mut candidates: Vec<(u8, Instant, String)> = map
            .iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .map(|(k, b)| {
                let priority = if b.is_expired(now) {
                    0
                } else if b.is_locked(now) {
                    2
                } else {
                    1
                };
                (priority, b.updated_at, k.clone())
            })
            .collect();
        candidates.sort();
        for (_, _, k) in candidates.into_iter().take(evict_count) {
            map.remove(&k);
        }
    }

    /// Returns `Ok(())` if the keys are allowed, or `Err(retry_after_secs)` if locked out.
    pub fn check(&self, keys: &[&str]) -> std::result::Result<(), u64> {
        let now = Instant::now();
        let map = self.buckets.lock().unwrap();
        let mut max_wait = 0u64;
        for k in keys {
            if let Some(b) = map.get(*k) {
                if let Some(until) = b.locked_until {
                    if until > now {
                        let rem = until.duration_since(now).as_secs().max(1);
                        max_wait = max_wait.max(rem);
                    }
                }
            }
        }
        if max_wait > 0 {
            Err(max_wait)
        } else {
            Ok(())
        }
    }

    /// Records a failed attempt across all keys and applies exponential backoff after 5 failures.
    pub fn record_failure(&self, keys: &[&str]) -> u32 {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap();
        Self::ensure_capacity(&mut map, keys, now);
        let mut worst = 0u32;
        for k in keys {
            let entry = map
                .entry((*k).to_string())
                .or_insert_with(|| RateBucket::new(now));
            if entry.is_expired(now) {
                // Idle past the TTL: stale failures no longer count.
                entry.failures = 0;
                entry.locked_until = None;
            }
            entry.failures = entry.failures.saturating_add(1);
            entry.updated_at = now;
            if entry.failures >= RATE_LIMIT_FREE_ATTEMPTS {
                let exp = (entry.failures - RATE_LIMIT_FREE_ATTEMPTS).min(10);
                let delay_s = (5u64.saturating_mul(1u64 << exp)).min(RATE_LIMIT_MAX_BACKOFF_SECS);
                entry.locked_until = Some(now + StdDuration::from_secs(delay_s));
            }
            worst = worst.max(entry.failures);
        }
        worst
    }

    pub fn record_success(&self, keys: &[&str]) {
        let mut map = self.buckets.lock().unwrap();
        for k in keys {
            map.remove(*k);
        }
    }

    /// Fixed-window attempt limit (not a failure lockout): at most
    /// `max` attempts per `window` across each key. Returns
    /// `Err(retry_after_secs)` without counting the attempt when any
    /// key is already at the limit.
    pub fn check_attempt(
        &self,
        keys: &[&str],
        max: u32,
        window: StdDuration,
    ) -> std::result::Result<(), u64> {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap();
        Self::ensure_capacity(&mut map, keys, now);
        for k in keys {
            if let Some(b) = map.get(*k) {
                if let Some(start) = b.attempts_window_start {
                    let elapsed = now.duration_since(start);
                    if elapsed < window && b.attempts >= max {
                        return Err((window - elapsed).as_secs().max(1));
                    }
                }
            }
        }
        for k in keys {
            let entry = map
                .entry((*k).to_string())
                .or_insert_with(|| RateBucket::new(now));
            let window_live = entry
                .attempts_window_start
                .map(|start| now.duration_since(start) < window)
                .unwrap_or(false);
            if !window_live {
                entry.attempts = 0;
                entry.attempts_window_start = Some(now);
            }
            entry.attempts = entry.attempts.saturating_add(1);
            entry.updated_at = now;
        }
        Ok(())
    }

    #[cfg(test)]
    fn bucket_count(&self) -> usize {
        self.buckets.lock().unwrap().len()
    }
}

fn parse_trusted_proxies(env_name: &str) -> Vec<IpAddr> {
    std::env::var(env_name)
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .collect()
}

/// Resolves the rate-limiting client IP.
/// `X-Forwarded-For` and `X-Real-IP` are ONLY trusted when the direct TCP peer IP is in
/// `trusted_proxies` (configured via `OPENSOLAR_TRUSTED_PROXIES`). Otherwise the direct peer
/// address is used so attackers cannot spoof forwarded headers to bypass rate limits or lock out victims.
pub(crate) fn resolve_client_ip(
    peer: SocketAddr,
    headers: &HeaderMap,
    trusted_proxies: &[IpAddr],
) -> String {
    let peer_ip = peer.ip();
    if trusted_proxies.contains(&peer_ip) {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            // Walk right-to-left skipping trusted proxy hops to pick the client IP appended by our proxy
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

/// True for loopback (127.0.0.0/8, ::1), RFC1918 private (10/8,
/// 172.16/12, 192.168/16) and link-local (169.254/16, fe80::/10)
/// addresses — i.e. "this machine or the local network", never the
/// public internet. Used to gate token-free first-boot setup.
pub(crate) fn is_loopback_or_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// Local Edge API authentication manager.
///
/// Enforces:
/// - Short-lived (1h) HMAC-SHA256 session tokens with unique `jti`, epoch rotation on password
///   change, and SQLite-persisted `jti` revocation on logout/refresh (survives restart).
/// - `__Host-osp_session` cookies with `HttpOnly; Secure; SameSite=Strict`.
/// - Bootstrap admin token (`<data_dir>/keys/admin.token`, mode `0600`) that rotates
///   every 24h while unclaimed (on startup) and retires automatically once an owner
///   exists (unless `OPENSOLAR_ADMIN_TOKEN` is explicitly pinned). While unclaimed it
///   never expires into a brick: setup stays reachable until first claim.
/// - GUI-only first-boot setup: while no admin password exists, `POST /api/v1/auth/setup`
///   also accepts a password with no token at all — but ONLY from a loopback or private
///   (RFC1918 / link-local) client IP, for as long as the device stays unclaimed
///   (no 24h trap). This is what lets a user open the UI, set a password, and
///   be done, with no terminal and no copied keys. Set `OPENSOLAR_ALLOW_LAN_SETUP=0` to
///   disable it and require the bootstrap token always. Behind a reverse proxy the real
///   client IP comes from `X-Forwarded-For` only when the proxy is listed in
///   `OPENSOLAR_TRUSTED_PROXIES`; otherwise the proxy's own (loopback) address is what
///   is checked, so the LAN check is only as strong as the proxy's own reachability.
/// - Device-bound long-lived tokens for phones paired by the first-boot QR
///   claim flow (Phase 1 #5): random `osp_dev_v1.sha-512.…` tokens, stored SHA-512
///   hashed in SQLite, revocable per device in Settings. They authenticate
///   as the owner the same way a session token does.
/// - Per-IP + per-account exponential backoff rate-limiting on login and setup (ignoring
///   untrusted `X-Forwarded-For` headers).
pub struct EdgeAuthManager {
    bootstrap_token: String,
    bootstrap_pinned_by_env: bool,
    allow_lan_setup: bool,
    /// Kiel's direction (Dec 14 2026): password/auth gating can be turned
    /// off entirely with `OPENSOLAR_DISABLE_AUTH=1` — simpler for now,
    /// re-enable later by unsetting it. Default off (auth enforced);
    /// the whole credential code path stays intact behind this flag.
    auth_disabled: bool,
    session_secret: Vec<u8>,
    token_file_path: PathBuf,
    password_hash: RwLock<Option<String>>,
    token_epoch: AtomicU64,
    revoked_jtis: Mutex<HashMap<String, i64>>,
    trusted_proxies: Vec<IpAddr>,
    pub(crate) rate_limiter: AuthRateLimiter,
    /// Active TOTP secret (None until enrolment is verified) and flag.
    totp_secret: RwLock<Option<String>>,
    totp_enabled: RwLock<bool>,
    /// Enrolment secret generated by `totp/setup` but not yet verified.
    /// In-memory only; a restart abandons the enrolment (start again).
    totp_pending_secret: RwLock<Option<String>>,
    /// Highest 30-second TOTP time step already consumed, preventing code replay
    /// within the ±1 step (90s) acceptance window.
    last_totp_step: Mutex<Option<u64>>,
    /// Wrapping key for the TOTP secret at rest, derived from the device
    /// Ed25519 private key (see `DeviceIdentity::derive_wrapping_key`).
    /// Held in memory only; never persisted.
    /// AES-256 key for the TOTP secret at rest, from the independent
    /// random `<data_dir>/keys/wrap.key` secret (see load_or_init for why
    /// it is no longer derived from the Ed25519 identity key).
    totp_wrap_key: [u8; 32],
    /// Tailnet owner login (`OPENSOLAR_TAILNET_OWNER_LOGIN`): when set,
    /// requests from a tailnet peer that `tailscale whois` resolves to
    /// this login authenticate as the owner. Unset = tailnet identity is
    /// never trusted on its own (any tailnet member could otherwise
    /// administer the device).
    tailnet_owner_login: Option<String>,
    /// Cache of whois verdicts per tailnet IP (5 minutes).
    tailnet_whois_cache: Mutex<HashMap<IpAddr, (Instant, bool)>>,
    /// Single-use recovery codes (Phase 4 #22): hashes only, kept in
    /// memory so login can check them without storage access.
    recovery_codes: RwLock<Vec<RecoveryCodeRecord>>,
    /// Paired phones (Phase 1 #5): device-bound long-lived tokens minted by
    /// the claim handshake, stored hashed, revocable in Settings. Loaded
    /// from SQLite at startup and kept in memory so the sync session
    /// verifier can check them without storage access.
    ///
    /// ArcSwap-style snapshot (Phase 0.1, audit 1.2): verification clones
    /// the `Arc` under a brief mutex and checks lock-free — it can never
    /// fail closed because a writer holds a lock, which previously
    /// turned a parallel paired-device burst into 401s and then a
    /// rate-limiter lockout of the owner. Writers swap in a whole new
    /// snapshot; no lock is ever held across storage I/O on the verify
    /// path.
    paired_devices: Mutex<Arc<Vec<PairedDeviceEntry>>>,
    /// Serializes paired-device snapshot swaps with their persistence
    /// (mint / revoke / debounced last-seen write) so the stored JSON
    /// can never regress behind the in-memory snapshot.
    paired_persist_lock: tokio::sync::Mutex<()>,
    /// A debounced last-seen/upgrade persistence task is in flight.
    paired_persist_pending: AtomicBool,
    /// Unix time of the last paired-device persistence attempt/success,
    /// for the hourly debounce (see `note_device_token_use`).
    paired_last_persist_ts: AtomicI64,
    /// Google owner account, once the first Google sign-in creates it.
    owner_account: RwLock<Option<OwnerAccount>>,
    /// Effective Google OIDC client config (None = Google sign-in off):
    /// the GUI-saved config when present, else the env fallback. Behind a
    /// lock so Settings can save/clear it without a daemon restart.
    google: RwLock<Option<GoogleConfig>>,
    /// Env-provided Google config, kept so clearing the GUI-saved config
    /// reverts to it live.
    google_env: Option<GoogleConfig>,
    /// In-flight OAuth flows: state -> (nonce, PKCE verifier, the redirect
    /// URI chosen for this flow, expiry). The callback must present the
    /// same redirect URI to Google's token endpoint, so it is pinned here.
    google_pending: Mutex<HashMap<String, (String, String, String, i64)>>,
}

/// The single owner account created by the first Google sign-in.
#[derive(Debug, Clone)]
pub struct OwnerAccount {
    pub email: String,
    pub google_sub: String,
}

/// Where the effective Google config came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GoogleConfigSource {
    /// Saved in Settings → Security, stored on device (secret encrypted).
    Stored,
    /// `OPENSOLAR_GOOGLE_*` environment variables (fallback).
    Env,
}

/// Google OIDC client configuration. Entered in Settings → Security
/// (stored on device, secret encrypted at rest) or via the
/// `OPENSOLAR_GOOGLE_*` env vars as a fallback — the secret is never
/// committed, invented, returned to a client, or logged; the owner
/// creates the client in Google Cloud Console (see docs/auth.md).
/// Multiple redirect URIs are supported (tailnet hostname, localhost,
/// LAN): the flow picks the one matching the address the user opened
/// the UI at, and every URI must also be registered in Google Cloud.
#[derive(Debug, Clone)]
pub struct GoogleConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uris: Vec<String>,
    /// Optional allowlist: when set, only this Gmail may claim/sign in.
    pub allowed_email: Option<String>,
    pub source: GoogleConfigSource,
}

/// On-disk form of the GUI-saved config. The secret rides inside as an
/// AES-256-GCM envelope so config + secret persist in one KV write.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredGoogleConfig {
    client_id: String,
    client_secret_enc: String,
    redirect_uris: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allowed_email: Option<String>,
}

/// Public view of the Google config for Settings. Never carries the
/// client secret — only whether one is set.
#[derive(Debug, Clone, Serialize)]
pub struct GoogleConfigInfo {
    pub configured: bool,
    /// "stored" (Settings) or "env" (fallback); null when unconfigured.
    pub source: Option<GoogleConfigSource>,
    pub client_id: Option<String>,
    pub redirect_uris: Vec<String>,
    pub allowed_email: Option<String>,
    pub client_secret_configured: bool,
    /// True when `OPENSOLAR_GOOGLE_*` env vars also provide a config
    /// (the fallback a deleted saved config reverts to).
    pub env_configured: bool,
}

/// Split a redirect-URI list from env or the Settings textarea: entries
/// separated by commas, semicolons, or newlines; trimmed, de-duplicated,
/// order preserved.
fn parse_redirect_uri_list(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split([',', ';', '\n', '\r']) {
        let uri = part.trim().to_string();
        if !uri.is_empty() && !out.contains(&uri) {
            out.push(uri);
        }
    }
    out
}

/// Parsed pieces of a redirect URI / origin we care about.
struct UriParts {
    scheme: String,
    /// Lowercased host, brackets kept for IPv6.
    host: String,
    /// Explicit port, if any.
    port: Option<u16>,
    path: String,
}

impl UriParts {
    /// `scheme://host[:port]` with default ports dropped, for matching.
    fn origin(&self) -> String {
        match self.port {
            Some(port)
                if !(self.scheme == "https" && port == 443)
                    && !(self.scheme == "http" && port == 80) =>
            {
                format!("{}://{}:{}", self.scheme, self.host, port)
            }
            _ => format!("{}://{}", self.scheme, self.host),
        }
    }

    /// `host[:port]` with default ports dropped, for matching when the
    /// scheme differs (TLS-terminating proxy in front of the daemon).
    fn hostport(&self) -> String {
        match self.port {
            Some(port)
                if !(self.scheme == "https" && port == 443)
                    && !(self.scheme == "http" && port == 80) =>
            {
                format!("{}:{}", self.host, port)
            }
            _ => self.host.clone(),
        }
    }
}

/// Minimal absolute-URI parse (no new dependency): scheme, host, port,
/// path. Rejects userinfo, fragments, and whitespace — none belong in a
/// redirect URI.
fn parse_uri_parts(uri: &str) -> Option<UriParts> {
    let uri = uri.trim();
    if uri.is_empty() || uri.chars().any(|c| c.is_whitespace() || c == '#') {
        return None;
    }
    let (scheme, rest) = uri.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(rest6) = authority.strip_prefix('[') {
        let (h, tail) = rest6.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(p.parse::<u16>().ok()?),
            None if tail.is_empty() => None,
            None => return None,
        };
        (format!("[{}]", h.to_ascii_lowercase()), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_ascii_lowercase(), Some(p.parse::<u16>().ok()?))
    } else {
        (authority.to_ascii_lowercase(), None)
    };
    if host.is_empty() {
        return None;
    }
    // Path may carry a query in an Origin/Referer; a redirect URI's may not.
    let path = path.split('?').next().unwrap_or("").to_string();
    Some(UriParts {
        scheme,
        host,
        port,
        path,
    })
}

/// True when plain HTTP is acceptable for this host: loopback, private /
/// link-local LAN addresses, mDNS `.local`, tailnet `.ts.net`, or a bare
/// LAN hostname. Google itself only accepts http for localhost, but the
/// daemon does not second-guess an explicitly configured LAN/tailnet
/// entry — Google's console is the authority there.
fn http_host_allowed(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare == "localhost" || bare.ends_with(".local") || bare.ends_with(".ts.net") {
        return true;
    }
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return is_loopback_or_private_ip(ip);
    }
    !bare.contains('.')
}

/// Validate one GUI-entered redirect URI. Env values are not run through
/// this (backward compatibility); only Settings input is.
fn validate_redirect_uri(uri: &str) -> Result<String> {
    let uri = uri.trim().to_string();
    let parts = parse_uri_parts(&uri)
        .ok_or_else(|| anyhow!("Redirect URI {uri:?} is not a valid http(s) URL"))?;
    if parts.path != GOOGLE_CALLBACK_PATH {
        return Err(anyhow!(
            "Redirect URI must end with {GOOGLE_CALLBACK_PATH} (got {uri:?})"
        ));
    }
    if parts.scheme == "http" && !http_host_allowed(&parts.host) {
        return Err(anyhow!(
            "Plain-http redirect URIs are only accepted for localhost, LAN, .local or tailnet hosts (got {uri:?}) — use https"
        ));
    }
    Ok(uri)
}

/// Validate Settings input into the fields to persist (secret handled by
/// the caller, which knows whether an existing one is being kept).
fn validate_google_config_input(
    client_id: &str,
    redirect_uris: &[String],
    allowed_email: Option<&str>,
) -> Result<(String, Vec<String>, Option<String>)> {
    let client_id = client_id.trim().to_string();
    if client_id.is_empty() || client_id.len() > 512 || client_id.chars().any(char::is_whitespace) {
        return Err(anyhow!("Google client ID is required (no spaces)"));
    }
    if redirect_uris.is_empty() || redirect_uris.len() > 10 {
        return Err(anyhow!(
            "Enter between 1 and 10 redirect URIs (one per line)"
        ));
    }
    let mut uris: Vec<String> = Vec::new();
    for uri in redirect_uris {
        let uri = validate_redirect_uri(uri)?;
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    let allowed_email = match allowed_email.map(str::trim).filter(|e| !e.is_empty()) {
        Some(email) => {
            let email = email.to_ascii_lowercase();
            if !email.contains('@') || email.chars().any(char::is_whitespace) {
                return Err(anyhow!("Allowed email {email:?} is not an email address"));
            }
            Some(email)
        }
        None => None,
    };
    Ok((client_id, uris, allowed_email))
}

impl GoogleConfig {
    fn from_env() -> Option<Self> {
        let get = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self::from_env_values(
            get("OPENSOLAR_GOOGLE_CLIENT_ID"),
            get("OPENSOLAR_GOOGLE_CLIENT_SECRET"),
            get("OPENSOLAR_GOOGLE_REDIRECT_URI"),
            get("OPENSOLAR_GOOGLE_REDIRECT_URIS"),
            get("OPENSOLAR_GOOGLE_ALLOWED_EMAIL"),
        )
    }

    /// Env parsing, split out for tests. `OPENSOLAR_GOOGLE_REDIRECT_URIS`
    /// (comma/semicolon/newline separated) is the multi-URI form; the
    /// original single `OPENSOLAR_GOOGLE_REDIRECT_URI` still works and is
    /// merged in when both are set.
    fn from_env_values(
        client_id: Option<String>,
        client_secret: Option<String>,
        redirect_uri: Option<String>,
        redirect_uris: Option<String>,
        allowed_email: Option<String>,
    ) -> Option<Self> {
        let mut uris = redirect_uris
            .as_deref()
            .map(parse_redirect_uri_list)
            .unwrap_or_default();
        if let Some(single) = redirect_uri.as_deref() {
            for uri in parse_redirect_uri_list(single) {
                if !uris.contains(&uri) {
                    uris.push(uri);
                }
            }
        }
        match (client_id, client_secret) {
            (Some(client_id), Some(client_secret)) if !uris.is_empty() => Some(Self {
                client_id,
                client_secret,
                redirect_uris: uris,
                allowed_email: allowed_email.map(|e| e.to_ascii_lowercase()),
                source: GoogleConfigSource::Env,
            }),
            (None, None) if uris.is_empty() => None,
            _ => {
                tracing::warn!(
                    "Google sign-in partially configured in env: set OPENSOLAR_GOOGLE_CLIENT_ID, OPENSOLAR_GOOGLE_CLIENT_SECRET and OPENSOLAR_GOOGLE_REDIRECT_URI (or OPENSOLAR_GOOGLE_REDIRECT_URIS) together — env Google sign-in stays off"
                );
                None
            }
        }
    }

    /// Load the GUI-saved config, decrypting the secret. A malformed or
    /// undecryptable entry is logged (never the secret) and ignored, so
    /// the env fallback still applies.
    fn load_stored(storage: &Storage, wrap_key: &[u8; 32]) -> Option<Self> {
        let raw = storage.load_kv(GOOGLE_CONFIG_KV_KEY).ok()??;
        if raw.trim().is_empty() {
            return None;
        }
        let stored: StoredGoogleConfig = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Stored Google sign-in config is unreadable, ignoring it: {e}");
                return None;
            }
        };
        let client_secret = match decrypt_secret_at_rest(wrap_key, &stored.client_secret_enc) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(
                    "Stored Google client secret failed to decrypt, ignoring saved config: {e}"
                );
                return None;
            }
        };
        if stored.client_id.trim().is_empty() || stored.redirect_uris.is_empty() {
            tracing::warn!("Stored Google sign-in config is incomplete, ignoring it");
            return None;
        }
        Some(Self {
            client_id: stored.client_id,
            client_secret,
            redirect_uris: stored.redirect_uris,
            allowed_email: stored.allowed_email,
            source: GoogleConfigSource::Stored,
        })
    }

    fn info(&self, env_configured: bool) -> GoogleConfigInfo {
        GoogleConfigInfo {
            configured: true,
            source: Some(self.source),
            client_id: Some(self.client_id.clone()),
            redirect_uris: self.redirect_uris.clone(),
            allowed_email: self.allowed_email.clone(),
            client_secret_configured: !self.client_secret.is_empty(),
            env_configured,
        }
    }

    /// Pick the redirect URI for a flow starting from this request: the
    /// configured URI whose origin matches the request's Origin/Referer,
    /// else one whose host:port matches the Host (or X-Forwarded-Host)
    /// header — the TLS-terminating-proxy case, where the scheme the
    /// daemon sees differs from the browser's. Header values only ever
    /// *select among* the configured list, never introduce a new URI, so
    /// spoofing them cannot redirect a code anywhere unconfigured. With
    /// a single configured URI it is used unconditionally (the original
    /// behaviour); with several and no match, `None` — the caller errors
    /// clearly instead of sending the user to a Google mismatch page.
    fn select_redirect_uri(&self, headers: &HeaderMap) -> Option<String> {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        // Candidate origins from Origin, then Referer.
        let mut origins: Vec<String> = Vec::new();
        for raw in [header("origin"), header("referer")].into_iter().flatten() {
            if let Some(parts) = parse_uri_parts(&raw) {
                origins.push(parts.origin());
            }
        }
        // Candidate host:ports from Host / X-Forwarded-Host, combined
        // with X-Forwarded-Proto when present for an origin candidate.
        let mut hostports: Vec<String> = Vec::new();
        for raw in [header("host"), header("x-forwarded-host")]
            .into_iter()
            .flatten()
        {
            // X-Forwarded-Host may be a comma list; the first is the client-facing one.
            let host = raw.split(',').next().unwrap_or("").trim();
            if let Some(parts) = parse_uri_parts(&format!("https://{host}")) {
                hostports.push(parts.hostport());
                if let Some(proto) = header("x-forwarded-proto") {
                    let proto = proto
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if proto == "http" || proto == "https" {
                        if let Some(p) = parse_uri_parts(&format!("{proto}://{host}")) {
                            origins.push(p.origin());
                        }
                    }
                }
            }
        }
        let parsed: Vec<(&String, UriParts)> = self
            .redirect_uris
            .iter()
            .filter_map(|uri| parse_uri_parts(uri).map(|p| (uri, p)))
            .collect();
        for origin in &origins {
            if let Some((uri, _)) = parsed.iter().find(|(_, p)| &p.origin() == origin) {
                return Some((*uri).clone());
            }
        }
        for hostport in &hostports {
            if let Some((uri, _)) = parsed.iter().find(|(_, p)| &p.hostport() == hostport) {
                return Some((*uri).clone());
            }
        }
        if self.redirect_uris.len() == 1 {
            return self.redirect_uris.first().cloned();
        }
        None
    }
}

/// One phone paired by the first-boot claim flow (Phase 1 #5).
///
/// The phone holds the raw token (`osp_dev_<64 hex chars>`) in secure
/// storage; the daemon stores only its SHA-512 hash, so a database leak
/// does not hand out the credential. The token authenticates as the owner
/// (same rights as an admin session) until revoked in Settings or the
/// admin password rotates the epoch. Full WebAuthn passkeys are a
/// follow-up — the relay already has Passkey auth, but porting its server
/// flow to the Edge is a larger piece than this token path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_public_key: Option<String>,
    /// Hash of the raw device token, hex. SHA-512 for v1 credentials;
    /// legacy Phase 1 records hold SHA-256 until upgraded on first use.
    pub token_hash: String,
    /// Credential format version (0 = legacy Phase 1, 1 = current).
    #[serde(default)]
    pub credential_version: u32,
    /// Hash algorithm identifier for `token_hash` (crypto agility).
    #[serde(default = "default_legacy_hash_alg")]
    pub hash_alg: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}

fn default_legacy_hash_alg() -> String {
    "sha-256".to_string()
}

/// Public view of a paired device (no token hash) for Settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDeviceInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_public_key: Option<String>,
    pub credential_version: u32,
    pub hash_alg: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}

/// Runtime paired-device record: the persisted form plus an atomic
/// `last_seen_at`, so noting a token use never needs a write lock
/// (Phase 0.1, audit 1.2). The atomic is authoritative in memory;
/// `record.last_used_at` is the last persisted value.
struct PairedDeviceEntry {
    record: PairedDevice,
    last_seen: AtomicI64,
}

impl PairedDeviceEntry {
    fn new(record: PairedDevice) -> Self {
        let last_seen = AtomicI64::new(record.last_used_at.unwrap_or(0));
        Self { record, last_seen }
    }

    fn clone_entry(&self) -> Self {
        Self {
            record: self.record.clone(),
            last_seen: AtomicI64::new(self.last_seen.load(Ordering::Relaxed)),
        }
    }

    fn last_seen_at(&self) -> Option<i64> {
        let ts = self.last_seen.load(Ordering::Relaxed);
        (ts > 0).then_some(ts)
    }

    fn info(&self) -> PairedDeviceInfo {
        let mut info = self.record.info();
        info.last_used_at = self.last_seen_at();
        info
    }

    /// The form written to SQLite, with the atomic last-seen folded in.
    fn persisted(&self) -> PairedDevice {
        let mut record = self.record.clone();
        record.last_used_at = self.last_seen_at();
        record
    }
}

impl PairedDevice {
    pub fn info(&self) -> PairedDeviceInfo {
        PairedDeviceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            device_public_key: self.device_public_key.clone(),
            credential_version: self.credential_version,
            hash_alg: self.hash_alg.clone(),
            created_at: self.created_at,
            last_used_at: self.last_used_at,
        }
    }
}

/// SHA-512 hex of a v1 device token (CNSA 2.0 hashing).
fn hash_device_token(token: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha512::new();
    hasher.update(token.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// SHA-256 hex, only for verifying legacy Phase 1 device tokens and
/// recovery codes minted before the CNSA 2.0 upgrade.
fn hash_legacy_sha256(value: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn is_device_token(token: &str) -> bool {
    token.starts_with(DEVICE_TOKEN_PREFIX_V1) || token.starts_with(DEVICE_TOKEN_PREFIX_LEGACY)
}

/// Whether `device`'s stored hash matches the presented token. A legacy
/// presentation matches either its original SHA-256 record or the
/// upgraded SHA-512 record (rehash of the same presented string), so a
/// phone paired before the CNSA upgrade keeps working with the token it
/// already holds. A v1 presentation only ever matches a SHA-512 record.
fn device_token_matches(device: &PairedDevice, token: &str) -> bool {
    if is_legacy_device_token(token) {
        (device.hash_alg == "sha-256"
            && constant_time_str_eq(&device.token_hash, &hash_legacy_sha256(token)))
            || (device.hash_alg == CNSA_HASH_ALG
                && constant_time_str_eq(&device.token_hash, &hash_device_token(token)))
    } else {
        device.hash_alg == CNSA_HASH_ALG
            && constant_time_str_eq(&device.token_hash, &hash_device_token(token))
    }
}

fn is_legacy_device_token(token: &str) -> bool {
    token.starts_with(DEVICE_TOKEN_PREFIX_LEGACY) && !token.starts_with(DEVICE_TOKEN_PREFIX_V1)
}

/// One single-use TOTP recovery code (Phase 4 #22).
///
/// The raw code (`XXXX-XXXX-XXXX`, 12 Crockford-alphabet chars) is shown
/// to the admin exactly once, when the set is generated; only its SHA-256
/// hash is persisted, so a database leak does not hand out the codes. The
/// `suffix` (last 4 chars) is stored alongside so Settings can tell codes
/// apart without revealing enough to guess one (4 chars of a 12-char code
/// from a 32-char alphabet leaves 40 bits of entropy).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecoveryCodeRecord {
    id: String,
    /// Hash of the normalized code (dashes stripped, uppercased), hex.
    /// SHA-512 for current sets; legacy sets hold SHA-256 (see `hash_alg`).
    hash: String,
    #[serde(default = "default_legacy_hash_alg")]
    hash_alg: String,
    /// Last 4 chars of the raw code, for display only.
    suffix: String,
    created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used_at: Option<i64>,
}

/// Public view of a recovery code (no hash) for Settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryCodeInfo {
    pub id: String,
    pub suffix: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<i64>,
}

impl RecoveryCodeRecord {
    fn info(&self) -> RecoveryCodeInfo {
        RecoveryCodeInfo {
            id: self.id.clone(),
            suffix: self.suffix.clone(),
            created_at: self.created_at,
            used_at: self.used_at,
        }
    }
}

/// Normalizes a recovery code for comparison: strips dashes/spaces and
/// uppercases. Returns `None` when the result is not 12 Crockford-alphabet
/// characters.
fn normalize_recovery_code(code: &str) -> Option<String> {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let normalized: String = code
        .chars()
        .filter(|c| *c != '-' && *c != ' ')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if normalized.len() != 12 || !normalized.bytes().all(|b| ALPHABET.contains(&b)) {
        return None;
    }
    Some(normalized)
}

fn hash_recovery_code(normalized: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha512::new();
    hasher.update(normalized.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionPayload {
    sub: String,
    jti: String,
    epoch: u64,
    iat: i64,
    exp: i64,
}

impl EdgeAuthManager {
    pub fn load_or_init(data_dir: &Path, storage: &Storage) -> Result<Self> {
        let keys_dir = data_dir.join("keys");
        std::fs::create_dir_all(&keys_dir)
            .with_context(|| format!("Failed creating keys dir {}", keys_dir.display()))?;

        let env_token = std::env::var("OPENSOLAR_ADMIN_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bootstrap_pinned_by_env = env_token.is_some();

        let token_file_path = keys_dir.join("admin.token");
        let mut bootstrap_token =
            load_or_create_secret_file(&token_file_path, env_token.as_deref(), "osp_admin_")?;

        let now_ts = Utc::now().timestamp();
        let bootstrap_created_at_ts = match storage
            .load_kv(BOOTSTRAP_CREATED_AT_KV_KEY)?
            .and_then(|s| s.trim().parse::<i64>().ok())
        {
            Some(ts) => ts,
            None => {
                storage.save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &now_ts.to_string())?;
                now_ts
            }
        };

        let session_secret_path = keys_dir.join("session.secret");
        let session_secret_hex = load_or_create_secret_file(&session_secret_path, None, "")?;
        let session_secret = session_secret_hex.into_bytes();

        let initial_epoch = storage
            .load_kv(TOKEN_EPOCH_KV_KEY)?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1);

        let mut persisted_revoked: HashMap<String, i64> = storage
            .load_kv(REVOKED_JTIS_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        persisted_revoked.retain(|_, &mut exp| exp > now_ts);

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

        let trusted_proxies = parse_trusted_proxies("OPENSOLAR_TRUSTED_PROXIES");

        // TOTP second factor: the secret lives ENCRYPTED in the SQLite KV
        // (Phase 4 #22). The wrapping key is derived from the on-device
        // Ed25519 identity key — the same `<data_dir>/keys/device.key`
        // main.rs already loaded — so no new key file is introduced.
        let identity = DeviceIdentity::load_or_generate(&keys_dir.join("device.key"))?;
        let totp_legacy_wrap_key = identity.derive_wrapping_key(TOTP_WRAP_LABEL);
        // CNSA 2.0: the TOTP wrapping key is now an independent random
        // 256-bit secret (`keys/wrap.key`, mode 0600), NOT derived from
        // the Ed25519 identity key. The identity public key is published
        // in the onboarding QR, and a quantum adversary could recover the
        // Ed25519 private key from it (Shor) — and with it any key derived
        // from it. An independent symmetric secret has no such exposure.
        // The file content is run through SHA-512 (truncated to 256 bits)
        // so any pre-existing file content still yields a full-entropy key.
        let wrap_secret = load_or_create_secret_file(&keys_dir.join("wrap.key"), None, "")?;
        let totp_wrap_key: [u8; 32] = {
            use sha2::Digest;
            let digest = Sha512::digest(wrap_secret.as_bytes());
            digest[..32].try_into().expect("SHA-512 output is 64 bytes")
        };
        // Preferred source: the encrypted KV entry.
        let stored_enc = storage
            .load_kv(TOTP_SECRET_ENC_KV_KEY)?
            .filter(|s| !s.trim().is_empty());
        let mut totp_secret = stored_enc.as_deref().and_then(|enc| {
            match decrypt_totp_secret(&totp_wrap_key, &totp_legacy_wrap_key, enc) {
                Ok(secret) => Some(secret),
                Err(e) => {
                    tracing::warn!("Stored encrypted TOTP secret failed to decrypt: {e}");
                    None
                }
            }
        });
        // CNSA migration: a v1 (XChaCha20-Poly1305, Ed25519-derived key)
        // envelope that decrypted fine is re-wrapped as v2 (AES-256-GCM,
        // independent wrap key) so the legacy key stops mattering.
        if let (Some(enc), Some(secret)) = (&stored_enc, &totp_secret) {
            if enc.starts_with("v1.") {
                match encrypt_totp_secret(&totp_wrap_key, secret)
                    .and_then(|v2| storage.save_kv(TOTP_SECRET_ENC_KV_KEY, &v2))
                {
                    Ok(()) => {
                        tracing::info!("Migrated TOTP secret envelope v1 -> v2 (AES-256-GCM)")
                    }
                    Err(e) => tracing::warn!(
                        "Failed migrating TOTP secret envelope to v2, keeping v1: {e}"
                    ),
                }
            }
        }
        // Legacy migration: a plaintext secret written by an older build is
        // re-wrapped into the encrypted entry and the plaintext entry is
        // cleared — never lose a working TOTP setup over the migration.
        // The plaintext is only cleared AFTER the encrypted value has been
        // persisted successfully; if encryption fails we keep using the
        // plaintext in memory for this run and retry next startup.
        let legacy_secret = storage
            .load_kv(TOTP_SECRET_KV_KEY)?
            .filter(|s| !s.trim().is_empty());
        if totp_secret.is_none() {
            if let Some(plain) = legacy_secret {
                match encrypt_totp_secret(&totp_wrap_key, &plain) {
                    Ok(enc) => match storage.save_kv(TOTP_SECRET_ENC_KV_KEY, &enc) {
                        Ok(()) => {
                            if let Err(e) = storage.save_kv(TOTP_SECRET_KV_KEY, "") {
                                tracing::warn!(
                                    "Migrated TOTP secret to encrypted storage but failed clearing the legacy plaintext entry: {e}"
                                );
                            } else {
                                tracing::info!(
                                    "Migrated legacy plaintext TOTP secret to encrypted storage"
                                );
                            }
                            totp_secret = Some(plain);
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Failed persisting migrated encrypted TOTP secret, keeping plaintext in memory for this run: {e}"
                            );
                            totp_secret = Some(plain);
                        }
                    },
                    Err(e) => {
                        tracing::warn!(
                            "Failed encrypting legacy TOTP secret, keeping plaintext in memory for this run: {e}"
                        );
                        totp_secret = Some(plain);
                    }
                }
            }
        } else if legacy_secret.is_some() {
            // Encrypted value already wins; drop any stale plaintext copy.
            if let Err(e) = storage.save_kv(TOTP_SECRET_KV_KEY, "") {
                tracing::warn!("Failed clearing stale plaintext TOTP secret: {e}");
            }
        }
        let totp_enabled = storage
            .load_kv(TOTP_ENABLED_KV_KEY)?
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
            && totp_secret.is_some();
        if totp_enabled {
            tracing::info!("Edge API TOTP second factor is enabled for the admin");
        }

        // Single-use recovery codes (Phase 4 #22): hashes only.
        let recovery_codes: Vec<RecoveryCodeRecord> = storage
            .load_kv(TOTP_RECOVERY_CODES_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        // GUI-only first-boot setup from the local network (default on).
        // OPENSOLAR_ALLOW_LAN_SETUP=0 disables it: setup then always needs
        // the bootstrap token.
        // Shared with the non-loopback bind guard in main.rs — the two
        // must never disagree on what counts as truthy (audit 1.4).
        let auth_disabled = auth_disabled_from_env();
        if auth_disabled {
            tracing::warn!(
                "Edge API authentication DISABLED via OPENSOLAR_DISABLE_AUTH — anyone who can reach this daemon has full access"
            );
        }

        let allow_lan_setup = std::env::var("OPENSOLAR_ALLOW_LAN_SETUP")
            .map(|v| {
                !matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "0" | "false" | "no" | "off"
                )
            })
            .unwrap_or(true);

        // Paired phones (Phase 1 #5): restore the hashed device tokens so
        // previously claimed phones keep working across restarts.
        let paired_devices: Vec<PairedDevice> = storage
            .load_kv(PAIRED_DEVICES_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let owner_account = match (
            storage.load_kv(OWNER_EMAIL_KV_KEY)?,
            storage.load_kv(OWNER_GOOGLE_SUB_KV_KEY)?,
        ) {
            (Some(email), Some(google_sub))
                if !email.trim().is_empty() && !google_sub.trim().is_empty() =>
            {
                Some(OwnerAccount {
                    email: email.trim().to_ascii_lowercase(),
                    google_sub: google_sub.trim().to_string(),
                })
            }
            _ => None,
        };
        // Google sign-in config: GUI-saved (Settings → Security) wins;
        // OPENSOLAR_GOOGLE_* env vars are the fallback.
        let google_env = GoogleConfig::from_env();
        let google =
            GoogleConfig::load_stored(storage, &totp_wrap_key).or_else(|| google_env.clone());
        if let Some(cfg) = &google {
            tracing::info!(
                "Google sign-in configured via {} ({} redirect URI(s), owner account: {})",
                match cfg.source {
                    GoogleConfigSource::Stored => "Settings",
                    GoogleConfigSource::Env => "environment",
                },
                cfg.redirect_uris.len(),
                owner_account.is_some()
            );
        }

        // Unclaimed-device renewal (never brick setup): if no owner
        // exists yet and the bootstrap token is past its rotation
        // interval, rotate it now — fresh token on disk (panel /
        // filesystem is the recovery path), fresh timestamp. The
        // old copy stops working; setup itself never expires while
        // unclaimed (see `is_bootstrap_active_sync`).
        if !bootstrap_pinned_by_env
            && password_hash.is_none()
            && paired_devices.is_empty()
            && owner_account.is_none()
            && now_ts.saturating_sub(bootstrap_created_at_ts) > BOOTSTRAP_TOKEN_TTL_SECS
        {
            bootstrap_token = generate_secret("osp_admin_");
            write_secret_file_0600(&token_file_path, &bootstrap_token)?;
            storage.save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &now_ts.to_string())?;
            tracing::info!(
                "Rotated bootstrap admin token (device still unclaimed past 24h; setup window renewed)"
            );
        }

        tracing::info!(
            "Edge API authentication enforced (bootstrap token file: {}, password configured: {}, session TTL: {}s, persisted revocations: {}, trusted proxies: {}, LAN first-boot setup: {})",
            token_file_path.display(),
            password_hash.is_some(),
            SESSION_TTL_SECS,
            persisted_revoked.len(),
            trusted_proxies.len(),
            allow_lan_setup
        );

        Ok(Self {
            bootstrap_token,
            bootstrap_pinned_by_env,
            allow_lan_setup,
            auth_disabled,
            session_secret,
            token_file_path,
            password_hash: RwLock::new(password_hash),
            token_epoch: AtomicU64::new(initial_epoch),
            revoked_jtis: Mutex::new(persisted_revoked),
            trusted_proxies,
            rate_limiter: AuthRateLimiter::default(),
            totp_secret: RwLock::new(totp_secret),
            totp_enabled: RwLock::new(totp_enabled),
            totp_pending_secret: RwLock::new(None),
            last_totp_step: Mutex::new(None),
            totp_wrap_key,
            tailnet_owner_login: std::env::var("OPENSOLAR_TAILNET_OWNER_LOGIN")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            tailnet_whois_cache: Mutex::new(HashMap::new()),
            recovery_codes: RwLock::new(recovery_codes),
            paired_devices: Mutex::new(Arc::new(
                paired_devices
                    .into_iter()
                    .map(PairedDeviceEntry::new)
                    .collect(),
            )),
            paired_persist_lock: tokio::sync::Mutex::new(()),
            paired_persist_pending: AtomicBool::new(false),
            paired_last_persist_ts: AtomicI64::new(0),
            owner_account: RwLock::new(owner_account),
            google: RwLock::new(google),
            google_env,
            google_pending: Mutex::new(HashMap::new()),
        })
    }

    #[cfg(test)]
    pub fn bootstrap_token(&self) -> &str {
        &self.bootstrap_token
    }

    /// Whether auth gating is disabled (`OPENSOLAR_DISABLE_AUTH=1`).
    pub fn auth_disabled(&self) -> bool {
        self.auth_disabled
    }

    pub fn token_file_path(&self) -> &Path {
        &self.token_file_path
    }

    /// Whether first-boot owner setup is still needed: no owner exists
    /// yet. An owner is a paired device (the passwordless happy path) OR
    /// an admin password (the optional fallback / legacy installs).
    /// Before the passwordless model this meant "no password", which
    /// made the UI demand a password even after a phone had claimed.
    pub async fn setup_required(&self) -> bool {
        !self.owner_exists().await
    }

    /// Whether the optional admin-password fallback is configured.
    pub async fn password_configured(&self) -> bool {
        self.password_hash.read().await.is_some()
    }

    /// Whether the caller is on the local network: loopback, RFC1918-private,
    /// or link-local — resolved the same way `local_setup_available` does
    /// (only trusts `X-Forwarded-For` when the direct peer is a configured
    /// trusted proxy; refuses outright when proxy headers arrive from an
    /// untrusted peer, since the real caller cannot be verified then).
    /// Used by the LAN-only claim handshake as well as first-boot setup.
    pub fn is_local_request(&self, peer: SocketAddr, headers: &HeaderMap) -> bool {
        // Fail closed behind an unconfigured reverse proxy (e.g. local Caddy/nginx on
        // 127.0.0.1 or Docker bridge 172.17.0.1): if forwarding headers are present from
        // a peer NOT listed in `OPENSOLAR_TRUSTED_PROXIES`, we cannot verify the real
        // caller is local, so refuse token-free setup rather than trusting `peer.ip()`.
        let has_proxy_header = headers.contains_key("x-forwarded-for")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("forwarded");
        if has_proxy_header && !self.trusted_proxies.contains(&peer.ip()) {
            return false;
        }
        let client = self.client_ip(peer, headers);
        client
            .parse::<IpAddr>()
            .map(is_loopback_or_private_ip)
            .unwrap_or(false)
    }

    /// Resolved client IP for claim-source checks, with the same
    /// fail-closed proxy rule as `is_local_request`: forwarding
    /// headers from an untrusted peer mean the real caller cannot be
    /// verified, so `None`.
    pub fn claim_peer_ip(&self, peer: SocketAddr, headers: &HeaderMap) -> Option<IpAddr> {
        let has_proxy_header = headers.contains_key("x-forwarded-for")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("forwarded");
        if has_proxy_header && !self.trusted_proxies.contains(&peer.ip()) {
            return None;
        }
        self.client_ip(peer, headers).parse::<IpAddr>().ok()
    }

    /// Whether a claim may come from this source. LAN/loopback always
    /// may (the claim code is the credential). Tailnet peers
    /// (100.64/10, WireGuard-authenticated by Tailscale) may claim
    /// while the device is UNCLAIMED — the owner pairing over their
    /// own tailnet is a first-class path, not a remote attacker; the
    /// single-use rotating claim code from the device screen is
    /// still required. When `OPENSOLAR_TAILNET_OWNER_LOGIN` is
    /// configured, `whois_owner` carries the `tailscale whois`
    /// verdict and only that login may claim from the tailnet (even
    /// unclaimed); a verified owner may also re-pair after claiming.
    /// `whois_owner: None` = no owner login configured.
    pub fn claim_source_allowed(
        local: bool,
        tailnet: bool,
        claimed: bool,
        whois_owner: Option<bool>,
    ) -> bool {
        if local {
            return true;
        }
        if !tailnet {
            return false;
        }
        match whois_owner {
            Some(verified) => verified,
            None => !claimed,
        }
    }

    /// True when an owner exists: an admin password is set, or at least one
    /// phone has been paired by the claim flow. Drives the first-run screen
    /// (`GET /api/v1/setup/state`).
    pub async fn owner_exists(&self) -> bool {
        if self.owner_account.read().await.is_some() {
            return true;
        }
        if self.password_configured().await {
            return true;
        }
        self.has_paired_devices().await
    }

    /// Whether Google sign-in is configured (client id/secret/redirects),
    /// via Settings or the env fallback. Drives the sign-in button.
    pub async fn google_configured(&self) -> bool {
        self.google.read().await.is_some()
    }

    /// The effective Google config, if any.
    pub async fn google_config(&self) -> Option<GoogleConfig> {
        self.google.read().await.clone()
    }

    /// Public view for Settings — never includes the client secret.
    pub async fn google_config_info(&self) -> GoogleConfigInfo {
        match self.google.read().await.as_ref() {
            Some(cfg) => cfg.info(self.google_env.is_some()),
            None => GoogleConfigInfo {
                configured: false,
                source: None,
                client_id: None,
                redirect_uris: Vec::new(),
                allowed_email: None,
                client_secret_configured: false,
                env_configured: self.google_env.is_some(),
            },
        }
    }

    /// Save the GUI-entered Google config: secret encrypted at rest
    /// (AES-256-GCM, device wrap key), effective immediately, and taking
    /// precedence over the env fallback. A blank secret keeps the
    /// previously saved one (editing URIs must not require re-entering
    /// it — it is never sent back to the client to prefill). The env
    /// secret is never copied into storage: with only env config, a
    /// secret must be entered explicitly.
    pub async fn save_google_config(
        &self,
        storage: &Storage,
        client_id: &str,
        client_secret: Option<&str>,
        redirect_uris: &[String],
        allowed_email: Option<&str>,
    ) -> Result<GoogleConfigInfo> {
        let (client_id, redirect_uris, allowed_email) =
            validate_google_config_input(client_id, redirect_uris, allowed_email)?;
        let entered = client_secret.map(str::trim).filter(|s| !s.is_empty());
        if let Some(secret) = entered {
            if secret.len() > 512 || secret.chars().any(char::is_whitespace) {
                return Err(anyhow!("Google client secret looks malformed (no spaces)"));
            }
        }
        let mut guard = self.google.write().await;
        let client_secret = match entered {
            Some(secret) => secret.to_string(),
            None => match guard.as_ref() {
                Some(cfg) if cfg.source == GoogleConfigSource::Stored => cfg.client_secret.clone(),
                _ => {
                    return Err(anyhow!(
                        "Enter the Google client secret (it is stored encrypted on this device and never shown again)"
                    ))
                }
            },
        };
        let stored = StoredGoogleConfig {
            client_id: client_id.clone(),
            client_secret_enc: encrypt_secret_at_rest(&self.totp_wrap_key, &client_secret)?,
            redirect_uris: redirect_uris.clone(),
            allowed_email: allowed_email.clone(),
        };
        storage
            .save_kv_async(GOOGLE_CONFIG_KV_KEY, &serde_json::to_string(&stored)?)
            .await?;
        let cfg = GoogleConfig {
            client_id,
            client_secret,
            redirect_uris,
            allowed_email,
            source: GoogleConfigSource::Stored,
        };
        let info = cfg.info(self.google_env.is_some());
        *guard = Some(cfg);
        tracing::info!(
            "Google sign-in config saved from Settings ({} redirect URI(s))",
            info.redirect_uris.len()
        );
        Ok(info)
    }

    /// Clear the GUI-saved Google config; the env fallback (if any)
    /// becomes effective again.
    pub async fn clear_google_config(&self, storage: &Storage) -> Result<GoogleConfigInfo> {
        storage.save_kv_async(GOOGLE_CONFIG_KV_KEY, "").await?;
        let mut guard = self.google.write().await;
        *guard = self.google_env.clone();
        tracing::info!(
            "Saved Google sign-in config cleared (env fallback: {})",
            self.google_env.is_some()
        );
        Ok(match guard.as_ref() {
            Some(cfg) => cfg.info(self.google_env.is_some()),
            None => GoogleConfigInfo {
                configured: false,
                source: None,
                client_id: None,
                redirect_uris: Vec::new(),
                allowed_email: None,
                client_secret_configured: false,
                env_configured: self.google_env.is_some(),
            },
        })
    }

    /// The owner account, if the first Google sign-in has created it.
    pub async fn owner_account(&self) -> Option<OwnerAccount> {
        self.owner_account.read().await.clone()
    }

    /// Offline local sign-in: Gmail address + local fallback password
    /// (Argon2id hash set after first Google sign-in). The password is
    /// always verified so a wrong email is not an oracle.
    pub async fn verify_local_login(&self, email: &str, password: &str) -> bool {
        let password_ok = self.verify_admin_password(password).await;
        let Some(owner) = self.owner_account().await else {
            return false;
        };
        password_ok && owner.email.eq_ignore_ascii_case(email.trim())
    }

    /// Records the owner from a verified Google identity. First sign-in
    /// creates the account; later sign-ins must match the stored `sub`
    /// (and the optional env allowlist). Returns Ok(true) when this call
    /// created the account.
    pub async fn claim_or_verify_google_owner(
        &self,
        storage: &Storage,
        email: &str,
        google_sub: &str,
        first_claim_allowed: bool,
    ) -> Result<bool> {
        let email = email.trim().to_ascii_lowercase();
        if let Some(allowed) = self.google_config().await.and_then(|g| g.allowed_email) {
            if allowed != email {
                return Err(anyhow!("This Google account is not the configured owner"));
            }
        }
        let mut guard = self.owner_account.write().await;
        if let Some(owner) = guard.as_ref() {
            if owner.google_sub == google_sub && owner.email == email {
                return Ok(false);
            }
            return Err(anyhow!("A different Google account owns this device"));
        }
        if !first_claim_allowed {
            return Err(anyhow!(
                "First Google sign-in must come from the local network or tailnet (or set OPENSOLAR_GOOGLE_ALLOWED_EMAIL)"
            ));
        }
        storage
            .save_kv_batch_async(vec![
                (OWNER_EMAIL_KV_KEY.to_string(), email.clone()),
                (OWNER_GOOGLE_SUB_KV_KEY.to_string(), google_sub.to_string()),
            ])
            .await?;
        *guard = Some(OwnerAccount {
            email,
            google_sub: google_sub.to_string(),
        });
        Ok(true)
    }

    /// Current paired-device snapshot. Cloning the `Arc` is the only
    /// lock taken on the verify path, and it is never held across I/O.
    fn paired_snapshot(&self) -> Arc<Vec<PairedDeviceEntry>> {
        Arc::clone(&self.paired_devices.lock().unwrap())
    }

    fn swap_paired_snapshot(&self, entries: Vec<PairedDeviceEntry>) {
        *self.paired_devices.lock().unwrap() = Arc::new(entries);
    }

    pub async fn has_paired_devices(&self) -> bool {
        !self.paired_snapshot().is_empty()
    }

    /// Public list of paired devices for Settings (no token hashes).
    pub async fn list_paired_devices(&self) -> Vec<PairedDeviceInfo> {
        self.paired_snapshot()
            .iter()
            .map(PairedDeviceEntry::info)
            .collect()
    }

    /// Mints a device-bound long-lived token for a freshly claimed phone.
    /// Returns `(device_info, raw_token)` — the raw token is shown to the
    /// caller exactly once; only its SHA-512 hash is persisted.
    pub async fn mint_paired_device(
        &self,
        storage: &Storage,
        name: &str,
        device_public_key: Option<String>,
    ) -> Result<(PairedDeviceInfo, String)> {
        let mut raw = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw);
        let token: String = format!(
            "{DEVICE_TOKEN_PREFIX_V1}{}",
            raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let device = PairedDevice {
            id: Uuid::new_v4().to_string(),
            name: name.trim().chars().take(64).collect(),
            device_public_key: device_public_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            token_hash: hash_device_token(&token),
            credential_version: DEVICE_CREDENTIAL_VERSION,
            hash_alg: CNSA_HASH_ALG.to_string(),
            created_at: Utc::now().timestamp(),
            last_used_at: None,
        };
        let info = device.info();
        // Persist before swapping the snapshot in, serialized with every
        // other paired-device write: a failed save mints nothing.
        let _persist = self.paired_persist_lock.lock().await;
        let mut entries: Vec<PairedDeviceEntry> = self
            .paired_snapshot()
            .iter()
            .map(PairedDeviceEntry::clone_entry)
            .collect();
        entries.push(PairedDeviceEntry::new(device));
        let json = serde_json::to_string(
            &entries
                .iter()
                .map(PairedDeviceEntry::persisted)
                .collect::<Vec<_>>(),
        )?;
        storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await?;
        self.swap_paired_snapshot(entries);
        Ok((info, token))
    }

    /// Revokes a paired device by id. Returns true when one was removed.
    pub async fn revoke_paired_device(&self, storage: &Storage, id: &str) -> Result<bool> {
        let _persist = self.paired_persist_lock.lock().await;
        let snapshot = self.paired_snapshot();
        if !snapshot.iter().any(|d| d.record.id == id) {
            return Ok(false);
        }
        let entries: Vec<PairedDeviceEntry> = snapshot
            .iter()
            .filter(|d| d.record.id != id)
            .map(PairedDeviceEntry::clone_entry)
            .collect();
        let json = serde_json::to_string(
            &entries
                .iter()
                .map(PairedDeviceEntry::persisted)
                .collect::<Vec<_>>(),
        )?;
        storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await?;
        self.swap_paired_snapshot(entries);
        Ok(true)
    }

    /// Verifies a `osp_dev_…` device token against the stored hashes.
    /// Sync (used by the session verifier) and lock-free after cloning
    /// the snapshot `Arc`: a concurrent mint/revoke/last-seen write can
    /// never make a valid token fail verification (audit 1.2 — the old
    /// `try_read` fail-closed path 401'd parallel owner requests and
    /// fed them to the rate limiter as failures).
    pub fn verify_device_token(&self, token: &str) -> bool {
        let trimmed = token.trim();
        if !is_device_token(trimmed) || trimmed.len() < 16 {
            return false;
        }
        self.paired_snapshot()
            .iter()
            .any(|d| device_token_matches(&d.record, trimmed))
    }

    /// Bookkeeping after a device token authenticated: stamp the atomic
    /// `last_seen_at` immediately and, debounced to hourly, persist it
    /// (plus any legacy Phase 1 → v1/SHA-512 credential upgrade, which
    /// needs the raw token in hand) from a background task via
    /// `spawn_blocking`. Never blocks or fails the request that already
    /// authenticated. Returns the persistence task handle when one was
    /// spawned (tests await it; the middleware drops it).
    pub fn note_device_token_use(
        self: &Arc<Self>,
        storage: Arc<Storage>,
        token: &str,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let trimmed = token.trim();
        if !is_device_token(trimmed) {
            return None;
        }
        let snapshot = self.paired_snapshot();
        let entry = snapshot
            .iter()
            .find(|d| device_token_matches(&d.record, trimmed))?;
        let now = Utc::now().timestamp();
        entry.last_seen.store(now, Ordering::Relaxed);
        let device_id = entry.record.id.clone();
        let needs_upgrade = entry.record.hash_alg != CNSA_HASH_ALG;
        let last_persist = self.paired_last_persist_ts.load(Ordering::Relaxed);
        let due = if needs_upgrade {
            now - last_persist >= PAIRED_PERSIST_RETRY_SECS || last_persist == 0
        } else {
            now - last_persist >= PAIRED_PERSIST_INTERVAL_SECS
        };
        if !due
            || self
                .paired_persist_pending
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return None;
        }
        self.paired_last_persist_ts.store(now, Ordering::Relaxed);
        let auth = Arc::clone(self);
        let presented = trimmed.to_string();
        Some(tokio::spawn(async move {
            let _persist = auth.paired_persist_lock.lock().await;
            // Re-read under the persist lock: a mint/revoke that landed
            // first must be reflected, and a revoked device must not be
            // resurrected by this write.
            let snapshot = auth.paired_snapshot();
            if snapshot.iter().any(|d| d.record.id == device_id) {
                let mut upgraded = false;
                let entries: Vec<PairedDeviceEntry> = snapshot
                    .iter()
                    .map(|d| {
                        let mut entry = d.clone_entry();
                        if entry.record.id == device_id && entry.record.hash_alg != CNSA_HASH_ALG {
                            entry.record.token_hash = hash_device_token(&presented);
                            entry.record.credential_version = DEVICE_CREDENTIAL_VERSION;
                            entry.record.hash_alg = CNSA_HASH_ALG.to_string();
                            upgraded = true;
                        }
                        entry
                    })
                    .collect();
                let json = serde_json::to_string(
                    &entries
                        .iter()
                        .map(PairedDeviceEntry::persisted)
                        .collect::<Vec<_>>(),
                );
                let saved = match json {
                    Ok(json) => storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await,
                    Err(e) => Err(anyhow!("{e}")),
                };
                match saved {
                    Ok(()) => {
                        if upgraded {
                            tracing::info!(
                                "Upgraded paired device {device_id} credential to v1 ({CNSA_HASH_ALG})"
                            );
                            auth.swap_paired_snapshot(entries);
                        }
                    }
                    Err(e) => {
                        tracing::error!("Failed persisting paired-device update: {e}")
                    }
                }
            }
            auth.paired_persist_pending.store(false, Ordering::SeqCst);
        }))
    }

    /// Whether this request may complete first-boot setup with no token at
    /// all — the GUI-only path ("open the UI, set a password, done").
    ///
    /// All of these must hold:
    /// - no admin password exists yet (`setup_required`);
    /// - `OPENSOLAR_ALLOW_LAN_SETUP` is not disabled;
    /// - (no time limit while unclaimed: an unclaimed device must
    ///   never become unclaimable — the 24h bootstrap interval only
    ///   rotates the token on startup, it does not close setup);
    /// - the resolved client IP is loopback, RFC1918-private, or link-local.
    ///   The IP comes from `client_ip()`, which only trusts `X-Forwarded-For`
    ///   when the direct peer is a configured trusted proxy; otherwise the
    ///   direct peer address is used, so a remote client cannot spoof its
    ///   way in with a forged header.
    pub async fn local_setup_available(&self, peer: SocketAddr, headers: &HeaderMap) -> bool {
        if !self.allow_lan_setup {
            return false;
        }
        if !self.setup_required().await {
            return false;
        }
        self.is_local_request(peer, headers)
    }

    fn is_bootstrap_active_sync(&self) -> bool {
        if self.bootstrap_pinned_by_env {
            return true;
        }
        // Once an owner exists — admin password configured OR a phone
        // paired — retire the on-disk bootstrap token.
        let has_pw = self
            .password_hash
            .try_read()
            .map(|g| g.is_some())
            .unwrap_or(false);
        let has_paired = !self.paired_snapshot().is_empty();
        let has_owner = self
            .owner_account
            .try_read()
            .map(|g| g.is_some())
            .unwrap_or(false);
        if has_pw || has_paired || has_owner {
            return false;
        }
        // Unclaimed: never expires. Crossing the 24h rotation
        // interval mid-run must not brick setup; the token rotates
        // on the next startup instead (see load_or_init), and the
        // claim code/QR rotates every 10 minutes regardless.
        true
    }

    pub fn matches_bootstrap_token(&self, candidate: &str) -> bool {
        if !self.is_bootstrap_active_sync() {
            return false;
        }
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return false;
        }
        constant_time_eq(
            &self.session_secret,
            trimmed.as_bytes(),
            self.bootstrap_token.as_bytes(),
        )
    }

    /// Verifies strictly against the configured Argon2id admin password (never accepts
    /// the bootstrap token). Used to re-authenticate sensitive actions like TOTP disable
    /// and OTA signing-key rotation.
    pub async fn verify_admin_password(&self, candidate: &str) -> bool {
        // Clone the hash and drop the lock before the KDF (audit 2.1:
        // the read lock was held across 80-250 ms of Argon2 on a worker).
        let phc = self.password_hash.read().await.clone();
        match phc {
            Some(phc) => verify_password_async(candidate.to_string(), phc).await,
            None => false,
        }
    }

    pub async fn verify_password_or_bootstrap(&self, candidate: &str) -> bool {
        if self.matches_bootstrap_token(candidate) {
            return true;
        }
        let phc = self.password_hash.read().await.clone();
        if let Some(phc) = phc {
            return verify_password_async(candidate.to_string(), phc).await;
        }
        false
    }

    /// Sets or rotates the Argon2id admin password and increments `token_epoch` so all
    /// previously issued session tokens are immediately invalidated.
    pub async fn set_password(&self, storage: &Storage, new_password: &str) -> Result<()> {
        if new_password.len() < 8 {
            return Err(anyhow!("Password must be at least 8 characters long"));
        }
        let hash = hash_password_async(new_password.to_string()).await?;
        storage.save_kv_async(ADMIN_HASH_KV_KEY, &hash).await?;
        self.rotate_epoch(storage).await?;
        *self.password_hash.write().await = Some(hash);
        Ok(())
    }

    /// Increments the session-token epoch (persisted) so every previously
    /// issued session token stops verifying. Used on password change and on
    /// TOTP enable/disable, so a second-factor change also ends old sessions.
    async fn rotate_epoch(&self, storage: &Storage) -> Result<()> {
        let next_epoch = self.token_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        storage
            .save_kv_async(TOKEN_EPOCH_KV_KEY, &next_epoch.to_string())
            .await?;
        Ok(())
    }

    // --- TOTP second factor (RFC 6238, 6 digits, 30s steps) ---

    pub async fn totp_enabled(&self) -> bool {
        *self.totp_enabled.read().await
    }

    /// Verifies a 6-digit code against the *active* TOTP secret, rejecting any
    /// replayed code from the same or an earlier 30-second step.
    /// Returns false when TOTP is not enabled.
    pub async fn verify_totp_code(&self, code: &str) -> bool {
        if !self.totp_enabled().await {
            return false;
        }
        let Some(secret) = self.totp_secret.read().await.clone() else {
            return false;
        };
        let Some(matched_step) = verify_totp_step(&secret, code) else {
            return false;
        };
        let mut last = self.last_totp_step.lock().unwrap();
        if let Some(prev) = *last {
            if matched_step <= prev {
                return false;
            }
        }
        *last = Some(matched_step);
        true
    }

    /// Starts enrolment: generates a fresh secret, keeps it as the pending
    /// (in-memory only) secret, and returns `(secret, otpauth_uri, qr_svg)`.
    /// Refuses if TOTP is already enabled so a hijacked session cannot silently
    /// replace the owner's active 2FA secret without knowing the admin password.
    pub async fn start_totp_enrolment(&self) -> Result<(String, String, String)> {
        if self.totp_enabled().await {
            return Err(anyhow!(
                "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            ));
        }
        let secret = generate_totp_secret();
        let uri = totp_otpauth_uri(&secret);
        let qr_svg = render_totp_qr_svg(&uri)?;
        *self.totp_pending_secret.write().await = Some(secret.clone());
        Ok((secret, uri, qr_svg))
    }

    /// Verifies a code against the pending enrolment secret. On success the
    /// secret is persisted (encrypted — see [`encrypt_totp_secret`]), TOTP
    /// is enabled, the pending secret is cleared, the matched step is
    /// recorded to block replay, a fresh set of single-use recovery codes
    /// is generated, and sessions are rotated.
    ///
    /// Returns `Ok(Some(codes))` with the raw recovery codes (shown to the
    /// admin exactly once) on success, `Ok(None)` when the code is wrong,
    /// and `Err` when no enrolment is in progress or TOTP is already on.
    pub async fn confirm_totp_enrolment(
        &self,
        storage: &Storage,
        code: &str,
    ) -> Result<Option<Vec<String>>> {
        if self.totp_enabled().await {
            return Err(anyhow!(
                "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            ));
        }
        let Some(secret) = self.totp_pending_secret.read().await.clone() else {
            return Err(anyhow!(
                "No TOTP enrolment in progress — call /api/v1/auth/totp/setup first"
            ));
        };
        let Some(matched_step) = verify_totp_step(&secret, code) else {
            return Ok(None);
        };
        let enc = encrypt_totp_secret(&self.totp_wrap_key, &secret)?;
        storage
            .save_kv_batch_async(vec![
                (TOTP_SECRET_ENC_KV_KEY.to_string(), enc),
                (TOTP_SECRET_KV_KEY.to_string(), String::new()),
                (TOTP_ENABLED_KV_KEY.to_string(), "1".to_string()),
            ])
            .await?;
        *self.totp_secret.write().await = Some(secret);
        *self.totp_enabled.write().await = true;
        *self.totp_pending_secret.write().await = None;
        *self.last_totp_step.lock().unwrap() = Some(matched_step);
        let codes = self.generate_recovery_codes(storage).await?;
        self.rotate_epoch(storage).await?;
        Ok(Some(codes))
    }

    /// Disables TOTP. Requires the current admin password (an authenticated
    /// session alone is not enough to drop the second factor, and the
    /// bootstrap token does not count here either) and rotates sessions
    /// afterwards. The encrypted secret, any legacy plaintext copy, and
    /// all recovery codes are wiped.
    pub async fn disable_totp(&self, storage: &Storage, password: &str) -> Result<()> {
        if !self.verify_admin_password(password).await {
            return Err(anyhow!("Invalid admin password"));
        }
        storage
            .save_kv_batch_async(vec![
                (TOTP_SECRET_ENC_KV_KEY.to_string(), String::new()),
                (TOTP_SECRET_KV_KEY.to_string(), String::new()),
                (TOTP_ENABLED_KV_KEY.to_string(), "0".to_string()),
                (TOTP_RECOVERY_CODES_KV_KEY.to_string(), "[]".to_string()),
            ])
            .await?;
        *self.totp_secret.write().await = None;
        *self.totp_enabled.write().await = false;
        *self.totp_pending_secret.write().await = None;
        *self.last_totp_step.lock().unwrap() = None;
        *self.recovery_codes.write().await = Vec::new();
        self.rotate_epoch(storage).await?;
        Ok(())
    }

    // --- TOTP recovery codes (Phase 4 #22, single-use) ---

    /// Generates a fresh set of [`RECOVERY_CODE_COUNT`] single-use recovery
    /// codes, replacing any previous set (used or not), and returns the raw
    /// codes — the caller must show them to the admin exactly once, as only
    /// their hashes are persisted. Called when TOTP is enabled and on
    /// explicit regenerate (password-gated at the HTTP layer).
    pub async fn generate_recovery_codes(&self, storage: &Storage) -> Result<Vec<String>> {
        let (raw_codes, records) = generate_recovery_code_set();
        {
            let mut guard = self.recovery_codes.write().await;
            *guard = records;
            let json = serde_json::to_string(&*guard)?;
            storage
                .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
                .await?;
        }
        Ok(raw_codes)
    }

    /// Public list of recovery codes for Settings: id, suffix, and whether
    /// each has been used — never a hash or a raw code.
    pub async fn list_recovery_codes(&self) -> Vec<RecoveryCodeInfo> {
        self.recovery_codes
            .read()
            .await
            .iter()
            .map(RecoveryCodeRecord::info)
            .collect()
    }

    /// How many recovery codes are still unused.
    pub async fn recovery_codes_remaining(&self) -> usize {
        self.recovery_codes
            .read()
            .await
            .iter()
            .filter(|c| c.used_at.is_none())
            .count()
    }

    /// Tries a recovery code as the second factor. On a match against an
    /// unused code the code is immediately marked used (persisted) and this
    /// returns true; the same code can never satisfy 2FA twice. Returns
    /// false for anything that is not an unused recovery code — including
    /// when TOTP is not enabled, so a code cannot be burned probing a
    /// disabled second factor.
    pub async fn try_recovery_code(&self, storage: &Storage, code: &str) -> bool {
        if !self.totp_enabled().await {
            return false;
        }
        let Some(normalized) = normalize_recovery_code(code) else {
            return false;
        };
        let hash512 = hash_recovery_code(&normalized);
        let hash256 = hash_legacy_sha256(&normalized);
        let mut guard = self.recovery_codes.write().await;
        let Some(record) = guard.iter_mut().find(|r| {
            r.used_at.is_none()
                && constant_time_str_eq(
                    &r.hash,
                    if r.hash_alg == CNSA_HASH_ALG {
                        &hash512
                    } else {
                        &hash256
                    },
                )
        }) else {
            return false;
        };
        record.used_at = Some(Utc::now().timestamp());
        let persisted = match serde_json::to_string(&*guard) {
            Ok(json) => {
                storage
                    .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
                    .await
            }
            Err(e) => Err(anyhow!("{e}")),
        };
        if let Err(e) = persisted {
            // The code is already consumed in memory; a persist failure only
            // risks it surviving a restart — log loudly, do not re-arm it.
            tracing::error!("Failed persisting consumed TOTP recovery code: {e}");
        }
        true
    }

    /// Revokes one recovery code by id. Returns true when one was removed.
    pub async fn revoke_recovery_code(&self, storage: &Storage, id: &str) -> Result<bool> {
        let mut guard = self.recovery_codes.write().await;
        let before = guard.len();
        guard.retain(|c| c.id != id);
        if guard.len() == before {
            return Ok(false);
        }
        let json = serde_json::to_string(&*guard)?;
        storage
            .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
            .await?;
        Ok(true)
    }

    /// Revokes every recovery code. TOTP itself keeps working — the admin
    /// simply has no recovery path until a fresh set is generated.
    pub async fn revoke_all_recovery_codes(&self, storage: &Storage) -> Result<()> {
        *self.recovery_codes.write().await = Vec::new();
        storage
            .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, "[]")
            .await?;
        Ok(())
    }

    pub fn issue_session_token(&self) -> Result<(String, String)> {
        let now = Utc::now();
        let exp = now + ChronoDuration::seconds(SESSION_TTL_SECS);
        let payload = SessionPayload {
            sub: "admin".into(),
            jti: Uuid::new_v4().to_string(),
            epoch: self.token_epoch.load(Ordering::SeqCst),
            iat: now.timestamp(),
            exp: exp.timestamp(),
        };
        let payload_b64 = B64URL.encode(serde_json::to_vec(&payload)?);
        // osp2 = HMAC-SHA-512 (CNSA 2.0 hashing). osp1 (HMAC-SHA-256)
        // tokens still verify until their 1h TTL runs out.
        let mut mac =
            HmacSha512::new_from_slice(&self.session_secret).map_err(|e| anyhow!("{e}"))?;
        mac.update(b"osp2.");
        mac.update(payload_b64.as_bytes());
        let sig_b64 = B64URL.encode(mac.finalize().into_bytes());
        Ok((format!("osp2.{payload_b64}.{sig_b64}"), exp.to_rfc3339()))
    }

    fn decode_and_verify_session(&self, token: &str) -> Option<SessionPayload> {
        let trimmed = token.trim();
        let mut parts = trimmed.split('.');
        let ver = parts.next()?;
        let payload_b64 = parts.next()?;
        let sig_b64 = parts.next()?;
        if (ver != "osp2" && ver != "osp1") || parts.next().is_some() {
            return None;
        }
        let sig_bytes = B64URL.decode(sig_b64).ok()?;
        let verified = if ver == "osp2" {
            let mut mac = HmacSha512::new_from_slice(&self.session_secret).ok()?;
            mac.update(b"osp2.");
            mac.update(payload_b64.as_bytes());
            mac.verify_slice(&sig_bytes).is_ok()
        } else {
            // Legacy osp1 (HMAC-SHA-256): verify-only, never issued.
            let mut mac = HmacSha256::new_from_slice(&self.session_secret).ok()?;
            mac.update(b"osp1.");
            mac.update(payload_b64.as_bytes());
            mac.verify_slice(&sig_bytes).is_ok()
        };
        if !verified {
            return None;
        }
        let payload_bytes = B64URL.decode(payload_b64).ok()?;
        let payload: SessionPayload = serde_json::from_slice(&payload_bytes).ok()?;
        let now_ts = Utc::now().timestamp();
        if payload.sub != "admin" || payload.exp <= now_ts {
            return None;
        }
        if payload.epoch != self.token_epoch.load(Ordering::SeqCst) {
            return None;
        }
        let revoked = self.revoked_jtis.lock().unwrap();
        if revoked.contains_key(&payload.jti) {
            return None;
        }
        Some(payload)
    }

    pub fn verify_session_token(&self, token: &str) -> bool {
        let trimmed = token.trim();
        if self.matches_bootstrap_token(trimmed) || self.verify_device_token(trimmed) {
            return true;
        }
        self.decode_and_verify_session(trimmed).is_some()
    }

    /// Immediately revokes a session token's `jti` in memory AND persists the revocation list
    /// to SQLite so logged-out/refreshed tokens stay revoked across Edge restarts.
    pub fn revoke_token(&self, storage: &Storage, token: &str) {
        if let Some(payload) = self.decode_and_verify_session(token) {
            let now_ts = Utc::now().timestamp();
            let snapshot = {
                let mut revoked = self.revoked_jtis.lock().unwrap();
                revoked.retain(|_, &mut exp| exp > now_ts);
                revoked.insert(payload.jti, payload.exp);
                revoked.clone()
            };
            if let Ok(json) = serde_json::to_string(&snapshot) {
                if let Err(e) = storage.save_kv(REVOKED_JTIS_KV_KEY, &json) {
                    tracing::error!("Failed persisting Edge token revocation: {e}");
                }
            }
        }
    }

    /// True when `ip` is in Tailscale's CGNAT range 100.64.0.0/10 —
    /// i.e. the peer arrived over the tailnet (WireGuard-authenticated
    /// by Tailscale), not the LAN or the public internet.
    pub fn is_tailnet_ip(ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 100 && (64..=127).contains(&o[1])
            }
            IpAddr::V6(_) => false,
        }
    }

    /// Whether tailnet-identity auth is configured at all.
    pub fn tailnet_identity_configured(&self) -> bool {
        self.tailnet_owner_login.is_some()
    }

    /// Verifies a tailnet peer is the configured owner: the peer IP must
    /// be in 100.64/10 AND `tailscale whois` must resolve it to
    /// `OPENSOLAR_TAILNET_OWNER_LOGIN`. Being on the tailnet alone is
    /// NOT enough — a shared tailnet's other members must not administer
    /// the device — so without a configured owner login this always
    /// returns false. Verdicts are cached 5 minutes per IP; the CLI call
    /// is blocking, callers run this via `spawn_blocking`.
    pub fn verify_tailnet_owner(&self, peer_ip: IpAddr) -> bool {
        let Some(owner) = self.tailnet_owner_login.as_deref() else {
            return false;
        };
        if !Self::is_tailnet_ip(peer_ip) {
            return false;
        }
        {
            let cache = self.tailnet_whois_cache.lock().unwrap();
            if let Some((at, verdict)) = cache.get(&peer_ip) {
                if at.elapsed() < WHOIS_CACHE_TTL {
                    return *verdict;
                }
            }
        }
        let verdict = tailscale_whois_login(peer_ip)
            .map(|login| login.eq_ignore_ascii_case(owner))
            .unwrap_or(false);
        let mut cache = self.tailnet_whois_cache.lock().unwrap();
        whois_cache_insert(&mut cache, peer_ip, verdict, Instant::now());
        verdict
    }

    pub fn client_ip(&self, peer: SocketAddr, headers: &HeaderMap) -> String {
        resolve_client_ip(peer, headers, &self.trusted_proxies)
    }

    pub fn is_request_authenticated(&self, headers: &HeaderMap) -> bool {
        if let Some(tok) = extract_token_from_headers(headers) {
            return self.verify_session_token(&tok);
        }
        false
    }
}

/// Bounded insert into the whois verdict cache: expired entries are
/// pruned, and at `WHOIS_CACHE_MAX` the oldest verdict is evicted
/// (Phase 0.1, audit 1.9 — the cache previously only ever grew).
fn whois_cache_insert(
    cache: &mut HashMap<IpAddr, (Instant, bool)>,
    ip: IpAddr,
    verdict: bool,
    now: Instant,
) {
    cache.retain(|_, (at, _)| now.duration_since(*at) < WHOIS_CACHE_TTL);
    while cache.len() >= WHOIS_CACHE_MAX && !cache.contains_key(&ip) {
        let oldest = cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| *k);
        match oldest {
            Some(k) => {
                cache.remove(&k);
            }
            None => break,
        }
    }
    cache.insert(ip, (now, verdict));
}

/// Bounded insert into the in-flight Google OAuth flow map: expired
/// flows are pruned and, at `GOOGLE_PENDING_MAX`, new flows are
/// refused (returns false) instead of growing memory (audit 1.9).
fn google_pending_insert(
    pending: &mut HashMap<String, (String, String, String, i64)>,
    state: String,
    entry: (String, String, String, i64),
    now_ts: i64,
) -> bool {
    pending.retain(|_, (_, _, _, exp)| *exp > now_ts);
    if pending.len() >= GOOGLE_PENDING_MAX && !pending.contains_key(&state) {
        return false;
    }
    pending.insert(state, entry);
    true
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
    let secret = generate_secret(prefix);
    write_secret_file_0600(path, &secret)?;
    Ok(secret)
}

fn generate_secret(prefix: &str) -> String {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}{hex}")
}

/// Write a secret file with mode 0600 FROM CREATION (audit 1.10):
/// `OpenOptionsExt::mode(0o600)` on create, and for a pre-existing
/// looser file, tighten via the open handle BEFORE any secret bytes
/// are written — no 0644 window, no TOCTOU chmod-after-write race.
fn write_secret_file_0600(path: &Path, content: &str) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .with_context(|| format!("Failed writing secret {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed chmod 0600 {}", path.display()))?;
    }
    file.write_all(format!("{content}\n").as_bytes())
        .with_context(|| format!("Failed writing secret {}", path.display()))?;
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

/// Phase 1.2 (audit 2.1): Argon2id is ~80-250 ms CPU + ~19 MiB per
/// operation on a Pi. It must never run on an async worker, and a
/// login burst must not allocate unbounded KDF memory: at most 2
/// concurrent KDFs process-wide, the rest queue on the semaphore
/// (rate limiting still applies before this point).
fn argon2_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(2))
}

/// Test/observability hook: KDF permits currently available.
#[cfg(test)]
pub(crate) fn argon2_permits_available() -> usize {
    argon2_semaphore().available_permits()
}

/// KDF concurrency observability (login-burst test + diagnostics):
/// current and peak concurrent Argon2 operations.
static ARGON2_CURRENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ARGON2_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn argon2_peak_concurrency() -> usize {
    ARGON2_PEAK.load(std::sync::atomic::Ordering::SeqCst)
}

struct Argon2RunGuard;
impl Argon2RunGuard {
    fn new() -> Self {
        use std::sync::atomic::Ordering;
        let cur = ARGON2_CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
        ARGON2_PEAK.fetch_max(cur, Ordering::SeqCst);
        Self
    }
}
impl Drop for Argon2RunGuard {
    fn drop(&mut self) {
        ARGON2_CURRENT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

async fn hash_password_async(password: String) -> Result<String> {
    let _permit = argon2_semaphore()
        .acquire()
        .await
        .map_err(|_| anyhow!("Argon2 semaphore closed"))?;
    tokio::task::spawn_blocking(move || {
        let _run = Argon2RunGuard::new();
        hash_password(&password)
    })
    .await
    .map_err(|e| anyhow!("Argon2 hashing task failed: {e}"))?
}

async fn verify_password_async(password: String, phc: String) -> bool {
    let Ok(_permit) = argon2_semaphore().acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        let _run = Argon2RunGuard::new();
        verify_password(&password, &phc)
    })
    .await
    .unwrap_or(false)
}

// --- TOTP (RFC 6238) helpers, mirroring the Relay's implementation so the
// two sides stay behaviour-identical (6 digits, 30s step, ±1 step skew). ---

type HmacSha1 = Hmac<Sha1>;

/// Generate a Base32 RFC 4648 TOTP secret (20 random bytes -> 32 Base32 chars).
pub(crate) fn generate_totp_secret() -> String {
    let mut raw = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut raw);
    base32_encode(&raw)
}

/// Encrypt a secret for storage at rest: AES-256-GCM (CNSA 2.0
/// highest category) under the independent random wrap key, fresh
/// 12-byte nonce per encryption. Stored as
/// `v2.aes-256-gcm.<base64(nonce || ciphertext)>` — version and
/// algorithm explicit in the envelope (crypto agility). Used for the
/// TOTP secret and the GUI-saved Google client secret.
fn encrypt_secret_at_rest(wrap_key: &[u8; 32], secret: &str) -> Result<String> {
    use aes_gcm::aead::{Aead, KeyInit};
    let cipher = aes_gcm::Aes256Gcm::new(aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(wrap_key));
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(aes_gcm::Nonce::from_slice(&nonce_bytes), secret.as_bytes())
        .map_err(|_| anyhow!("Secret encryption failed"))?;
    let mut blob = nonce_bytes.to_vec();
    blob.extend_from_slice(&ciphertext);
    Ok(format!("v2.{CNSA_SYMMETRIC_ALG}.{}", B64.encode(blob)))
}

fn encrypt_totp_secret(wrap_key: &[u8; 32], secret: &str) -> Result<String> {
    encrypt_secret_at_rest(wrap_key, secret)
}

/// Decrypt a v2 `encrypt_secret_at_rest` envelope.
fn decrypt_secret_at_rest(wrap_key: &[u8; 32], stored: &str) -> Result<String> {
    let b64 = stored
        .strip_prefix("v2.aes-256-gcm.")
        .ok_or_else(|| anyhow!("Unknown encrypted secret format"))?;
    use aes_gcm::aead::{Aead, KeyInit};
    let blob = B64
        .decode(b64)
        .context("Invalid base64 in encrypted secret")?;
    if blob.len() < 12 + 16 {
        return Err(anyhow!("Encrypted secret too short"));
    }
    let (nonce_bytes, ciphertext) = blob.split_at(12);
    let cipher = aes_gcm::Aes256Gcm::new(aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(wrap_key));
    let plaintext = cipher
        .decrypt(aes_gcm::Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| anyhow!("Secret decryption failed — wrong wrapping key or corrupted value"))?;
    String::from_utf8(plaintext).context("Decrypted secret is not valid UTF-8")
}

/// Decrypt a stored TOTP secret. v2 envelopes use AES-256-GCM under the
/// independent wrap key; legacy v1 envelopes (XChaCha20-Poly1305 under
/// the Ed25519-derived key) still decrypt so load-time migration can
/// re-wrap them — v1 is never written anymore.
fn decrypt_totp_secret(
    wrap_key: &[u8; 32],
    legacy_wrap_key: &[u8; 32],
    stored: &str,
) -> Result<String> {
    if let Some(b64) = stored.strip_prefix("v2.aes-256-gcm.") {
        use aes_gcm::aead::{Aead, KeyInit};
        let blob = B64
            .decode(b64)
            .context("Invalid base64 in encrypted TOTP secret")?;
        if blob.len() < 12 + 16 {
            return Err(anyhow!("Encrypted TOTP secret too short"));
        }
        let (nonce_bytes, ciphertext) = blob.split_at(12);
        let cipher =
            aes_gcm::Aes256Gcm::new(aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(wrap_key));
        let plaintext = cipher
            .decrypt(aes_gcm::Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| {
                anyhow!("TOTP secret decryption failed — wrong wrapping key or corrupted value")
            })?;
        return String::from_utf8(plaintext).context("Decrypted TOTP secret is not valid UTF-8");
    }
    let b64 = stored
        .strip_prefix("v1.")
        .ok_or_else(|| anyhow!("Unknown encrypted TOTP secret format"))?;
    let blob = B64
        .decode(b64)
        .context("Invalid base64 in encrypted TOTP secret")?;
    if blob.len() < 24 + 16 {
        return Err(anyhow!("Encrypted TOTP secret too short"));
    }
    let (nonce_bytes, ciphertext) = blob.split_at(24);
    let cipher = <XChaCha20Poly1305 as chacha20poly1305::aead::KeyInit>::new(Key::from_slice(
        legacy_wrap_key,
    ));
    let plaintext = cipher
        .decrypt(XNonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| {
            anyhow!("TOTP secret decryption failed — wrong wrapping key or corrupted value")
        })?;
    String::from_utf8(plaintext).context("Decrypted TOTP secret is not valid UTF-8")
}

/// Generate one fresh set of recovery codes: 12 random Crockford-alphabet
/// characters each (60 bits of entropy), returned both as the display form
/// (`XXXX-XXXX-XXXX`) and as hash-only records for persistence.
fn generate_recovery_code_set() -> (Vec<String>, Vec<RecoveryCodeRecord>) {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut rng = rand::thread_rng();
    let now = Utc::now().timestamp();
    let mut raw_codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    let mut records = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let chars: String = (0..12)
            .map(|_| {
                let idx = (rng.next_u32() as usize) % ALPHABET.len();
                ALPHABET[idx] as char
            })
            .collect();
        let display = format!("{}-{}-{}", &chars[0..4], &chars[4..8], &chars[8..12]);
        records.push(RecoveryCodeRecord {
            id: Uuid::new_v4().to_string(),
            hash: hash_recovery_code(&chars),
            hash_alg: CNSA_HASH_ALG.to_string(),
            suffix: chars[8..12].to_string(),
            created_at: now,
            used_at: None,
        });
        raw_codes.push(display);
    }
    (raw_codes, records)
}

fn totp_otpauth_uri(secret_b32: &str) -> String {
    format!("otpauth://totp/OpenSolarPi:admin?secret={secret_b32}&issuer=OpenSolarPi&digits=6&period=30")
}

/// Render the otpauth URI as a self-contained SVG QR code (same rendering as
/// the Pi onboarding QR in `opensolar-core`), for scanning with Google
/// Authenticator or any TOTP app.
fn render_totp_qr_svg(uri: &str) -> Result<String> {
    let code = QrCode::new(uri.as_bytes()).context("Failed generating TOTP QR matrix")?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#111315"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}

/// Compute 6-digit RFC 6238 TOTP code for a given 30-second step.
pub(crate) fn totp_code_for_step(secret_b32: &str, step: u64) -> Result<String> {
    let key = base32_decode(secret_b32)?;
    let mut mac = HmacSha1::new_from_slice(&key)?;
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 0x0f) as usize;
    let bin_code = (((hash[offset] & 0x7f) as u32) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | (hash[offset + 3] as u32);
    Ok(format!("{:06}", bin_code % 1_000_000))
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify a 6-digit TOTP code allowing ±1 time step (30s clock skew tolerance)
/// using constant-time byte comparison across all candidate windows, returning
/// the matched 30-second step for replay protection.
pub(crate) fn verify_totp_step(secret_b32: &str, code: &str) -> Option<u64> {
    let cleaned = code.trim();
    if cleaned.len() != 6 || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now_step = (Utc::now().timestamp().max(0) as u64) / 30;
    let mut matched_step: Option<u64> = None;
    for delta in [-1i64, 0, 1] {
        let step = (now_step as i64 + delta).max(0) as u64;
        if let Ok(expected) = totp_code_for_step(secret_b32, step) {
            if constant_time_str_eq(&expected, cleaned) {
                matched_step = Some(step);
            }
        }
    }
    matched_step
}

fn base32_encode(data: &[u8]) -> String {
    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for &b in data {
        bits = (bits << 8) | (b as u32);
        bit_count += 8;
        while bit_count >= 5 {
            bit_count -= 5;
            out.push(ALPH[((bits >> bit_count) & 0x1F) as usize] as char);
        }
    }
    if bit_count > 0 {
        out.push(ALPH[((bits << (5 - bit_count)) & 0x1F) as usize] as char);
    }
    out
}

fn base32_decode(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for ch in s.trim().bytes() {
        if ch == b'=' || ch == b' ' || ch == b'-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => ch.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return Err(anyhow!("Invalid base32 character")),
        };
        bits = (bits << 5) | (val as u32);
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(((bits >> bit_count) & 0xFF) as u8);
        }
    }
    Ok(out)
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

/// Runs `tailscale whois --json <ip>` and extracts the peer's login
/// name. `None` on any failure (CLI missing, peer unknown, parse error)
/// — callers fail closed.
fn tailscale_whois_login(ip: IpAddr) -> Option<String> {
    let output = std::process::Command::new("tailscale")
        .args(["whois", "--json", &ip.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_tailscale_whois_login(&output.stdout)
}

/// Pure parse of `tailscale whois --json` output (separate for tests):
/// `{"Node": {...}, "UserProfile": {"LoginName": "owner@example.com"}}`.
fn parse_tailscale_whois_login(stdout: &[u8]) -> Option<String> {
    let val: serde_json::Value = serde_json::from_slice(stdout).ok()?;
    val.get("UserProfile")?
        .get("LoginName")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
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
        let prefix = format!("{SESSION_COOKIE_NAME}=");
        for part in cookie_hdr.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&prefix) {
                let tok = val.trim();
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    // Browser WebSocket API cannot set custom Authorization headers and drops Secure cookies
    // on plain HTTP LANs; accept the Bearer token via the `Sec-WebSocket-Protocol` request header
    // (`opensolar.v1, opensolar-auth.<token>`) without ever exposing it in a URL query string.
    if let Some(ws_proto) = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
    {
        for proto in ws_proto.split(',') {
            if let Some(tok) = proto.trim().strip_prefix("opensolar-auth.") {
                let trimmed = tok.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// Default-deny allowlist for `/api/` routes.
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
            "/api/v1/auth/setup"
                | "/api/v1/auth/login"
                | "/api/v1/auth/local-password"
                | "/api/v1/auth/logout"
                | "/api/v1/setup/claim"
        );
    }
    if *method == Method::GET || *method == Method::HEAD {
        // Panel firmware OTA files are public on the LAN: panels hold
        // no credentials, the manifest has no secrets, and the panel
        // verifies the RSA-3072 signature before flashing (OTA.md).
        if let Some(rest) = path.strip_prefix("/api/v1/firmware/") {
            if let Some((variant, file)) = rest.split_once('/') {
                return matches!(
                    variant,
                    "slint-p4" | "agc-p4" | "crowpanel-s3" | "crowpanel-s3-small"
                ) && matches!(file, "manifest.json" | "firmware.bin");
            }
            return false;
        }
        return matches!(
            path,
            "/api/v1/health"
                | "/api/v1/auth/status"
                | "/api/v1/auth/google/start"
                | "/api/v1/auth/google/callback"
                | "/api/v1/setup/state"
                | "/api/v1/setup/onboarding-qr.svg"
        );
    }
    false
}

/// Axum middleware enforcing Edge API authentication on all protected routes.
pub async fn require_edge_auth(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request<Body>,
    next: Next,
) -> Response {
    if state.auth.auth_disabled() || is_public_route(req.method(), req.uri().path()) {
        return next.run(req).await;
    }
    let presented = extract_token_from_headers(req.headers());
    // Device tokens are long-lived owner credentials: failed guesses get
    // the same exponential-backoff lockout as password login, per IP.
    if let Some(tok) = presented.as_deref().filter(|t| is_device_token(t)) {
        let ip_key = format!("ip:{}", state.auth.client_ip(peer, req.headers()));
        let keys = [ip_key.as_str(), "edge:device-token"];
        if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(serde_json::json!({
                    "error": format!("Too many failed device-token attempts. Retry in {retry_after}s."),
                    "retry_after_seconds": retry_after,
                })),
            )
                .into_response();
        }
        if state.auth.verify_device_token(tok) {
            state.auth.rate_limiter.record_success(&keys);
            let _ = state
                .auth
                .note_device_token_use(Arc::clone(&state.storage), tok);
            return next.run(req).await;
        }
        state.auth.rate_limiter.record_failure(&keys);
        // Fall through to the generic 401 below (no oracle about which
        // credential type was wrong).
    } else if state.auth.is_request_authenticated(req.headers()) {
        return next.run(req).await;
    }
    // Tailnet identity (opt-in): no credential presented, peer on the
    // tailnet, and `tailscale whois` resolves it to the configured
    // owner login. Checked last so explicit credentials always win.
    if presented.is_none() && state.auth.tailnet_identity_configured() {
        let auth = Arc::clone(&state.auth);
        let peer_ip = peer.ip();
        let is_owner = tokio::task::spawn_blocking(move || auth.verify_tailnet_owner(peer_ip))
            .await
            .unwrap_or(false);
        if is_owner {
            return next.run(req).await;
        }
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
    if matches!(
        norm,
        "http://localhost"
            | "https://localhost"
            | "capacitor://localhost"
            | "http://127.0.0.1"
            | "http://opensolar.local"
    ) || norm.starts_with("http://localhost:")
        || norm.starts_with("http://127.0.0.1:")
        || norm.starts_with("http://opensolar.local:")
    {
        return true;
    }
    // Phase 1: the onboarding QR carries the Pi's LAN IP as well as
    // opensolar.local, and the typed-code fallback is used from a browser
    // opened at that LAN IP — so a plain-http origin on a loopback or
    // RFC1918-private address is allowed too. This does not weaken the
    // auth model: any host on the LAN can already call the API directly
    // (CORS only constrains browsers), and the claim/setup endpoints still
    // require the claim code / bootstrap token / LAN-only checks.
    if let Some(hostport) = norm.strip_prefix("http://") {
        let host = hostport.split(':').next().unwrap_or("");
        if let Ok(ip) = host.parse::<IpAddr>() {
            return is_loopback_or_private_ip(ip);
        }
    }
    false
}

pub async fn get_auth_status(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let auth_disabled = state.auth.auth_disabled();
    let authenticated = auth_disabled || state.auth.is_request_authenticated(&headers);
    let setup_required = !auth_disabled && state.auth.setup_required().await;
    // Lets the UI say whether GUI-only first-boot setup works from this
    // device (local network, while unclaimed) or the user must be
    // on the LAN. `token_file` is kept for API clients; the UI no longer
    // shows it.
    let local_setup_available = state.auth.local_setup_available(peer, &headers).await;
    let mut body = serde_json::json!({
        "auth_enforced": !auth_disabled,
        "setup_required": setup_required,
        "owner_exists": state.auth.owner_exists().await,
        "password_configured": state.auth.password_configured().await,
        "authenticated": authenticated,
        "username": if authenticated {
            Some(state.auth.owner_account().await.map(|o| o.email).unwrap_or_else(|| "admin".to_string()))
        } else { None },
        "google_sign_in_available": state.auth.google_configured().await,
        "local_login_available": state.auth.owner_account().await.is_some() && state.auth.password_configured().await,
        "token_file": state.auth.token_file_path().display().to_string(),
        "local_setup_available": local_setup_available,
        "session_ttl_seconds": SESSION_TTL_SECS,
        // CNSA 2.0 highest-category suite: symmetric/hash applied now,
        // KEM/signature identifiers staged for PQ TLS / passkeys.
        "crypto_suite": {
            "symmetric": CNSA_SYMMETRIC_ALG,
            "hash": CNSA_HASH_ALG,
            "kem_staged": CNSA_KEM_ALG,
            "signature_staged": CNSA_SIGNATURE_ALG,
            "device_credential_version": DEVICE_CREDENTIAL_VERSION,
        },
    });
    // Whether the admin has a second factor is only disclosed to an
    // authenticated caller; the login panel shows its code field on demand.
    if authenticated {
        if let Some(owner) = state.auth.owner_account().await {
            body["owner_email"] = serde_json::json!(owner.email);
            // First Google sign-in done but no offline fallback yet:
            // the UI prompts once to set the local password.
            body["local_password_required"] =
                serde_json::json!(!state.auth.password_configured().await);
        }
        body["paired_device_count"] =
            serde_json::json!(state.auth.list_paired_devices().await.len());
        body["totp_enabled"] = serde_json::json!(state.auth.totp_enabled().await);
        if state.auth.totp_enabled().await {
            body["recovery_codes_remaining"] =
                serde_json::json!(state.auth.recovery_codes_remaining().await);
        }
    }
    Json(body)
}

#[derive(Deserialize)]
pub struct AuthSetupRequest {
    pub password: String,
    #[serde(default)]
    pub bootstrap_token: Option<String>,
}

pub async fn post_auth_setup(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<AuthSetupRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:setup"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many setup attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    let setup_required = state.auth.setup_required().await;
    let header_authed = state.auth.is_request_authenticated(&headers);
    let body_token_ok = req
        .bootstrap_token
        .as_deref()
        .map(|t| state.auth.matches_bootstrap_token(t))
        .unwrap_or(false);
    // GUI-only first-boot path: no token needed when the caller is on the
    // local network while the device is unclaimed (see
    // `local_setup_available`). This is the "open the UI, set a password,
    // done" flow — no terminal, no copied keys.
    let local_setup_ok = state.auth.local_setup_available(peer, &headers).await;

    if setup_required {
        if !header_authed && !body_token_ok && !local_setup_ok {
            state.auth.rate_limiter.record_failure(&keys);
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": format!(
                        "Setting the optional admin password before any owner exists requires the bootstrap admin token from {} (pass bootstrap_token or Authorization: Bearer <token>), or the local network while the device is unclaimed. The normal path needs no password at all: scan the first-run QR to pair your phone.",
                        state.auth.token_file_path().display()
                    )
                })),
            )
                .into_response();
        }
        tracing::info!(
            "First-boot admin setup from {} via {}",
            state.auth.client_ip(peer, &headers),
            if body_token_ok {
                "bootstrap token"
            } else if header_authed {
                "authenticated session"
            } else {
                "local-network GUI setup (no token)"
            }
        );
    } else if !header_authed {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "An owner already exists. Authenticate first (paired device, session, or current password) to set or rotate the optional admin password."
            })),
        )
            .into_response();
    }

    if let Err(e) = state
        .auth
        .set_password(&state.storage, req.password.trim())
        .await
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }

    state.auth.rate_limiter.record_success(&keys);
    build_session_response(&state.auth)
}

#[derive(Deserialize)]
pub struct AuthLoginRequest {
    /// Gmail address for offline local sign-in (owner email + local
    /// fallback password). Omit for the legacy admin-password path.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub token: Option<String>,
    /// 6-digit authenticator code; required when TOTP is enabled.
    #[serde(default)]
    pub totp_code: Option<String>,
}

pub async fn post_auth_login(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<AuthLoginRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:admin"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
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

    let candidate = req
        .token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(&req.password);

    // Offline local sign-in (Gmail + local fallback password) when an
    // email is supplied; otherwise the legacy admin password/bootstrap.
    let credentials_ok = match req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(email) => state.auth.verify_local_login(email, &req.password).await,
        None => state.auth.verify_password_or_bootstrap(candidate).await,
    };
    if !credentials_ok {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid credentials"})),
        )
            .into_response();
    }

    // Second factor: when TOTP is enabled, a password (or bootstrap token)
    // alone is not enough — the 6-digit authenticator code is required too.
    // A single-use recovery code satisfies 2FA the same way (Phase 4 #22):
    // it is consumed on use, and the response says so plus how many codes
    // remain, so the UI can prompt the admin to generate a fresh set.
    let mut used_recovery_code = false;
    if state.auth.totp_enabled().await {
        match req.totp_code.as_deref() {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(code) if state.auth.try_recovery_code(&state.storage, code).await => {
                used_recovery_code = true;
            }
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({"error": "Invalid 2FA code"})),
                )
                    .into_response();
            }
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "2FA TOTP code required",
                        "totp_required": true
                    })),
                )
                    .into_response();
            }
        }
    }

    state.auth.rate_limiter.record_success(&keys);
    if used_recovery_code {
        let remaining = state.auth.recovery_codes_remaining().await;
        build_session_response_extra(
            &state.auth,
            serde_json::json!({
                "used_recovery_code": true,
                "recovery_codes_remaining": remaining,
            }),
        )
    } else {
        build_session_response(&state.auth)
    }
}

/// Rotates an active session token (persists revocation of the previous `jti` and issues a fresh 1h session).
pub async fn post_auth_refresh(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
) -> Response {
    let Some(tok) = extract_token_from_headers(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !state.auth.verify_session_token(&tok) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let auth = Arc::clone(&state.auth);
    let storage = Arc::clone(&state.storage);
    let _ = tokio::task::spawn_blocking(move || auth.revoke_token(&storage, &tok)).await;
    build_session_response(&state.auth)
}

pub async fn post_auth_logout(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
) -> Response {
    if let Some(tok) = extract_token_from_headers(&headers) {
        let auth = Arc::clone(&state.auth);
        let storage = Arc::clone(&state.storage);
        let _ = tokio::task::spawn_blocking(move || auth.revoke_token(&storage, &tok)).await;
    }
    let clear_cookie =
        format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0");
    (
        StatusCode::OK,
        [(header::SET_COOKIE, clear_cookie)],
        Json(serde_json::json!({"ok": true, "authenticated": false})),
    )
        .into_response()
}

// --- Google sign-in (OIDC) + offline local password (Dec 14 2026) ---
//
// Online: "Sign in with Google". Authorization-code flow with PKCE
// (S256), state + nonce, scopes `openid email`. The ID token is
// validated through Google's tokeninfo endpoint (signature, audience,
// issuer, expiry checked by Google) plus our own aud/iss/exp/nonce/
// email_verified checks — no classically-signed JWT is ever stored or
// used as our credential; success mints the usual osp2 session.
// First sign-in creates the owner account (username = Gmail address)
// and the UI then prompts once for a local fallback password.
// Offline: POST /api/v1/auth/login {email, password} against the
// Argon2id hash. Config is entered in Settings → Security (secret
// encrypted on device) with OPENSOLAR_GOOGLE_* env vars as fallback,
// and supports several redirect URIs — the one matching the address
// the UI was opened at is used per flow (docs/auth.md). Unconfigured =
// Google button hidden, everything else unchanged.

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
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

fn random_url_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    B64URL.encode(bytes)
}

fn pkce_challenge(verifier: &str) -> String {
    use sha2::Digest;
    B64URL.encode(Sha256::digest(verifier.as_bytes()))
}

/// Builds the Google authorization URL for one flow (pure; unit-tested).
fn google_authorize_url(
    cfg: &GoogleConfig,
    redirect_uri: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> String {
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        url_encode(&cfg.client_id),
        url_encode(redirect_uri),
        url_encode("openid email"),
        url_encode(state),
        url_encode(nonce),
        url_encode(challenge),
    )
}

/// Validates tokeninfo claims for our client (pure; unit-tested).
/// Returns (email, sub) on success.
fn validate_google_claims(
    claims: &serde_json::Value,
    client_id: &str,
    expected_nonce: &str,
    now_ts: i64,
) -> Result<(String, String)> {
    let get = |k: &str| claims.get(k).and_then(|v| v.as_str()).unwrap_or("");
    if get("aud") != client_id {
        return Err(anyhow!("Google ID token audience mismatch"));
    }
    if !matches!(
        get("iss"),
        "accounts.google.com" | "https://accounts.google.com"
    ) {
        return Err(anyhow!("Google ID token issuer mismatch"));
    }
    let exp: i64 = get("exp").parse().unwrap_or(0);
    if exp <= now_ts {
        return Err(anyhow!("Google ID token expired"));
    }
    if get("nonce") != expected_nonce {
        return Err(anyhow!("Google ID token nonce mismatch"));
    }
    let email_verified = claims
        .get("email_verified")
        .map(|v| v.as_bool().unwrap_or_else(|| v.as_str() == Some("true")))
        .unwrap_or(false);
    if !email_verified {
        return Err(anyhow!("Google account email is not verified"));
    }
    let email = get("email").trim().to_ascii_lowercase();
    let sub = get("sub").trim().to_string();
    if email.is_empty() || !email.contains('@') || sub.is_empty() {
        return Err(anyhow!("Google ID token missing email/sub"));
    }
    Ok((email, sub))
}

fn google_error_redirect(message: &str) -> Response {
    (
        StatusCode::FOUND,
        [(
            header::LOCATION,
            format!("/?auth_error={}", url_encode(message)),
        )],
    )
        .into_response()
}

pub async fn get_google_start(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    // Public endpoint: bound sign-in starts per IP and globally so a
    // flood cannot fill the pending-flow map (Phase 0.1, audit 1.9).
    let ip_key = format!("ip-google:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:google-start"];
    if let Err(retry_after) = state.auth.rate_limiter.check_attempt(
        &keys,
        GOOGLE_START_MAX_PER_MIN,
        StdDuration::from_secs(60),
    ) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many Google sign-in attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    let Some(cfg) = state.auth.google_config().await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "error": "Google sign-in is not configured on this daemon (Settings → Security, or see docs/auth.md)"
            })),
        )
            .into_response();
    };
    // Several redirect URIs may be configured (tailnet / localhost /
    // LAN): use the one matching the address this request came in on.
    let Some(redirect_uri) = cfg.select_redirect_uri(&headers) else {
        return google_error_redirect(
            "Google sign-in is not set up for this address — open the UI at a configured address, or add this address's redirect URI in Settings → Security (and in Google Cloud Console)",
        );
    };
    let flow_state = random_url_token();
    let nonce = random_url_token();
    let verifier = random_url_token();
    let challenge = pkce_challenge(&verifier);
    {
        let mut pending = state.auth.google_pending.lock().unwrap();
        let now = Utc::now().timestamp();
        if !google_pending_insert(
            &mut pending,
            flow_state.clone(),
            (
                nonce.clone(),
                verifier,
                redirect_uri.clone(),
                now + GOOGLE_PENDING_TTL_SECS,
            ),
            now,
        ) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, "60")],
                Json(serde_json::json!({
                    "error": "Too many Google sign-in flows in progress. Retry in 60s.",
                    "retry_after_seconds": 60,
                })),
            )
                .into_response();
        }
    }
    (
        StatusCode::FOUND,
        [(
            header::LOCATION,
            google_authorize_url(&cfg, &redirect_uri, &flow_state, &nonce, &challenge),
        )],
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct GoogleConfigRequest {
    pub client_id: String,
    /// Omit/blank to keep the previously saved secret.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// One URI per entry (the UI sends its textarea lines split).
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub allowed_email: Option<String>,
}

/// Settings → Security: read the Google config (never the secret).
/// Admin-gated like the TOTP routes: not in the public allowlist, so
/// `require_edge_auth` demands an owner credential (session, paired
/// device, or tailnet owner) — the single-admin RBAC used throughout.
pub async fn get_google_config(State(state): State<Arc<SharedState>>) -> Response {
    Json(serde_json::json!(state.auth.google_config_info().await)).into_response()
}

/// Save the Google config from Settings; effective immediately.
pub async fn put_google_config(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<GoogleConfigRequest>,
) -> Response {
    // Accept comma/newline-joined entries too, not just one per element.
    let redirect_uris: Vec<String> = req
        .redirect_uris
        .iter()
        .flat_map(|entry| parse_redirect_uri_list(entry))
        .collect();
    match state
        .auth
        .save_google_config(
            &state.storage,
            &req.client_id,
            req.client_secret.as_deref(),
            &redirect_uris,
            req.allowed_email.as_deref(),
        )
        .await
    {
        Ok(info) => Json(serde_json::json!({"ok": true, "config": info})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

/// Clear the saved Google config (env fallback, if any, takes over).
pub async fn delete_google_config(State(state): State<Arc<SharedState>>) -> Response {
    match state.auth.clear_google_config(&state.storage).await {
        Ok(info) => Json(serde_json::json!({"ok": true, "config": info})).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub struct GoogleCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

pub async fn get_google_callback(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<GoogleCallbackQuery>,
) -> Response {
    if let Some(err) = q.error.as_deref().filter(|e| !e.is_empty()) {
        return google_error_redirect(&format!("Google sign-in cancelled or failed ({err})"));
    }
    let (Some(code), Some(flow_state)) = (q.code, q.state) else {
        return google_error_redirect("Google sign-in callback missing code/state");
    };
    let Some(cfg) = state.auth.google_config().await else {
        return google_error_redirect("Google sign-in is not configured on this daemon");
    };
    let pending = state
        .auth
        .google_pending
        .lock()
        .unwrap()
        .remove(&flow_state);
    let Some((nonce, verifier, redirect_uri, exp)) = pending else {
        return google_error_redirect("Google sign-in session expired — try again");
    };
    if exp <= Utc::now().timestamp() {
        return google_error_redirect("Google sign-in session expired — try again");
    }
    // The redirect URI pinned at flow start must still be configured
    // (config may have been edited mid-flow), and when the callback
    // arrives on a *different configured* address than the flow started
    // on, refuse — a code minted for one origin must not be redeemed
    // through another. An unconfigured callback host (proxy rewriting
    // Host) is tolerated: state + PKCE still bind the flow.
    if !cfg.redirect_uris.contains(&redirect_uri) {
        return google_error_redirect(
            "Google sign-in redirect URI is no longer configured — try again",
        );
    }
    if let Some(callback_uri) = cfg.select_redirect_uri(&headers) {
        if callback_uri != redirect_uri {
            return google_error_redirect(
                "Google sign-in returned on a different address than it started — try again",
            );
        }
    }

    // Exchange the code (PKCE verifier proves this daemon started it).
    // Phase 1.2: shared client, per-request timeout.
    let http = opensolar_core::shared_http_client();
    let token_res = http
        .post("https://oauth2.googleapis.com/token")
        .timeout(StdDuration::from_secs(15))
        .form(&[
            ("code", code.as_str()),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await;
    let token_body: serde_json::Value = match token_res {
        Ok(res) if res.status().is_success() => match res.json().await {
            Ok(v) => v,
            Err(e) => {
                return google_error_redirect(&format!("Google token response unreadable: {e}"))
            }
        },
        Ok(res) => {
            return google_error_redirect(&format!(
                "Google token exchange failed (HTTP {}) — check client secret and redirect URI",
                res.status()
            ))
        }
        Err(e) => {
            return google_error_redirect(&format!(
                "Could not reach Google (offline?): {e}. Use local sign-in instead."
            ))
        }
    };
    let Some(id_token) = token_body.get("id_token").and_then(|v| v.as_str()) else {
        return google_error_redirect("Google did not return an ID token");
    };
    // Validate signature/audience/expiry with Google, then our checks.
    let claims: serde_json::Value = match http
        .get("https://oauth2.googleapis.com/tokeninfo")
        .timeout(StdDuration::from_secs(15))
        .query(&[("id_token", id_token)])
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => match res.json().await {
            Ok(v) => v,
            Err(e) => return google_error_redirect(&format!("Google validation unreadable: {e}")),
        },
        Ok(res) => {
            return google_error_redirect(&format!(
                "Google rejected the ID token (HTTP {})",
                res.status()
            ))
        }
        Err(e) => return google_error_redirect(&format!("Could not reach Google: {e}")),
    };
    let (email, sub) =
        match validate_google_claims(&claims, &cfg.client_id, &nonce, Utc::now().timestamp()) {
            Ok(v) => v,
            Err(e) => return google_error_redirect(&e.to_string()),
        };

    // First claim: only from LAN/tailnet, or when an allowlist email is
    // configured (then only that account can ever claim).
    let first_claim_allowed = cfg.allowed_email.is_some()
        || state.auth.is_local_request(peer, &headers)
        || EdgeAuthManager::is_tailnet_ip(peer.ip());
    let created = match state
        .auth
        .claim_or_verify_google_owner(&state.storage, &email, &sub, first_claim_allowed)
        .await
    {
        Ok(created) => created,
        Err(e) => return google_error_redirect(&e.to_string()),
    };
    if created {
        tracing::info!("Owner account created from first Google sign-in ({email})");
    }
    let needs_local_password = !state.auth.password_configured().await;
    match state.auth.issue_session_token() {
        Ok((token, _)) => {
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={SESSION_TTL_SECS}"
            );
            // Fragment carries the bearer token to the SPA (never sent to
            // a server or logged); the app stores it and strips the hash.
            let location = format!(
                "/?auth=google{}#osp_token={}",
                if needs_local_password {
                    "&set_local_password=1"
                } else {
                    ""
                },
                url_encode(&token)
            );
            (
                StatusCode::FOUND,
                [(header::LOCATION, location), (header::SET_COOKIE, cookie)],
            )
                .into_response()
        }
        Err(e) => google_error_redirect(&format!("Session issue failed: {e}")),
    }
}

#[derive(Deserialize)]
pub struct LocalPasswordRequest {
    pub password: String,
}

/// Sets the offline local fallback password. Authenticated only (the
/// session minted by Google sign-in, a paired device, or the current
/// password session) — this is the one-time prompt after first Google
/// sign-in, and the rotation path later. Rotates the session epoch like
/// any password set, so the response carries a fresh session.
pub async fn post_local_password(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Json(req): Json<LocalPasswordRequest>,
) -> Response {
    if !state.auth.is_request_authenticated(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Sign in first (Google or local) to set the local password"})),
        )
            .into_response();
    }
    if let Err(e) = state
        .auth
        .set_password(&state.storage, req.password.trim())
        .await
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    build_session_response(&state.auth)
}

/// TOTP enrolment, step 1: generate a secret + otpauth URI + QR code SVG.
/// Requires an authenticated admin session (these routes are NOT in the
/// public allowlist, so `require_edge_auth` guards them). Nothing is
/// activated here — the secret only goes live after `post_auth_totp_enable`
/// verifies a code from the authenticator app.
pub async fn post_auth_totp_setup(State(state): State<Arc<SharedState>>) -> Response {
    if state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            })),
        )
            .into_response();
    }
    match state.auth.start_totp_enrolment().await {
        Ok((secret, otpauth_uri, qr_svg)) => Json(serde_json::json!({
            "secret": secret,
            "otpauth_uri": otpauth_uri,
            "qr_svg": qr_svg,
            "totp_enabled": false,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub struct TotpEnableRequest {
    pub code: String,
}

pub(crate) fn session_cookie_header(token: &str) -> String {
    format!(
        "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_TTL_SECS}"
    )
}

pub async fn post_auth_totp_enable(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpEnableRequest>,
) -> Response {
    if state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            })),
        )
            .into_response();
    }
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:totp"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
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
    match state
        .auth
        .confirm_totp_enrolment(&state.storage, &req.code)
        .await
    {
        Ok(Some(recovery_codes)) => {
            state.auth.rate_limiter.record_success(&keys);
            // Enabling TOTP rotates the session epoch, which invalidates the
            // session used for this call — issue a fresh session token AND
            // update the __Host-osp_session cookie so both Bearer and cookie
            // clients stay authenticated seamlessly.
            // The recovery codes are returned here exactly once: the UI must
            // show them and make the admin save them before moving on —
            // there is no other way to see them again.
            match state.auth.issue_session_token() {
                Ok((token, expires_at)) => (
                    StatusCode::OK,
                    [(header::SET_COOKIE, session_cookie_header(&token))],
                    Json(serde_json::json!({
                        "ok": true,
                        "totp_enabled": true,
                        "token": token,
                        "expires_at": expires_at,
                        "recovery_codes": recovery_codes,
                    })),
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error": e.to_string()})),
                )
                    .into_response(),
            }
        }
        Ok(None) => {
            state.auth.rate_limiter.record_failure(&keys);
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "Invalid 6-digit TOTP code"})),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub struct TotpDisableRequest {
    pub password: String,
}

pub async fn post_auth_totp_disable(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpDisableRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:totp-disable"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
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
    match state.auth.disable_totp(&state.storage, &req.password).await {
        Ok(()) => {
            state.auth.rate_limiter.record_success(&keys);
            // Same session-rotation deal as enable: hand back a fresh token + Set-Cookie.
            match state.auth.issue_session_token() {
                Ok((token, expires_at)) => (
                    StatusCode::OK,
                    [(header::SET_COOKIE, session_cookie_header(&token))],
                    Json(serde_json::json!({
                        "ok": true,
                        "totp_enabled": false,
                        "token": token,
                        "expires_at": expires_at,
                    })),
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error": e.to_string()})),
                )
                    .into_response(),
            }
        }
        Err(e) => {
            state.auth.rate_limiter.record_failure(&keys);
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response()
        }
    }
}

/// Recovery codes, list: which codes exist and which have been used (by
/// suffix only — never a hash or a raw code). Authenticated-only; 404-style
/// empty when TOTP is off rather than an error, so Settings can render one
/// panel for both states.
pub async fn get_totp_recovery_codes(State(state): State<Arc<SharedState>>) -> Response {
    let totp_enabled = state.auth.totp_enabled().await;
    let codes = if totp_enabled {
        state.auth.list_recovery_codes().await
    } else {
        Vec::new()
    };
    let remaining = codes.iter().filter(|c| c.used_at.is_none()).count();
    Json(serde_json::json!({
        "totp_enabled": totp_enabled,
        "total": codes.len(),
        "remaining": remaining,
        "codes": codes,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct TotpRecoveryRegenerateRequest {
    pub password: String,
}

/// Recovery codes, regenerate: replaces the whole set with a fresh one and
/// returns the raw codes exactly once. Requires the current admin password
/// — a stolen session alone must not be able to burn the owner's only
/// recovery path — and TOTP to be enabled.
pub async fn post_totp_recovery_codes_regenerate(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TotpRecoveryRegenerateRequest>,
) -> Response {
    if !state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error": "TOTP 2FA is not enabled"})),
        )
            .into_response();
    }
    if !state.auth.verify_admin_password(&req.password).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid admin password"})),
        )
            .into_response();
    }
    match state.auth.generate_recovery_codes(&state.storage).await {
        Ok(codes) => Json(serde_json::json!({
            "ok": true,
            "codes": codes,
            "remaining": codes.len(),
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub struct TotpRecoveryRevokeRequest {
    pub password: String,
    /// Revoke one code by id; omit to revoke the whole set.
    #[serde(default)]
    pub code_id: Option<String>,
}

/// Recovery codes, revoke: one code by id, or the whole set when `code_id`
/// is omitted. Requires the current admin password, same reasoning as
/// regenerate.
pub async fn post_totp_recovery_codes_revoke(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TotpRecoveryRevokeRequest>,
) -> Response {
    if !state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error": "TOTP 2FA is not enabled"})),
        )
            .into_response();
    }
    if !state.auth.verify_admin_password(&req.password).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid admin password"})),
        )
            .into_response();
    }
    let result = match req.code_id.as_deref() {
        Some(id) => state
            .auth
            .revoke_recovery_code(&state.storage, id)
            .await
            .map(|removed| (removed, "code")),
        None => state
            .auth
            .revoke_all_recovery_codes(&state.storage)
            .await
            .map(|()| (true, "all")),
    };
    match result {
        Ok((true, _)) => {
            let remaining = state.auth.recovery_codes_remaining().await;
            Json(serde_json::json!({"ok": true, "remaining": remaining})).into_response()
        }
        Ok((false, _)) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "Recovery code not found"})),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

fn build_session_response(auth: &EdgeAuthManager) -> Response {
    build_session_response_extra(auth, serde_json::json!({}))
}

/// `build_session_response` with extra top-level JSON fields merged in
/// (e.g. `used_recovery_code` on a recovery-code login).
fn build_session_response_extra(auth: &EdgeAuthManager, extra: serde_json::Value) -> Response {
    match auth.issue_session_token() {
        Ok((token, expires_at)) => {
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_TTL_SECS}"
            );
            let mut body = serde_json::json!({
                "ok": true,
                "authenticated": true,
                "username": "admin",
                "token": token,
                "expires_at": expires_at,
                "ttl_seconds": SESSION_TTL_SECS,
            });
            if let (Some(obj), serde_json::Value::Object(extra_obj)) = (body.as_object_mut(), extra)
            {
                obj.extend(extra_obj);
            }
            (StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(body)).into_response()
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

        // Issue a session before password setup, then set password -> epoch rotates & invalidates old session
        let (pre_pw_tok, _) = mgr.issue_session_token().unwrap();
        assert!(mgr.verify_session_token(&pre_pw_tok));

        mgr.set_password(&storage, "OffGridSolar2026!")
            .await
            .unwrap();
        assert!(!mgr.setup_required().await);
        assert!(
            !mgr.verify_session_token(&pre_pw_tok),
            "Password change must revoke previously issued sessions via epoch rotation"
        );
        // Once admin password is set (and no env pin), on-disk bootstrap token retires
        assert!(
            !mgr.matches_bootstrap_token(mgr.bootstrap_token()),
            "Bootstrap token must expire after admin password setup"
        );
        assert!(mgr.verify_password_or_bootstrap("OffGridSolar2026!").await);
        assert!(!mgr.verify_password_or_bootstrap("WrongPassword123").await);

        // Issue and verify signed session token; reject tampered token; revoke jti immediately
        let (tok, _) = mgr.issue_session_token().unwrap();
        assert!(mgr.verify_session_token(&tok));
        assert!(!mgr.verify_session_token(&format!("{tok}tamper")));
        mgr.revoke_token(&storage, &tok);
        assert!(
            !mgr.verify_session_token(&tok),
            "Revoked jti must be rejected immediately"
        );

        // Restart EdgeAuthManager against same SQLite DB: revoked token must STAY revoked!
        let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(
            !mgr_restarted.verify_session_token(&tok),
            "Revoked jti must persist across Edge restart"
        );

        // X-Forwarded-For / X-Real-IP are ignored unless direct peer IP is in trusted_proxies
        let direct_peer: SocketAddr = "192.168.1.50:54321".parse().unwrap();
        let mut spoofed = HeaderMap::new();
        spoofed.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.99"));
        spoofed.insert("x-real-ip", HeaderValue::from_static("203.0.113.88"));
        assert_eq!(
            resolve_client_ip(direct_peer, &spoofed, &[]),
            "192.168.1.50",
            "Untrusted direct peer must NOT be able to spoof X-Forwarded-For"
        );
        let proxy_peer: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let trusted = vec!["127.0.0.1".parse::<IpAddr>().unwrap()];
        assert_eq!(
            resolve_client_ip(proxy_peer, &spoofed, &trusted),
            "203.0.113.99",
            "Configured trusted proxy peer should honor X-Forwarded-For"
        );

        // Rate limiter locks out after 5 failures
        let rl = AuthRateLimiter::default();
        for _ in 0..5 {
            assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_ok());
            rl.record_failure(&["ip:1.2.3.4", "edge:admin"]);
        }
        assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_err());
        rl.record_success(&["ip:1.2.3.4", "edge:admin"]);
        assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_ok());

        // Verify default-deny route policy
        assert!(is_public_route(&Method::GET, "/api/v1/health"));
        assert!(!is_public_route(&Method::GET, "/api/v1/metrics"));
        assert!(!is_public_route(&Method::PUT, "/api/v1/config"));
        assert!(!is_public_route(&Method::GET, "/api/v1/config"));
        assert!(!is_public_route(&Method::POST, "/api/v1/settings/write"));
        assert!(!is_public_route(&Method::POST, "/api/v1/sys/ota/apply"));
        // Google config (Settings) is admin-gated on every method.
        assert!(!is_public_route(&Method::GET, "/api/v1/auth/google/config"));
        assert!(!is_public_route(&Method::PUT, "/api/v1/auth/google/config"));
        assert!(!is_public_route(
            &Method::DELETE,
            "/api/v1/auth/google/config"
        ));
        // Panel firmware files: public GET for known variants only.
        assert!(is_public_route(
            &Method::GET,
            "/api/v1/firmware/slint-p4/manifest.json"
        ));
        assert!(is_public_route(
            &Method::GET,
            "/api/v1/firmware/crowpanel-s3/firmware.bin"
        ));
        assert!(!is_public_route(
            &Method::POST,
            "/api/v1/firmware/slint-p4/firmware.bin"
        ));
        assert!(!is_public_route(
            &Method::GET,
            "/api/v1/firmware/unknown/firmware.bin"
        ));
        assert!(!is_public_route(
            &Method::GET,
            "/api/v1/firmware/slint-p4/other.txt"
        ));
        assert!(!is_public_route(&Method::GET, "/api/v1/sys/ota/check"));
        assert!(!is_public_route(
            &Method::GET,
            "/api/v1/offgrid/backup/download"
        ));
        assert!(!is_public_route(
            &Method::POST,
            "/api/v1/sys/wifi/provision"
        ));
        assert!(!is_public_route(
            &Method::POST,
            "/api/v1/offgrid/ags/command"
        ));
        assert!(!is_public_route(&Method::GET, "/api/v1/ws/stream"));
        // TOTP enrolment/management is authenticated-only, never public.
        assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/setup"));
        assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/enable"));
        assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/disable"));
        // Recovery-code management is authenticated-only, never public.
        assert!(!is_public_route(
            &Method::GET,
            "/api/v1/auth/totp/recovery-codes"
        ));
        assert!(!is_public_route(
            &Method::POST,
            "/api/v1/auth/totp/recovery-codes/regenerate"
        ));
        assert!(!is_public_route(
            &Method::POST,
            "/api/v1/auth/totp/recovery-codes/revoke"
        ));

        // Verify strict CORS defaults
        assert!(is_allowed_default_origin("http://localhost:5173"));
        assert!(is_allowed_default_origin("http://opensolar.local:8080"));
        assert!(!is_allowed_default_origin("https://evil.example"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn local_setup_available_loopback_only_first_boot() {
        let dir = std::env::temp_dir().join(format!("osp_local_setup_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr.setup_required().await);

        // GUI-only first-boot setup: loopback / RFC1918 / link-local only,
        // never the public internet — and X-Forwarded-For must not be able
        // to spoof it from an untrusted peer.
        for ip in [
            "127.0.0.1",
            "::1",
            "192.168.1.50",
            "10.0.0.5",
            "172.16.0.9",
            "172.31.255.255",
            "169.254.10.20",
            "fe80::1",
        ] {
            assert!(
                is_loopback_or_private_ip(ip.parse().unwrap()),
                "{ip} must count as local"
            );
        }
        for ip in ["8.8.8.8", "203.0.113.99", "172.32.0.1", "1.1.1.1"] {
            assert!(
                !is_loopback_or_private_ip(ip.parse().unwrap()),
                "{ip} must NOT count as local"
            );
        }

        // Token-free local setup is available on first boot from direct loopback…
        let loopback: SocketAddr = "127.0.0.1:54321".parse().unwrap();
        let empty = HeaderMap::new();
        assert!(mgr.local_setup_available(loopback, &empty).await);
        // …but not from a public IP, even if it spoofs X-Forwarded-For…
        let public_peer: SocketAddr = "203.0.113.99:54321".parse().unwrap();
        let mut spoofed_local = HeaderMap::new();
        spoofed_local.insert("x-forwarded-for", HeaderValue::from_static("127.0.0.1"));
        assert!(!mgr.local_setup_available(public_peer, &spoofed_local).await);
        // …and a loopback/private peer carrying proxy forwarding headers when NOT in
        // OPENSOLAR_TRUSTED_PROXIES MUST fail closed (prevents public internet takeover
        // behind an unconfigured local Caddy/nginx/Docker reverse proxy).
        let mut proxied_public = HeaderMap::new();
        proxied_public.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.99"));
        assert!(
            !mgr.local_setup_available(loopback, &proxied_public).await,
            "Unconfigured reverse proxy on loopback forwarding X-Forwarded-For must fail closed"
        );
        let mut forwarded_hdr = HeaderMap::new();
        forwarded_hdr.insert("forwarded", HeaderValue::from_static("for=203.0.113.99"));
        assert!(
            !mgr.local_setup_available(loopback, &forwarded_hdr).await,
            "Unconfigured reverse proxy forwarding RFC 7239 Forwarded header must fail closed"
        );

        // Once the password is set, the local-setup window closes for good.
        mgr.set_password(&storage, "LocalSetupDone2026!")
            .await
            .unwrap();
        assert!(!mgr.local_setup_available(loopback, &empty).await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn edge_totp_enrol_verify_enable_disable_and_persist() {
        let dir = std::env::temp_dir().join(format!("osp_totp_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        mgr.set_password(&storage, "TotpAdmin2026!").await.unwrap();
        assert!(!mgr.totp_enabled().await);
        assert!(!mgr.verify_totp_code("123456").await);

        // Confirm with no enrolment in progress is an error, not a silent no-op.
        assert!(mgr
            .confirm_totp_enrolment(&storage, "123456")
            .await
            .is_err());

        // Start enrolment: 32-char Base32 secret, otpauth URI, real QR SVG.
        let (secret, uri, qr_svg) = mgr.start_totp_enrolment().await.unwrap();
        assert_eq!(secret.len(), 32);
        assert!(uri.starts_with("otpauth://totp/OpenSolarPi:admin?secret="));
        assert!(uri.contains("&issuer=OpenSolarPi"));
        assert!(qr_svg.contains("<svg"));
        assert!(qr_svg.contains("</svg>"));

        // Wrong code must not enable; enrolment stays open for a retry.
        let step = (Utc::now().timestamp().max(0) as u64) / 30;
        let enrol_code = totp_code_for_step(&secret, step - 1).unwrap();
        let next_code = totp_code_for_step(&secret, step).unwrap();
        let mut wrong = enrol_code.as_bytes().to_vec();
        wrong[5] = if wrong[5] == b'0' { b'1' } else { b'0' };
        let wrong_code = String::from_utf8(wrong).unwrap();
        assert!(mgr
            .confirm_totp_enrolment(&storage, &wrong_code)
            .await
            .unwrap()
            .is_none());
        assert!(!mgr.totp_enabled().await);

        // Correct code enables and rotates session epoch; replaying the exact same step fails,
        // while the next step verifies cleanly.
        let (tok_before, _) = mgr.issue_session_token().unwrap();
        let recovery_codes = mgr
            .confirm_totp_enrolment(&storage, &enrol_code)
            .await
            .unwrap()
            .expect("Enabling TOTP must return the fresh recovery codes");
        assert_eq!(recovery_codes.len(), RECOVERY_CODE_COUNT);
        assert!(mgr.totp_enabled().await);
        assert!(!mgr.verify_session_token(&tok_before));
        assert!(
            !mgr.verify_totp_code(&enrol_code).await,
            "Replaying the TOTP code already used at enrolment must be rejected"
        );
        assert!(mgr.verify_totp_code(&next_code).await);
        assert!(
            !mgr.verify_totp_code(&next_code).await,
            "Replaying an already-consumed TOTP code at the same 30s step must be rejected"
        );
        assert!(!mgr.verify_totp_code(&wrong_code).await);
        assert!(!mgr.verify_totp_code("abcdef").await);

        // Attempting to re-enrol while TOTP is already active MUST be rejected so a stolen
        // session cannot silently overwrite the owner's 2FA secret without the password.
        assert!(
            mgr.start_totp_enrolment().await.is_err(),
            "Must refuse TOTP re-enrolment while 2FA is already enabled"
        );

        // Disable needs the real password: wrong password fails, right one works.
        assert!(mgr.disable_totp(&storage, "NotThePassword1").await.is_err());
        assert!(mgr.totp_enabled().await);
        mgr.disable_totp(&storage, "TotpAdmin2026!").await.unwrap();
        assert!(!mgr.totp_enabled().await);
        assert!(!mgr.verify_totp_code(&next_code).await);

        // Enabled state survives a restart via SQLite KV: re-enable, reload.
        let (secret3, _, _) = mgr.start_totp_enrolment().await.unwrap();
        let step3 = (Utc::now().timestamp().max(0) as u64) / 30;
        let code3 = totp_code_for_step(&secret3, step3).unwrap();
        let codes3 = mgr
            .confirm_totp_enrolment(&storage, &code3)
            .await
            .unwrap()
            .expect("Re-enabling TOTP must return recovery codes");
        assert_eq!(codes3.len(), RECOVERY_CODE_COUNT);
        // The encrypted secret (not plaintext) is what is stored now.
        let enc_kv = storage.load_kv(TOTP_SECRET_ENC_KV_KEY).unwrap().unwrap();
        assert!(enc_kv.starts_with("v2.aes-256-gcm."));
        assert!(!enc_kv.contains(&secret3));
        assert_eq!(
            storage
                .load_kv(TOTP_SECRET_KV_KEY)
                .unwrap()
                .unwrap_or_default(),
            "",
            "No plaintext TOTP secret may remain in the KV store"
        );
        // A recovery code from the fresh set satisfies 2FA once, then dies.
        assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);
        assert!(mgr.try_recovery_code(&storage, &codes3[0]).await);
        assert_eq!(
            mgr.recovery_codes_remaining().await,
            RECOVERY_CODE_COUNT - 1
        );
        assert!(!mgr.try_recovery_code(&storage, &codes3[0]).await);
        let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr_restarted.totp_enabled().await);
        assert!(mgr_restarted.verify_totp_code(&code3).await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bootstrap_token_rotates_while_unclaimed_never_bricks() {
        let dir = std::env::temp_dir().join(format!("osp_boot_ttl_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();

        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        let tok = mgr.bootstrap_token().to_string();
        assert!(mgr.matches_bootstrap_token(&tok));

        // Backdate the persisted creation timestamp past the 24h
        // rotation interval (demo daemon left unclaimed): on restart
        // the token ROTATES — old copy dies, fresh token on disk
        // works, setup is not bricked.
        let expired_ts = Utc::now().timestamp() - (BOOTSTRAP_TOKEN_TTL_SECS + 3600);
        storage
            .save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &expired_ts.to_string())
            .unwrap();
        let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        let fresh = reloaded.bootstrap_token().to_string();
        assert_ne!(fresh, tok, "stale unclaimed bootstrap token must rotate");
        assert!(!reloaded.matches_bootstrap_token(&tok));
        assert!(reloaded.matches_bootstrap_token(&fresh));
        // Timestamp renewed: another restart keeps the fresh token.
        let again = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert_eq!(again.bootstrap_token(), fresh);
        assert!(again.matches_bootstrap_token(&fresh));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unclaimed_setup_never_expires_but_closes_once_owned() {
        let dir = std::env::temp_dir().join(format!("osp_unclaimed_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        // Device first booted long ago, never claimed.
        storage
            .save_kv(
                BOOTSTRAP_CREATED_AT_KV_KEY,
                &(Utc::now().timestamp() - 30 * 24 * 3600).to_string(),
            )
            .unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        let loopback: SocketAddr = "127.0.0.1:54321".parse().unwrap();
        let empty = HeaderMap::new();
        assert!(mgr.setup_required().await);
        assert!(
            mgr.local_setup_available(loopback, &empty).await,
            "token-free local setup must survive past 24h while unclaimed"
        );
        assert!(mgr.matches_bootstrap_token(mgr.bootstrap_token()));
        // Once an owner exists both paths close for good.
        mgr.set_password(&storage, "ClaimedAtLast2026!")
            .await
            .unwrap();
        assert!(!mgr.local_setup_available(loopback, &empty).await);
        assert!(!mgr.matches_bootstrap_token(mgr.bootstrap_token()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_source_tailnet_rules() {
        use EdgeAuthManager as A;
        // LAN always; public never.
        assert!(A::claim_source_allowed(true, false, true, None));
        assert!(!A::claim_source_allowed(false, false, false, None));
        assert!(!A::claim_source_allowed(false, false, false, Some(true)));
        // Tailnet, no owner login configured: claim while unclaimed
        // only — re-pair after claiming stays LAN/whois-gated.
        assert!(A::claim_source_allowed(false, true, false, None));
        assert!(!A::claim_source_allowed(false, true, true, None));
        // Owner login configured: whois verdict decides, both ways.
        assert!(A::claim_source_allowed(false, true, false, Some(true)));
        assert!(A::claim_source_allowed(false, true, true, Some(true)));
        assert!(!A::claim_source_allowed(false, true, false, Some(false)));
        assert!(!A::claim_source_allowed(false, true, true, Some(false)));
    }

    /// Phase 4 #22: recovery codes — generation, verification, single-use
    /// invalidation, wrong-code rejection, revoke, and regenerate.
    #[tokio::test]
    async fn totp_recovery_codes_generate_verify_single_use_and_reject_wrong() {
        let dir = std::env::temp_dir().join(format!("osp_recovery_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        mgr.set_password(&storage, "RecoveryAdmin2026!")
            .await
            .unwrap();

        // No recovery path before TOTP is on: codes cannot be used or listed.
        assert!(!mgr.try_recovery_code(&storage, "AAAA-BBBB-CCCC").await);
        assert_eq!(mgr.recovery_codes_remaining().await, 0);
        assert!(mgr.list_recovery_codes().await.is_empty());

        // Enable TOTP: a fresh set of 10 codes is minted with it.
        let (secret, _, _) = mgr.start_totp_enrolment().await.unwrap();
        let step = (Utc::now().timestamp().max(0) as u64) / 30;
        let code = totp_code_for_step(&secret, step).unwrap();
        let codes = mgr
            .confirm_totp_enrolment(&storage, &code)
            .await
            .unwrap()
            .expect("Enabling TOTP must return recovery codes");
        assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
        let mut unique: Vec<&String> = codes.iter().collect();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), RECOVERY_CODE_COUNT, "Codes must be unique");
        for c in &codes {
            assert_eq!(c.len(), 14, "Displayed as XXXX-XXXX-XXXX: {c}");
            assert_eq!(&c[4..5], "-");
            assert_eq!(&c[9..10], "-");
        }
        assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);

        // Only hashes are stored: the raw KV must not contain any raw code.
        let raw_kv = storage
            .load_kv(TOTP_RECOVERY_CODES_KV_KEY)
            .unwrap()
            .unwrap();
        for c in &codes {
            assert!(
                !raw_kv.contains(c.as_str()),
                "Raw code must never be stored"
            );
            assert!(
                !raw_kv.contains(&c.replace('-', "")),
                "Raw code must never be stored"
            );
        }
        // The list view exposes suffixes + used state, never hashes.
        let listed = mgr.list_recovery_codes().await;
        assert_eq!(listed.len(), RECOVERY_CODE_COUNT);
        assert!(listed.iter().all(|c| c.used_at.is_none()));
        assert_eq!(listed[0].suffix, codes[0][10..14].to_string());

        // Wrong / malformed codes are rejected and burn nothing.
        assert!(!mgr.try_recovery_code(&storage, "AAAA-BBBB-CCCC").await);
        assert!(!mgr.try_recovery_code(&storage, "123456").await);
        assert!(!mgr.try_recovery_code(&storage, "").await);
        assert!(!mgr.try_recovery_code(&storage, "XXXX-XXXX-XXXX").await);
        assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);

        // A code verifies once — also in lowercase and without dashes —
        // and is then dead, even in its original display form.
        let first = codes[0].clone();
        assert!(
            mgr.try_recovery_code(&storage, &first.to_ascii_lowercase())
                .await
        );
        assert_eq!(
            mgr.recovery_codes_remaining().await,
            RECOVERY_CODE_COUNT - 1
        );
        assert!(!mgr.try_recovery_code(&storage, &first).await);
        assert!(
            !mgr.try_recovery_code(&storage, &first.replace('-', ""))
                .await
        );
        // Single-use survives a restart (persisted used_at).
        let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(!reloaded.try_recovery_code(&storage, &first).await);
        assert_eq!(
            reloaded.recovery_codes_remaining().await,
            RECOVERY_CODE_COUNT - 1
        );
        // A second, still-unused code works on the reloaded manager.
        assert!(reloaded.try_recovery_code(&storage, &codes[1]).await);

        // Revoke one code by id: it dies, the rest survive. Records are
        // stored in generation order, so list index i is codes[i].
        let listed = reloaded.list_recovery_codes().await;
        let victim_idx = listed
            .iter()
            .position(|c| c.used_at.is_none())
            .expect("an unused code must remain");
        let victim = listed[victim_idx].clone();
        let victim_code = codes[victim_idx].clone();
        assert!(reloaded
            .revoke_recovery_code(&storage, &victim.id)
            .await
            .unwrap());
        assert!(!reloaded
            .revoke_recovery_code(&storage, &victim.id)
            .await
            .unwrap());
        assert!(!reloaded.try_recovery_code(&storage, &victim_code).await);

        // Regenerate replaces the whole set: every old code dies, the new
        // set is fresh, and disabling TOTP wipes the codes entirely.
        let fresh = reloaded.generate_recovery_codes(&storage).await.unwrap();
        assert_eq!(fresh.len(), RECOVERY_CODE_COUNT);
        assert_eq!(
            reloaded.recovery_codes_remaining().await,
            RECOVERY_CODE_COUNT
        );
        for c in &codes {
            assert!(!reloaded.try_recovery_code(&storage, c).await);
        }
        assert!(reloaded.try_recovery_code(&storage, &fresh[0]).await);
        reloaded
            .disable_totp(&storage, "RecoveryAdmin2026!")
            .await
            .unwrap();
        assert_eq!(reloaded.recovery_codes_remaining().await, 0);
        assert!(reloaded.list_recovery_codes().await.is_empty());
        assert!(!reloaded.try_recovery_code(&storage, &fresh[1]).await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 4 #22: the TOTP secret is encrypted at rest (round-trip,
    /// tamper/wrong-key rejection) and a legacy plaintext secret stored by
    /// an older build is migrated on startup without breaking the setup.
    #[tokio::test]
    async fn totp_secret_encrypted_at_rest_and_legacy_plaintext_migrates() {
        // Round-trip + tamper resistance of the envelope itself.
        let wrap_key = [7u8; 32];
        let enc = encrypt_totp_secret(&wrap_key, "JBSWY3DPEHPK3PXP").unwrap();
        assert!(enc.starts_with("v2.aes-256-gcm."));
        assert!(!enc.contains("JBSWY3DPEHPK3PXP"));
        assert_eq!(
            decrypt_totp_secret(&wrap_key, &[9u8; 32], &enc).unwrap(),
            "JBSWY3DPEHPK3PXP"
        );
        // A fresh encryption of the same secret differs (random nonce).
        assert_ne!(
            enc,
            encrypt_totp_secret(&wrap_key, "JBSWY3DPEHPK3PXP").unwrap()
        );
        // Wrong key, tampered ciphertext, and unknown format all fail.
        assert!(decrypt_totp_secret(&[8u8; 32], &[9u8; 32], &enc).is_err());
        let mut tampered = enc.clone();
        tampered.push('A');
        assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], &tampered).is_err());
        assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], "JBSWY3DPEHPK3PXP").is_err());
        assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], "v1.!!!not-base64!!!").is_err());

        // Legacy migration: simulate an older build that stored the secret
        // in plaintext by writing the legacy KV entries directly.
        let dir = std::env::temp_dir().join(format!("osp_totp_migrate_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let secret = generate_totp_secret();
        storage.save_kv(TOTP_SECRET_KV_KEY, &secret).unwrap();
        storage.save_kv(TOTP_ENABLED_KV_KEY, "1").unwrap();

        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        // The working TOTP setup survives the migration untouched.
        assert!(mgr.totp_enabled().await);
        let step = (Utc::now().timestamp().max(0) as u64) / 30;
        let code = totp_code_for_step(&secret, step).unwrap();
        assert!(mgr.verify_totp_code(&code).await);
        // …and the plaintext is gone from the store, replaced by ciphertext.
        assert_eq!(
            storage
                .load_kv(TOTP_SECRET_KV_KEY)
                .unwrap()
                .unwrap_or_default(),
            "",
            "Legacy plaintext TOTP secret must be cleared on migration"
        );
        let enc_kv = storage.load_kv(TOTP_SECRET_ENC_KV_KEY).unwrap().unwrap();
        assert!(enc_kv.starts_with("v2.aes-256-gcm."));
        assert!(!enc_kv.contains(&secret));
        // A restart decrypts the migrated secret and TOTP keeps working.
        let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr_restarted.totp_enabled().await);
        let code2 =
            totp_code_for_step(&secret, (Utc::now().timestamp().max(0) as u64) / 30).unwrap();
        assert!(mgr_restarted.verify_totp_code(&code2).await);
        assert_eq!(
            storage
                .load_kv(TOTP_SECRET_KV_KEY)
                .unwrap()
                .unwrap_or_default(),
            "",
            "Plaintext must stay gone after a second startup"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 1 #5: paired-device tokens mint, verify (as owner sessions),
    /// persist across restarts, and revoke.
    #[tokio::test]
    async fn paired_device_token_mint_verify_revoke_roundtrip() {
        let dir = std::env::temp_dir().join(format!("osp_paired_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();

        assert!(!mgr.owner_exists().await);
        let (info, token) = mgr
            .mint_paired_device(&storage, "Test Phone", Some("ed25519:AAAA".into()))
            .await
            .unwrap();
        assert!(token.starts_with("osp_dev_v1.sha-512."));
        assert_eq!(info.name, "Test Phone");
        assert!(mgr.verify_device_token(&token));
        assert!(mgr.verify_session_token(&token));
        assert!(!mgr.verify_device_token(
            "osp_dev_0000000000000000000000000000000000000000000000000000000000000000"
        ));
        assert!(mgr.owner_exists().await);
        assert_eq!(mgr.list_paired_devices().await.len(), 1);
        // The raw token is never persisted — only its hash.
        let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
        assert!(!raw_kv.contains(&token));

        // Survives a restart (loaded from SQLite KV).
        let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(reloaded.verify_device_token(&token));

        // Revoke ends it.
        assert!(reloaded
            .revoke_paired_device(&storage, &info.id)
            .await
            .unwrap());
        assert!(!reloaded.verify_device_token(&token));
        assert!(!reloaded
            .revoke_paired_device(&storage, &info.id)
            .await
            .unwrap());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CNSA 2.0 credential format: v1 token, SHA-512 at rest (128 hex),
    /// explicit version/alg in the record; pairing alone ends first-boot
    /// setup and retires the bootstrap token — no password anywhere.
    #[tokio::test]
    async fn cnsa_device_credential_format_and_passwordless_owner() {
        let dir = std::env::temp_dir().join(format!("osp_cnsa_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr.setup_required().await);
        assert!(!mgr.password_configured().await);
        let bootstrap = mgr.bootstrap_token().to_string();
        assert!(mgr.matches_bootstrap_token(&bootstrap));

        let (info, token) = mgr
            .mint_paired_device(&storage, "Phone", None)
            .await
            .unwrap();
        assert!(token.starts_with("osp_dev_v1.sha-512."));
        assert_eq!(info.credential_version, 1);
        assert_eq!(info.hash_alg, "sha-512");
        let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
        assert!(!raw_kv.contains(&token), "raw token must never persist");
        let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
        assert_eq!(records[0].token_hash.len(), 128, "SHA-512 hex");
        assert_eq!(records[0].token_hash, hash_device_token(&token));

        // Passwordless owner: setup done, bootstrap retired.
        assert!(!mgr.setup_required().await);
        assert!(mgr.owner_exists().await);
        assert!(!mgr.matches_bootstrap_token(&bootstrap));
        // Wrong v1 token rejected.
        assert!(!mgr.verify_device_token(
            "osp_dev_v1.sha-512.0000000000000000000000000000000000000000000000000000000000000000"
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Legacy Phase 1 token (osp_dev_<hex>, SHA-256 record with no
    /// version/alg fields) still verifies and upgrades to SHA-512 at
    /// rest on first use; the phone's existing token string keeps
    /// working after the upgrade (rehash of the presented string).
    #[tokio::test]
    async fn legacy_device_token_verifies_and_upgrades_on_use() {
        let dir = std::env::temp_dir().join(format!("osp_legacy_dev_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let legacy_token = format!("osp_dev_{}", "ab".repeat(32));
        let legacy_json = serde_json::json!([{
            "id": "legacy-1",
            "name": "Old Phone",
            "token_hash": hash_legacy_sha256(&legacy_token),
            "created_at": 1700000000,
            "last_used_at": null
        }])
        .to_string();
        storage
            .save_kv(PAIRED_DEVICES_KV_KEY, &legacy_json)
            .unwrap();
        let mgr = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());
        assert!(mgr.verify_device_token(&legacy_token));
        assert!(!mgr.setup_required().await);

        // Persistence is debounced/background now: await its task.
        let storage = Arc::new(storage);
        mgr.note_device_token_use(Arc::clone(&storage), &legacy_token)
            .expect("legacy upgrade must spawn persistence")
            .await
            .unwrap();
        let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
        let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
        assert_eq!(records[0].credential_version, 1);
        assert_eq!(records[0].hash_alg, "sha-512");
        assert_eq!(records[0].token_hash.len(), 128);
        assert!(records[0].last_used_at.is_some());
        // The phone still presents the legacy string; it must keep working
        // against the upgraded SHA-512 record.
        assert!(mgr.verify_device_token(&legacy_token));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Session tokens are osp2/HMAC-SHA-512 now; legacy osp1 still verifies.
    #[tokio::test]
    async fn session_token_osp2_hmac_sha512_and_legacy_osp1() {
        let dir = std::env::temp_dir().join(format!("osp_sess_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        let (token, _) = mgr.issue_session_token().unwrap();
        assert!(token.starts_with("osp2."));
        assert!(mgr.verify_session_token(&token));
        // Hand-build a legacy osp1 token with the same secret/payload shape.
        let payload = SessionPayload {
            sub: "admin".into(),
            jti: Uuid::new_v4().to_string(),
            epoch: mgr.token_epoch.load(Ordering::SeqCst),
            iat: Utc::now().timestamp(),
            exp: Utc::now().timestamp() + 600,
        };
        let payload_b64 = B64URL.encode(serde_json::to_vec(&payload).unwrap());
        let mut mac = HmacSha256::new_from_slice(&mgr.session_secret).unwrap();
        mac.update(b"osp1.");
        mac.update(payload_b64.as_bytes());
        let legacy = format!(
            "osp1.{payload_b64}.{}",
            B64URL.encode(mac.finalize().into_bytes())
        );
        assert!(mgr.verify_session_token(&legacy));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tailnet identity: CGNAT range check + whois parse; unconfigured
    /// owner login never trusts the tailnet.
    #[test]
    fn tailnet_ip_range_and_whois_parse() {
        assert!(EdgeAuthManager::is_tailnet_ip(
            "100.64.0.7".parse().unwrap()
        ));
        assert!(EdgeAuthManager::is_tailnet_ip(
            "100.127.255.1".parse().unwrap()
        ));
        assert!(!EdgeAuthManager::is_tailnet_ip(
            "100.128.0.1".parse().unwrap()
        ));
        assert!(!EdgeAuthManager::is_tailnet_ip(
            "192.168.1.5".parse().unwrap()
        ));
        assert!(!EdgeAuthManager::is_tailnet_ip("8.8.8.8".parse().unwrap()));
        let whois = br#"{"Node":{"Name":"phone"},"UserProfile":{"ID":1,"LoginName":"owner@example.com","DisplayName":"Owner"}}"#;
        assert_eq!(
            parse_tailscale_whois_login(whois).as_deref(),
            Some("owner@example.com")
        );
        assert_eq!(parse_tailscale_whois_login(b"{}"), None);
        assert_eq!(parse_tailscale_whois_login(b"not json"), None);
    }

    /// Recovery codes: new sets are SHA-512; a legacy SHA-256 record
    /// still satisfies 2FA once.
    #[tokio::test]
    async fn recovery_codes_sha512_and_legacy_sha256() {
        let (raw, records) = generate_recovery_code_set();
        assert_eq!(records.len(), RECOVERY_CODE_COUNT);
        assert!(records
            .iter()
            .all(|r| r.hash_alg == "sha-512" && r.hash.len() == 128));
        assert_eq!(raw.len(), RECOVERY_CODE_COUNT);
        // Legacy record verifies through try_recovery_code's alg branch:
        // exercised end-to-end in the TOTP tests for new sets; here pin
        // the hash functions' outputs differ by algorithm.
        assert_ne!(
            hash_recovery_code("ABCD2345EFGH"),
            hash_legacy_sha256("ABCD2345EFGH")
        );
        assert_eq!(hash_recovery_code("ABCD2345EFGH").len(), 128);
        assert_eq!(hash_legacy_sha256("ABCD2345EFGH").len(), 64);
    }
    /// Google claims validation: aud/iss/exp/nonce/email_verified pinned.
    #[test]
    fn google_claims_validation() {
        let claims = serde_json::json!({
            "aud": "client-123", "iss": "https://accounts.google.com",
            "exp": "2000000000", "nonce": "n-1",
            "email": "Owner@Gmail.com", "email_verified": "true", "sub": "sub-9"
        });
        let (email, sub) =
            validate_google_claims(&claims, "client-123", "n-1", 1_700_000_000).unwrap();
        assert_eq!(email, "owner@gmail.com");
        assert_eq!(sub, "sub-9");
        assert!(validate_google_claims(&claims, "other", "n-1", 1_700_000_000).is_err());
        assert!(validate_google_claims(&claims, "client-123", "bad", 1_700_000_000).is_err());
        assert!(validate_google_claims(&claims, "client-123", "n-1", 2_100_000_000).is_err());
        let mut unverified = claims.clone();
        unverified["email_verified"] = serde_json::json!(false);
        assert!(validate_google_claims(&unverified, "client-123", "n-1", 1_700_000_000).is_err());
    }

    #[test]
    fn google_authorize_url_pkce() {
        // RFC 7636 appendix B vector.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let cfg = GoogleConfig {
            client_id: "cid".into(),
            client_secret: "unused".into(),
            redirect_uris: vec![
                "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                "http://localhost:8080/api/v1/auth/google/callback".into(),
            ],
            allowed_email: None,
            source: GoogleConfigSource::Stored,
        };
        let url = google_authorize_url(&cfg, &cfg.redirect_uris[0], "st", "no", "ch");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("scope=openid%20email"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(
            "redirect_uri=https%3A%2F%2Fpi.example.ts.net%2Fapi%2Fv1%2Fauth%2Fgoogle%2Fcallback"
        ));
    }

    /// First Google sign-in creates the owner; offline login is then
    /// Gmail + local password; a different Google account is refused.
    #[tokio::test]
    async fn google_owner_claim_and_offline_local_login() {
        let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(mgr.setup_required().await);
        // Remote first claim refused without allowlist/local network.
        assert!(mgr
            .claim_or_verify_google_owner(&storage, "owner@gmail.com", "sub-1", false)
            .await
            .is_err());
        assert!(mgr
            .claim_or_verify_google_owner(&storage, "Owner@Gmail.com", "sub-1", true)
            .await
            .unwrap());
        assert!(!mgr.setup_required().await);
        assert!(!mgr
            .claim_or_verify_google_owner(&storage, "owner@gmail.com", "sub-1", false)
            .await
            .unwrap());
        assert!(mgr
            .claim_or_verify_google_owner(&storage, "other@gmail.com", "sub-2", true)
            .await
            .is_err());
        // No local password yet: offline login cannot succeed.
        assert!(
            !mgr.verify_local_login("owner@gmail.com", "anything-long")
                .await
        );
        mgr.set_password(&storage, "local-fallback-1")
            .await
            .unwrap();
        assert!(
            mgr.verify_local_login("OWNER@gmail.com", "local-fallback-1")
                .await
        );
        assert!(
            !mgr.verify_local_login("other@gmail.com", "local-fallback-1")
                .await
        );
        assert!(
            !mgr.verify_local_login("owner@gmail.com", "wrong-password")
                .await
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    fn multi_uri_google_config() -> GoogleConfig {
        GoogleConfig {
            client_id: "cid".into(),
            client_secret: "test-secret".into(),
            redirect_uris: vec![
                "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                "http://localhost:8080/api/v1/auth/google/callback".into(),
                "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
            ],
            allowed_email: None,
            source: GoogleConfigSource::Stored,
        }
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.insert(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        map
    }

    /// Multi-URI selection: origin, referer, host (proxy scheme change),
    /// no-match refusal, and the single-URI backward-compatible path.
    #[test]
    fn google_redirect_uri_selection() {
        let cfg = multi_uri_google_config();
        // Referer origin (link click from the UI) picks the tailnet URI.
        assert_eq!(
            cfg.select_redirect_uri(&headers(&[(
                "referer",
                "https://pi.example.ts.net/settings"
            )]))
            .as_deref(),
            Some("https://pi.example.ts.net/api/v1/auth/google/callback")
        );
        // Origin picks localhost.
        assert_eq!(
            cfg.select_redirect_uri(&headers(&[("origin", "http://localhost:8080")]))
                .as_deref(),
            Some("http://localhost:8080/api/v1/auth/google/callback")
        );
        // Host only, scheme differs behind a TLS proxy: LAN URI by host:port.
        assert_eq!(
            cfg.select_redirect_uri(&headers(&[("host", "192.168.1.50:8080")]))
                .as_deref(),
            Some("http://192.168.1.50:8080/api/v1/auth/google/callback")
        );
        assert_eq!(
            cfg.select_redirect_uri(&headers(&[("host", "pi.example.ts.net")]))
                .as_deref(),
            Some("https://pi.example.ts.net/api/v1/auth/google/callback")
        );
        // Unconfigured address with several URIs: no silent mismatch.
        assert_eq!(
            cfg.select_redirect_uri(&headers(&[("host", "evil.example.com")]))
                .as_deref(),
            None
        );
        assert_eq!(cfg.select_redirect_uri(&headers(&[])).as_deref(), None);
        // Single URI: always used (original env behaviour).
        let mut single = multi_uri_google_config();
        single.redirect_uris.truncate(1);
        assert_eq!(
            single
                .select_redirect_uri(&headers(&[("host", "anything.example")]))
                .as_deref(),
            Some("https://pi.example.ts.net/api/v1/auth/google/callback")
        );
    }

    /// Env: plural list, legacy single var, both merged, partial = off.
    #[test]
    fn google_env_config_multi_uri() {
        let cfg = GoogleConfig::from_env_values(
            Some("cid".into()),
            Some("sec".into()),
            None,
            Some(
                "https://pi.example.ts.net/api/v1/auth/google/callback, http://localhost:8080/api/v1/auth/google/callback"
                    .into(),
            ),
            Some("Owner@Gmail.com".into()),
        )
        .unwrap();
        assert_eq!(cfg.redirect_uris.len(), 2);
        assert_eq!(cfg.allowed_email.as_deref(), Some("owner@gmail.com"));
        assert_eq!(cfg.source, GoogleConfigSource::Env);

        // Legacy single var alone still works.
        let cfg = GoogleConfig::from_env_values(
            Some("cid".into()),
            Some("sec".into()),
            Some("https://pi.example.ts.net/api/v1/auth/google/callback".into()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(cfg.redirect_uris.len(), 1);

        // Both set: merged, de-duplicated.
        let cfg = GoogleConfig::from_env_values(
            Some("cid".into()),
            Some("sec".into()),
            Some("http://localhost:8080/api/v1/auth/google/callback".into()),
            Some(
                "https://pi.example.ts.net/api/v1/auth/google/callback;http://localhost:8080/api/v1/auth/google/callback"
                    .into(),
            ),
            None,
        )
        .unwrap();
        assert_eq!(cfg.redirect_uris.len(), 2);

        // Partial config stays off; nothing set stays off.
        assert!(GoogleConfig::from_env_values(
            Some("cid".into()),
            None,
            Some("https://pi.example.ts.net/api/v1/auth/google/callback".into()),
            None,
            None,
        )
        .is_none());
        assert!(GoogleConfig::from_env_values(None, None, None, None, None).is_none());
    }

    /// Settings input validation: callback path pinned, http only for
    /// local hosts, client id / allowed email sanity.
    #[test]
    fn google_config_input_validation() {
        let ok = validate_google_config_input(
            "cid.apps.googleusercontent.com",
            &[
                "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                "http://localhost:8080/api/v1/auth/google/callback".into(),
                "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
            ],
            Some("Owner@Gmail.com"),
        )
        .unwrap();
        assert_eq!(ok.1.len(), 3);
        assert_eq!(ok.2.as_deref(), Some("owner@gmail.com"));

        for bad in [
            "https://pi.example.ts.net/wrong/path",
            "http://evil.example.com/api/v1/auth/google/callback",
            "ftp://pi.example.ts.net/api/v1/auth/google/callback",
            "https://user@pi.example.ts.net/api/v1/auth/google/callback",
            "not a url",
        ] {
            assert!(
                validate_google_config_input("cid", &[bad.into()], None).is_err(),
                "should reject {bad}"
            );
        }
        assert!(validate_google_config_input(
            "",
            &["https://a.ts.net/api/v1/auth/google/callback".into()],
            None
        )
        .is_err());
        assert!(validate_google_config_input("cid", &[], None).is_err());
        assert!(validate_google_config_input(
            "cid",
            &["https://a.ts.net/api/v1/auth/google/callback".into()],
            Some("not-an-email"),
        )
        .is_err());
    }

    /// GUI save: secret encrypted at rest and never in the public view,
    /// blank-secret edit keeps it, reload restores it, clear removes it.
    #[tokio::test]
    async fn google_config_save_encrypts_secret_and_reloads() {
        let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Storage::open(&dir.join("test.db")).unwrap();
        let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        assert!(!mgr.google_configured().await);

        // First save requires a secret.
        assert!(mgr
            .save_google_config(
                &storage,
                "cid",
                None,
                &["https://pi.example.ts.net/api/v1/auth/google/callback".into()],
                None,
            )
            .await
            .is_err());

        let info = mgr
            .save_google_config(
                &storage,
                "cid",
                Some("super-secret-value"),
                &[
                    "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                    "http://localhost:8080/api/v1/auth/google/callback".into(),
                ],
                Some("owner@gmail.com"),
            )
            .await
            .unwrap();
        assert!(info.configured);
        assert_eq!(info.source, Some(GoogleConfigSource::Stored));
        assert!(info.client_secret_configured);
        assert_eq!(info.redirect_uris.len(), 2);
        // The public view must never carry the secret.
        let json = serde_json::to_string(&info).unwrap();
        assert!(!json.contains("super-secret-value"), "{json}");
        // Nor may the stored KV value (encrypted envelope only).
        let raw = storage.load_kv(GOOGLE_CONFIG_KV_KEY).unwrap().unwrap();
        assert!(!raw.contains("super-secret-value"), "{raw}");
        assert!(raw.contains("v2.aes-256-gcm."), "{raw}");
        assert!(mgr.google_configured().await);

        // Blank-secret edit (add a LAN URI) keeps the saved secret.
        let info = mgr
            .save_google_config(
                &storage,
                "cid",
                Some(""),
                &[
                    "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                    "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
                ],
                Some("owner@gmail.com"),
            )
            .await
            .unwrap();
        assert_eq!(info.redirect_uris.len(), 2);
        assert_eq!(
            mgr.google_config().await.unwrap().client_secret,
            "super-secret-value"
        );

        // Reload from disk: stored config (and decrypted secret) returns.
        let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
        let cfg = reloaded.google_config().await.unwrap();
        assert_eq!(cfg.source, GoogleConfigSource::Stored);
        assert_eq!(cfg.client_secret, "super-secret-value");
        assert_eq!(cfg.redirect_uris.len(), 2);

        // Clear: gone (no env fallback in this test process).
        let info = reloaded.clear_google_config(&storage).await.unwrap();
        if !info.env_configured {
            assert!(!info.configured);
            assert!(!reloaded.google_configured().await);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Phase 0.1 (audit 1.4): every truthy spelling of
    /// OPENSOLAR_DISABLE_AUTH must refuse a non-loopback bind — the
    /// bind guard previously only recognised `1` while auth gating
    /// also accepted `true`/`yes`/`on`, exposing the API.
    #[test]
    fn auth_disabled_bind_guard_matrix() {
        let non_loopback = [
            "0.0.0.0:8080",
            "[::]:8080",
            "192.168.1.10:8080",
            "10.0.0.5:8080",
            "172.16.0.9:8080",
            "100.64.0.7:8080",
            "8.8.8.8:8080",
            "opensolar.local:8080",
            "example.com:8080",
            "not-a-bind",
            "",
        ];
        let loopback = [
            "127.0.0.1:8080",
            "127.0.0.2:8080",
            "127.255.0.1:8080",
            "[::1]:8080",
            "[::ffff:127.0.0.1]:8080",
            "localhost:8080",
            "LOCALHOST:8080",
            "localhost.:8080",
        ];
        for spelling in [
            "1", "true", "TRUE", "True", "yes", "YES", "Yes", "on", "ON", "On", " 1 ", " true ",
            "\tyes\n",
        ] {
            assert!(
                auth_disabled_value(spelling),
                "{spelling:?} must count as auth-disabled"
            );
            for bind in non_loopback {
                assert!(
                    auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                    "OPENSOLAR_DISABLE_AUTH={spelling:?} must refuse bind {bind:?}"
                );
            }
            for bind in loopback {
                assert!(
                    !auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                    "OPENSOLAR_DISABLE_AUTH={spelling:?} must allow loopback bind {bind:?}"
                );
            }
        }
        for spelling in ["0", "false", "FALSE", "no", "off", "", "2", "enabled", "y"] {
            assert!(
                !auth_disabled_value(spelling),
                "{spelling:?} must not disable auth"
            );
            for bind in non_loopback {
                assert!(
                    !auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                    "auth enabled must not refuse bind {bind:?}"
                );
            }
        }
    }

    /// Phase 0.1 (audit 1.2): a parallel burst of paired-device
    /// requests must never 401 or trip the rate limiter, even while a
    /// last-seen persistence write is in flight.
    #[tokio::test]
    async fn paired_device_parallel_burst_no_lockout() {
        let dir = std::env::temp_dir().join(format!("osp_burst_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
        let mgr = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());
        let (_info, token) = mgr
            .mint_paired_device(&storage, "Burst Phone", None)
            .await
            .unwrap();

        // Hold the persist lock so the debounced write stays in flight
        // for the whole burst (the old write-lock-across-save shape).
        let persist_guard = mgr.paired_persist_lock.lock().await;
        let persist_task = mgr
            .note_device_token_use(Arc::clone(&storage), &token)
            .expect("first use must spawn debounced persistence");

        let keys = ["ip:192.168.1.50", "edge:device-token"];
        let mut tasks = Vec::new();
        for _ in 0..64 {
            let mgr = Arc::clone(&mgr);
            let storage = Arc::clone(&storage);
            let token = token.clone();
            tasks.push(tokio::spawn(async move {
                // Mirror require_edge_auth's device-token path.
                assert!(mgr.rate_limiter.check(&keys).is_ok());
                assert!(mgr.verify_device_token(&token));
                mgr.rate_limiter.record_success(&keys);
                let _ = mgr.note_device_token_use(storage, &token);
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert!(
            mgr.rate_limiter.check(&keys).is_ok(),
            "owner burst must not be rate-limited"
        );
        // last_seen is stamped atomically, visible before persistence.
        let listed = mgr.list_paired_devices().await;
        assert!(listed[0].last_used_at.is_some());

        drop(persist_guard);
        persist_task.await.unwrap();
        // Debounce: a further use within the hour spawns no new write.
        assert!(mgr
            .note_device_token_use(Arc::clone(&storage), &token)
            .is_none());
        let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
        let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
        assert!(records[0].last_used_at.is_some());
        assert!(mgr.verify_device_token(&token));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 0.1 (audit 1.9): rate-limiter buckets, google_pending and
    /// the whois cache are all capped/TTL-pruned under flood, and an
    /// active lockout survives bucket eviction.
    #[test]
    fn bounded_maps_survive_flood() {
        // Rate limiter: lock the global key, then flood distinct IPs.
        let rl = AuthRateLimiter::default();
        // 15 failures = backoff capped at 900s, so the lock cannot
        // legitimately expire while the flood below runs.
        for _ in 0..15 {
            rl.record_failure(&["ip:203.0.113.1", "edge:device-token"]);
        }
        assert!(rl.check(&["edge:device-token"]).is_err());
        for i in 0..(RATE_LIMIT_MAX_BUCKETS + 2000) {
            let ip_key = format!("ip:198.51.{}.{}", i / 256, i % 256);
            rl.record_failure(&[ip_key.as_str()]);
        }
        assert!(
            rl.bucket_count() <= RATE_LIMIT_MAX_BUCKETS,
            "buckets must stay capped, got {}",
            rl.bucket_count()
        );
        assert!(
            rl.check(&["edge:device-token"]).is_err(),
            "flood must not evict the active global lockout"
        );

        // Attempt window (Google start): max per window, then refused.
        let rl = AuthRateLimiter::default();
        for _ in 0..GOOGLE_START_MAX_PER_MIN {
            assert!(rl
                .check_attempt(
                    &["ip-google:192.168.1.50", "edge:google-start"],
                    GOOGLE_START_MAX_PER_MIN,
                    StdDuration::from_secs(60),
                )
                .is_ok());
        }
        assert!(rl
            .check_attempt(
                &["ip-google:192.168.1.50", "edge:google-start"],
                GOOGLE_START_MAX_PER_MIN,
                StdDuration::from_secs(60),
            )
            .is_err());
        // A different IP is still bounded by the global key.
        assert!(rl
            .check_attempt(
                &["ip-google:192.168.1.51", "edge:google-start"],
                GOOGLE_START_MAX_PER_MIN,
                StdDuration::from_secs(60),
            )
            .is_err());

        // google_pending: cap refuses new flows, TTL prune frees room.
        let mut pending: HashMap<String, (String, String, String, i64)> = HashMap::new();
        let now = 1_700_000_000i64;
        for i in 0..(GOOGLE_PENDING_MAX + 100) {
            let inserted = google_pending_insert(
                &mut pending,
                format!("state-{i}"),
                (
                    "n".into(),
                    "v".into(),
                    "r".into(),
                    now + GOOGLE_PENDING_TTL_SECS,
                ),
                now,
            );
            assert_eq!(inserted, i < GOOGLE_PENDING_MAX);
        }
        assert_eq!(pending.len(), GOOGLE_PENDING_MAX);
        assert!(google_pending_insert(
            &mut pending,
            "state-after-ttl".into(),
            (
                "n".into(),
                "v".into(),
                "r".into(),
                now + 2 * GOOGLE_PENDING_TTL_SECS,
            ),
            now + GOOGLE_PENDING_TTL_SECS + 1,
        ));
        assert_eq!(pending.len(), 1, "expired flows must be pruned");

        // whois cache: cap + TTL prune.
        let mut cache: HashMap<IpAddr, (Instant, bool)> = HashMap::new();
        let t0 = Instant::now();
        for i in 0..(WHOIS_CACHE_MAX + 500) {
            let ip: IpAddr = format!("100.64.{}.{}", i / 256, i % 256).parse().unwrap();
            whois_cache_insert(&mut cache, ip, false, t0);
        }
        assert!(
            cache.len() <= WHOIS_CACHE_MAX,
            "whois cache must stay capped, got {}",
            cache.len()
        );
        let ip: IpAddr = "100.64.9.9".parse().unwrap();
        whois_cache_insert(
            &mut cache,
            ip,
            true,
            t0 + WHOIS_CACHE_TTL + StdDuration::from_secs(1),
        );
        assert_eq!(cache.len(), 1, "expired verdicts must be pruned");
        assert!(cache[&ip].1);
    }

    #[tokio::test]
    async fn login_burst_argon2_concurrency_capped_at_two() {
        // Phase 1.2: a burst of concurrent password verifications
        // queues on the semaphore — never more than 2 KDFs (and
        // their ~19 MiB allocations) at once, all still complete
        // with correct verdicts, and permits return afterwards.
        let phc = hash_password_async("correct horse battery staple".into())
            .await
            .unwrap();
        let mut handles = Vec::new();
        for i in 0..8 {
            let phc = phc.clone();
            handles.push(tokio::spawn(async move {
                if i % 2 == 0 {
                    verify_password_async("correct horse battery staple".into(), phc).await
                } else {
                    verify_password_async("wrong password".into(), phc).await
                }
            }));
        }
        for (i, h) in handles.into_iter().enumerate() {
            assert_eq!(h.await.unwrap(), i % 2 == 0, "verdict {i}");
        }
        assert!(
            argon2_peak_concurrency() <= 2,
            "peak KDF concurrency {} exceeded semaphore",
            argon2_peak_concurrency()
        );
        // Other tests share the process-wide semaphore; permits must
        // return once the whole burst (and any neighbours) finish.
        for _ in 0..100 {
            if argon2_permits_available() == 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(argon2_permits_available(), 2, "permits must be returned");
    }
}
