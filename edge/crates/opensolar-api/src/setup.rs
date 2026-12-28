//! First-boot setup endpoints (Phase 1 #4, #5, #8, #9).
//!
//! - `GET /api/v1/setup/state` — public; tells the first-run screens
//!   (Pi kiosk, web `/setup`, phone) whether the site is claimed and
//!   whether an owner exists yet, plus the current onboarding payload
//!   while unclaimed.
//! - `GET /api/v1/setup/onboarding-qr.svg` — public while unclaimed;
//!   renders the versioned plain-link setup QR
//!   (`http://<lan-ip>:<serving-port>/setup?...`) at error-correction H.
//! - `POST /api/v1/setup/claim` — public, LAN/SoftAP or tailnet
//!   (100.64/10) while unclaimed, never via the public internet.
//!   The phone presents the 8-char claim code (scanned or typed)
//!   plus its device public key; the daemon verifies it, marks the site
//!   claimed, rotates the code (single-use), and mints the owner's
//!   device-bound credential behind the scenes.
//! - `GET /api/v1/setup/devices` / `DELETE /api/v1/setup/devices/:id` —
//!   authenticated; list and revoke paired phones (Settings).

use crate::auth::{session_cookie_header, SESSION_TTL_SECS};
use crate::state::SharedState;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use opensolar_core::{
    detect_lan_ip, generate_claim_code, normalize_claim_code, render_onboarding_qr_svg,
    OnboardingPayload,
};
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;

/// Host part of `lan_hint` (`http://opensolar.local:8080` → `opensolar.local`).
fn host_from_lan_hint(lan_hint: &Option<String>) -> String {
    let Some(hint) = lan_hint.as_deref().filter(|s| !s.trim().is_empty()) else {
        return "opensolar.local".into();
    };
    let no_scheme = hint.split_once("://").map(|(_, rest)| rest).unwrap_or(hint);
    let host = no_scheme.split([':', '/']).next().unwrap_or("");
    if host.is_empty() {
        "opensolar.local".into()
    } else {
        host.to_string()
    }
}

/// Claim code / QR lifetime while unclaimed (Dec 11 2026 decision):
/// rotates every 10 minutes, expiry shown on the first-run screens.
pub const CLAIM_ROTATION_SECS: i64 = 600;

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// True when the stored claim code is missing or past its expiry and
/// must rotate before it is shown or accepted again.
pub fn claim_needs_rotation(
    claimed: bool,
    claim_code: &str,
    expires_at_unix: i64,
    now: i64,
) -> bool {
    !claimed && (claim_code.trim().is_empty() || expires_at_unix <= now)
}

/// Rotate the claim code if it has expired (unclaimed only) and
/// persist. Returns the current config. This is what makes the
/// 10-minute rotation real: every setup-state / QR read and every
/// claim attempt passes through here first, so a photographed QR
/// stops working at most 10 minutes after it leaves the screen.
pub async fn ensure_fresh_claim(state: &Arc<SharedState>) -> opensolar_core::AppConfig {
    {
        let cfg = state.config.load();
        if !claim_needs_rotation(
            cfg.remote.claimed,
            &cfg.remote.claim_code,
            cfg.remote.claim_expires_at_unix,
            now_unix(),
        ) {
            return (*cfg).clone();
        }
    }
    let _w = state.config.lock_writes().await;
    // Re-check under the writer lock: a concurrent read may have
    // rotated already, and rotating twice would invalidate the QR
    // that read just handed out.
    let cfg = state.config.load();
    if claim_needs_rotation(
        cfg.remote.claimed,
        &cfg.remote.claim_code,
        cfg.remote.claim_expires_at_unix,
        now_unix(),
    ) {
        let (_, candidate) = state.config.candidate(|c| {
            c.remote.claim_code = generate_claim_code();
            c.remote.claim_expires_at_unix = now_unix() + CLAIM_ROTATION_SECS;
        });
        // Persist before publishing: on failure keep serving the
        // old (persisted) code instead of a rotated code a restart
        // would silently revert.
        if let Err(e) = state.storage.save_config_async(candidate.clone()).await {
            tracing::error!("Failed persisting rotated claim code: {e}");
            return (*cfg).clone();
        }
        let stored = state.config.store(candidate);
        return (*stored).clone();
    }
    (*cfg).clone()
}

/// Builds the current onboarding payload. Its `exp` is the claim
/// code's own expiry (10-minute rotation), not a fresh window per
/// render — the QR on screen and the code under it die together.
pub fn build_onboarding_payload(
    cfg: &opensolar_core::AppConfig,
    serving_port: u16,
) -> OnboardingPayload {
    let ttl = if cfg.remote.claim_expires_at_unix > 0 {
        (cfg.remote.claim_expires_at_unix - now_unix()).max(0)
    } else {
        CLAIM_ROTATION_SECS
    };
    let mut payload = OnboardingPayload::new(
        host_from_lan_hint(&cfg.remote.lan_hint),
        detect_lan_ip(),
        cfg.site_id.clone(),
        Some(cfg.site_name.clone()),
        cfg.remote.device_public_key.clone(),
        cfg.remote.claim_code.clone(),
        Some(ttl),
    );
    // Pin exp to the stored rotation instant: now+ttl can tick by a
    // second between polls, which re-rendered the QR pattern every
    // refresh (Dec 14 phone test). Stable until the 10-min rotation.
    if cfg.remote.claim_expires_at_unix > 0 {
        payload.exp = cfg.remote.claim_expires_at_unix;
    }
    // The QR link must use the port the daemon actually bound
    // (e.g. 18081), never a hardcoded 8080.
    payload.with_port(serving_port)
}

pub async fn get_setup_state(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let loopback = state
        .auth
        .client_ip(peer, &headers)
        .parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
        && !headers.contains_key("x-forwarded-for")
        && !headers.contains_key("x-real-ip")
        && !headers.contains_key("forwarded");
    let cfg = ensure_fresh_claim(&state).await;
    let claimed = cfg.remote.claimed;
    let owner_exists = state.auth.owner_exists().await;
    let setup_required = state.auth.setup_required().await;
    let mut body = serde_json::json!({
        "claimed": claimed,
        "owner_exists": owner_exists,
        "setup_required": setup_required,
        "site_id": cfg.site_id,
        "site_name": cfg.site_name,
    });
    // While unclaimed the first-run screens need the claim code and the
    // onboarding URI; once claimed both disappear for good. The web
    // flow also needs the expiry (shown honestly), the host/LAN IP,
    // and whether the Pi is on its setup hotspot — the Wi-Fi step
    // appears only then (Dec 11 2026 decision).
    if !claimed && loopback {
        let payload = build_onboarding_payload(&cfg, state.serving_port());
        let prefix = cfg.appliance.softap_ssid_prefix.clone();
        let wifi =
            tokio::task::spawn_blocking(move || opensolar_sys::detect_wifi_status(&prefix, false))
                .await
                .unwrap_or_else(|_| opensolar_sys::detect_wifi_status("", false));
        body["claim_code"] = serde_json::json!(cfg.remote.claim_code);
        body["claim_expires_at_unix"] = serde_json::json!(cfg.remote.claim_expires_at_unix);
        body["onboarding_uri"] = serde_json::json!(payload.to_uri());
        body["onboarding_payload"] = serde_json::json!(payload.to_uri());
        body["serving_port"] = serde_json::json!(payload.serving_port());
        body["host"] = serde_json::json!(payload.host);
        body["lan_ip"] = serde_json::json!(payload.ip);
        body["softap_active"] = serde_json::json!(wifi.softap_active);
    } else {
        body["softap_active"] = serde_json::json!(false);
    }
    Json(body)
}

pub async fn get_onboarding_qr_svg(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let loopback = state
        .auth
        .client_ip(peer, &headers)
        .parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
        && !headers.contains_key("x-forwarded-for")
        && !headers.contains_key("x-real-ip")
        && !headers.contains_key("forwarded");
    if !loopback {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"Onboarding QR is available on the device screen only."}))).into_response();
    }
    let cfg = ensure_fresh_claim(&state).await;
    if cfg.remote.claimed {
        return (
            StatusCode::GONE,
            Json(serde_json::json!({
                "error": "This site is already claimed — the onboarding QR is no longer available. Re-pair from Settings.",
            })),
        )
            .into_response();
    }
    let payload = build_onboarding_payload(&cfg, state.serving_port());
    match render_onboarding_qr_svg(&payload) {
        Ok(svg) => (
            [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
            svg,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub struct ClaimRequest {
    /// 8-char claim code, scanned (`OSP-XXXX-XXXX`) or typed (bare 8 chars).
    pub claim_code: String,
    /// Friendly phone name shown in Settings ("Kiel's iPhone").
    #[serde(default)]
    pub device_name: Option<String>,
    /// The phone's own Ed25519 public key (`ed25519:…`), if it has one.
    #[serde(default)]
    pub device_public_key: Option<String>,
}

/// Constant-time string equality (claim-code comparison must not leak the
/// match position through timing).
fn ct_eq(a: &str, b: &str) -> bool {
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

pub async fn post_setup_claim(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<ClaimRequest>,
) -> Response {
    // Claims are accepted from the local network (loopback, RFC1918
    // private, or link-local) and — while the device is unclaimed —
    // from tailnet peers (100.64/10 CGNAT, WireGuard-authenticated
    // by Tailscale): pairing over your own tailnet is a first-class
    // path. The single-use rotating claim code from the device
    // screen is still required either way. When a tailnet owner
    // login is configured, `tailscale whois` must resolve the peer
    // to that login (and a verified owner may also re-pair). Public
    // internet sources are always refused. See
    // `EdgeAuthManager::claim_source_allowed`.
    let local = state.auth.is_local_request(peer, &headers);
    if !local {
        let claimed = state.config.load().remote.claimed;
        let tailnet = state
            .auth
            .claim_peer_ip(peer, &headers)
            .map(crate::auth::EdgeAuthManager::is_tailnet_ip)
            .unwrap_or(false);
        let whois_owner = if tailnet && state.auth.tailnet_identity_configured() {
            let auth = Arc::clone(&state.auth);
            let peer_ip = state.auth.claim_peer_ip(peer, &headers).unwrap();
            Some(
                tokio::task::spawn_blocking(move || auth.verify_tailnet_owner(peer_ip))
                    .await
                    .unwrap_or(false),
            )
        } else {
            None
        };
        if !crate::auth::EdgeAuthManager::claim_source_allowed(local, tailnet, claimed, whois_owner)
        {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "Owner claims are accepted from the local network or your tailnet only.",
                })),
            )
                .into_response();
        }
    }

    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:claim"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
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

    // An expired code rotates before the compare, so presenting a
    // stale photographed QR fails against the fresh code.
    ensure_fresh_claim(&state).await;
    let presented = normalize_claim_code(&req.claim_code).unwrap_or_default();

    // Single-use claim, made atomic (F2 race fix): the compare, the
    // device mint, and the code rotation all happen under one config
    // writer lock (Phase 1.2 `lock_writes`; readers stay lock-free).
    // Previously the check ran under a read lock and the rotate under
    // a separate write lock, so two concurrent requests presenting
    // the same valid code both passed the check before either rotated
    // it, and both minted a paired device. Holding the guard across
    // the mint also preserves the old failure behaviour: if minting
    // fails, the code is NOT rotated and stays valid for a retry.
    let cfg_guard = state.config.lock_writes().await;
    let cfg = state.config.load();
    if presented.is_empty() || !ct_eq(&presented, &cfg.remote.claim_code) {
        drop(cfg_guard);
        state.auth.rate_limiter.record_failure(&keys);
        // Generic error: do not reveal whether the code or the site state
        // was wrong.
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "Invalid or expired claim code. Check the code on the Pi's first-run screen (or rotate it in Settings) and try again.",
            })),
        )
            .into_response();
    }

    // Success: rotate the code so this QR/code can never be presented
    // again, mark the site claimed, and mint the phone's device-bound
    // credential behind the scenes (Phase 1 #5). The bootstrap-token +
    // invented-password flow is untouched as the headless fallback.
    let (device_info, device_token) = match state
        .auth
        .mint_paired_device(
            &state.storage,
            req.device_name.as_deref().unwrap_or("Phone"),
            req.device_public_key.clone(),
        )
        .await
    {
        Ok(pair) => pair,
        Err(e) => {
            drop(cfg_guard);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    let new_code = generate_claim_code();
    let was_claimed = cfg.remote.claimed;
    let hdmi_mode = cfg.appliance.hdmi_mode;
    let kiosk_on_first_boot = cfg.appliance.kiosk_on_first_boot;
    let (_, candidate) = state.config.candidate(|c| {
        c.remote.claim_code = new_code;
        c.remote.claim_expires_at_unix = now_unix() + CLAIM_ROTATION_SECS;
        c.remote.claimed = true;
    });
    // Persist before publishing (see rotation path above).
    if let Err(e) = state.storage.save_config_async(candidate.clone()).await {
        tracing::error!("Failed persisting config after claim: {e}");
    } else {
        state.config.store(candidate);
    }
    drop(cfg_guard);
    state.auth.rate_limiter.record_success(&keys);
    tracing::info!(
        "Site claimed by paired device {} ({}){}",
        device_info.id,
        device_info.name,
        if was_claimed { " (re-pair)" } else { "" }
    );

    // First boot is over: fall back to the user's HDMI preference (the
    // kiosk that showed the QR stops unless the user chose kiosk).
    {
        // Phase 1.2: systemctl/vcgencmd off the async worker.
        let data_dir = state.data_dir.clone();
        let res = tokio::task::spawn_blocking(move || {
            opensolar_sys::reconcile_first_boot_hdmi(
                &data_dir,
                hdmi_mode,
                kiosk_on_first_boot,
                false,
            )
        })
        .await;
        match res {
            Ok(Err(e)) => tracing::warn!("HDMI fallback after claim failed: {e}"),
            Err(e) => tracing::warn!("HDMI fallback task failed: {e}"),
            Ok(Ok(_)) => {}
        }
    }

    // Issue a normal 1h session as well, so the phone can use the web UI
    // immediately; the long-lived `device_token` is the durable credential
    // it stores in secure storage.
    match state.auth.issue_session_token() {
        Ok((token, expires_at)) => {
            let cookie = session_cookie_header(&token);
            (
                StatusCode::OK,
                [(header::SET_COOKIE, cookie)],
                Json(serde_json::json!({
                    "ok": true,
                    "claimed": true,
                    "device": device_info,
                    "device_token": device_token,
                    "token": token,
                    "expires_at": expires_at,
                    "ttl_seconds": SESSION_TTL_SECS,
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

pub async fn get_paired_devices(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    Json(state.auth.list_paired_devices().await)
}

pub async fn delete_paired_device(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<String>,
) -> Response {
    match state.auth.revoke_paired_device(&state.storage, &id).await {
        Ok(true) => Json(serde_json::json!({ "revoked": true, "id": id })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "No paired device with that id" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_hint_host_parsing() {
        assert_eq!(
            host_from_lan_hint(&Some("http://opensolar.local:8080".into())),
            "opensolar.local"
        );
        assert_eq!(
            host_from_lan_hint(&Some("http://192.168.1.42:8080/".into())),
            "192.168.1.42"
        );
        assert_eq!(host_from_lan_hint(&None), "opensolar.local");
        assert_eq!(host_from_lan_hint(&Some("".into())), "opensolar.local");
    }

    #[test]
    fn claim_rotation_window_is_ten_minutes() {
        assert_eq!(CLAIM_ROTATION_SECS, 600);
        let now = 1_700_000_000;
        // Fresh code: no rotation.
        assert!(!claim_needs_rotation(
            false,
            "OSP-AAAA-BBBB",
            now + 599,
            now
        ));
        // Expired or unrecorded expiry (older configs): rotate.
        assert!(claim_needs_rotation(false, "OSP-AAAA-BBBB", now, now));
        assert!(claim_needs_rotation(false, "OSP-AAAA-BBBB", 0, now));
        assert!(claim_needs_rotation(false, "", now + 599, now));
        // Claimed sites never rotate from the setup path (re-pair
        // rotation is the authenticated Settings endpoint).
        assert!(!claim_needs_rotation(true, "OSP-AAAA-BBBB", 0, now));
    }

    #[test]
    fn constant_time_eq_behaves() {
        assert!(ct_eq("OSP-AAAA-BBBB", "OSP-AAAA-BBBB"));
        assert!(!ct_eq("OSP-AAAA-BBBB", "OSP-AAAA-BBBC"));
        assert!(!ct_eq("OSP-AAAA-BBBB", "OSP-AAAA-BBB"));
    }
}
