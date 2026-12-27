use crate::poller::SharedState;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use opensolar_core::{config::REDACTED_SECRET, ApplianceConfig, HdmiMode, PluginsConfig};
use opensolar_plugins::{
    dispatch_ev_control, fetch_spot_tariff_schedule, poll_ev_charger, poll_smart_meter,
    EvControlCommand,
};
use opensolar_sys::{
    apply_hdmi_mode, detect_wifi_status, get_ota_state, hotspot_password_is_default,
    provision_wifi, read_hdmi_status, rollback_ota_version, HdmiStatus, OtaReleaseManifest,
    OtaState, WifiProvisionRequest, WifiProvisioningStatus, MLDSA87_PUBLIC_KEY_HEX_CHARS,
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Debug, Serialize)]
pub struct ApplianceSystemStatus {
    pub hdmi: HdmiStatus,
    pub wifi: WifiProvisioningStatus,
    pub ota: OtaState,
    pub appliance: ApplianceConfig,
}

pub async fn get_sys_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    // Phase 1.2 (audit 2.1): hdmi/wifi/ota probes fork subprocesses
    // (vcgencmd/nmcli/iwgetid) and touch the filesystem — one
    // blocking-pool trip for the whole status read.
    let data_dir = state.data_dir.clone();
    let appliance = cfg.appliance.clone();
    let probed = tokio::task::spawn_blocking(move || {
        let hdmi = read_hdmi_status(&data_dir, appliance.hdmi_mode);
        let mut wifi = detect_wifi_status(
            &appliance.softap_ssid_prefix,
            appliance.ble_onboarding_enabled,
        );
        // Whether the setup hotspot still uses the well-known default
        // PSK (`opensolarpi`) — the SoftAP probe cannot see data dir.
        wifi.hotspot_password_is_default = hotspot_password_is_default(&data_dir);
        let ota = get_ota_state(&data_dir, appliance.ota_watchdog_seconds);
        (hdmi, wifi, ota)
    })
    .await;
    let (hdmi, wifi, ota) = match probed {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": format!("system status task failed: {e}") })),
            )
                .into_response()
        }
    };
    let ota = match ota {
        Ok(o) => o,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response()
        }
    };

    Json(ApplianceSystemStatus {
        hdmi,
        wifi,
        ota,
        appliance: cfg.appliance.clone(),
    })
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct SwitchHdmiBody {
    pub mode: HdmiMode,
}

pub async fn post_sys_hdmi(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<SwitchHdmiBody>,
) -> impl IntoResponse {
    let data_dir = state.data_dir.clone();
    let mode = body.mode;
    let applied = tokio::task::spawn_blocking(move || apply_hdmi_mode(&data_dir, mode)).await;
    match applied.unwrap_or_else(|e| Err(anyhow::anyhow!("HDMI task failed: {e}"))) {
        Ok(res) => {
            let _w = state.config.lock_writes().await;
            let (_, cfg) = state.config.update(|c| c.appliance.hdmi_mode = body.mode);
            let _ = state.storage.save_config_arc_async(cfg).await;
            Json(res).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

pub async fn post_sys_wifi_provision(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<WifiProvisionRequest>,
) -> impl IntoResponse {
    let data_dir = state.data_dir.clone();
    let provisioned = tokio::task::spawn_blocking(move || provision_wifi(&data_dir, &body)).await;
    match provisioned.unwrap_or_else(|e| Err(anyhow::anyhow!("Wi-Fi provision task failed: {e}"))) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Shared gate for sensitive Settings actions (same pattern as OTA signing-key
/// rotation): per-IP rate limiting + current admin password + TOTP code when
/// 2FA is on. A paired phone's device token (the passwordless owner
/// credential from the QR claim, PR #88) also satisfies the gate — the
/// first-boot Secure step must work for an owner who never set an admin
/// password. A plain session token does not. Returns
/// `Some(error_response)` when the caller fails the gate, `None` when
/// the action may proceed.
async fn reauth_gate(
    state: &Arc<SharedState>,
    peer: SocketAddr,
    headers: &HeaderMap,
    rate_key: &str,
    action_label: &str,
    password: &str,
    totp_code: Option<&str>,
) -> Option<Response> {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, headers));
    let keys = [ip_key.as_str(), rate_key];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return Some(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(serde_json::json!({
                    "error": format!("Too many failed {action_label} attempts. Retry in {retry_after}s."),
                    "retry_after_seconds": retry_after,
                })),
            )
                .into_response(),
        );
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .map(|v| v.trim().to_string())
        .or_else(|| {
            headers
                .get("x-opensolar-token")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.trim().to_string())
        });
    if let Some(token) = bearer.as_deref() {
        if state.auth.verify_device_token(token) {
            state.auth.rate_limiter.record_success(&keys);
            return None;
        }
    }
    if !state.auth.verify_admin_password(password).await {
        state.auth.rate_limiter.record_failure(&keys);
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": format!("Current admin password is required to {action_label}")
                })),
            )
                .into_response(),
        );
    }
    if state.auth.totp_enabled().await {
        match totp_code.map(str::trim).filter(|s| !s.is_empty()) {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return Some(
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({ "error": "Invalid 2FA TOTP code" })),
                    )
                        .into_response(),
                );
            }
            None => {
                return Some(
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({
                            "error": format!("2FA TOTP code required to {action_label}"),
                            "totp_required": true,
                        })),
                    )
                        .into_response(),
                );
            }
        }
    }
    state.auth.rate_limiter.record_success(&keys);
    None
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeOsPasswordBody {
    /// Current Edge admin password (re-authentication — an authenticated
    /// session alone is not enough to change the OS login). Empty when
    /// the caller presents a paired device token instead.
    #[serde(default)]
    pub current_password: String,
    pub new_password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}

/// Changes the `opensolar` OS user's password from the UI (Phase 2 #15).
/// The daemon runs unprivileged, so this goes through the root-owned
/// helper (`/usr/local/sbin/opensolar-set-os-password`, single-command
/// NOPASSWD sudoers rule). On installs without the helper (dev machines,
/// older images) the answer is an honest 503, never a faked success.
pub async fn post_sys_os_password(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<ChangeOsPasswordBody>,
) -> impl IntoResponse {
    if let Some(err) = reauth_gate(
        &state,
        peer,
        &headers,
        "edge:os-password",
        "change the OS user password",
        &body.current_password,
        body.totp_code.as_deref(),
    )
    .await
    {
        return err;
    }
    if let Err(e) = opensolar_sys::validate_os_password(&body.new_password) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let new_password = body.new_password.clone();
    let res =
        tokio::task::spawn_blocking(move || opensolar_sys::change_os_user_password(&new_password))
            .await;
    match res {
        Ok(Ok(ok)) => {
            Json(serde_json::json!({ "ok": true, "message": ok.message })).into_response()
        }
        Ok(Err(opensolar_sys::ChangeOsPasswordError::Unavailable(msg))) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": msg, "unavailable": true })),
        )
            .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("OS password helper task failed: {e}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeHotspotPasswordBody {
    /// Current Edge admin password (re-authentication, same as the OS
    /// password change above). Empty with a paired device token.
    #[serde(default)]
    pub current_password: String,
    pub new_password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}

/// Changes the setup-hotspot PSK from the UI (Phase 2 #15). Persists to
/// `<data_dir>/sys/hotspot-password` (0600, read by `opensolar-softap.sh`
/// at boot) and applies it live to the `opensolar-setup` connection when
/// `nmcli` is available.
pub async fn post_sys_hotspot_password(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<ChangeHotspotPasswordBody>,
) -> impl IntoResponse {
    if let Some(err) = reauth_gate(
        &state,
        peer,
        &headers,
        "edge:hotspot-password",
        "change the hotspot password",
        &body.current_password,
        body.totp_code.as_deref(),
    )
    .await
    {
        return err;
    }
    if let Err(e) = opensolar_sys::validate_hotspot_password(&body.new_password) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let data_dir = state.data_dir.clone();
    let new_password = body.new_password.clone();
    let res = tokio::task::spawn_blocking(move || {
        opensolar_sys::set_hotspot_password(&data_dir, &new_password)
    })
    .await;
    match res {
        Ok(Ok(ok)) => Json(serde_json::json!({
            "ok": true,
            "applied_live": ok.applied_live,
            "message": ok.message,
        }))
        .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("Hotspot password task failed: {e}") })),
        )
            .into_response(),
    }
}

pub async fn get_sys_ota(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let wd = state.config.load().appliance.ota_watchdog_seconds;
    let data_dir = state.data_dir.clone();
    let ota = tokio::task::spawn_blocking(move || get_ota_state(&data_dir, wd)).await;
    match ota.unwrap_or_else(|e| Err(anyhow::anyhow!("OTA state task failed: {e}"))) {
        Ok(o) => Json(o).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// GET /api/v1/sys/ota/check — real "Check for updates": fetches the
/// signed manifest from the configured `appliance.ota_manifest_url`,
/// verifies its ML-DSA-87 signature when a key is configured (fail
/// closed on a bad signature), and compares versions. Read-only: it
/// never downloads the artifact and never installs anything — apply
/// stays a separate, explicit POST to `/api/v1/sys/ota/apply` with
/// the returned manifest.
pub async fn get_sys_ota_check(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let wd = cfg.appliance.ota_watchdog_seconds;
    let manifest_url = cfg.appliance.ota_manifest_url.clone();
    let key = cfg.appliance.ota_mldsa87_public_key_hex.clone();
    match opensolar_sys::check_ota_update(&state.data_dir, &manifest_url, key.as_deref(), wd).await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyOtaBody {
    pub manifest: OtaReleaseManifest,
}

pub async fn post_sys_ota_apply(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<ApplyOtaBody>,
) -> impl IntoResponse {
    // F3: serialize OTA apply vs rollback — only one OTA operation at
    // a time, so a concurrent apply/rollback pair cannot clobber the
    // shared `current` symlink or `ota-state.json`. Held for the whole
    // apply (including the download): an OTA install is rare and
    // must never overlap another one.
    let _ota_guard = state.ota_lock.lock().await;
    // Strictly verify ONLY against the configured appliance OTA key; fail closed if unset.
    let cfg_key = state
        .config
        .load()
        .appliance
        .ota_mldsa87_public_key_hex
        .clone();
    let allow_offline_file = std::env::var("OPENSOLAR_OTA_ALLOW_OFFLINE_FILE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let opts = opensolar_sys::OtaApplyOptions {
        allow_offline_file,
        ..Default::default()
    };
    match opensolar_sys::apply_signed_ota_update_with_options(
        &state.data_dir,
        &body.manifest,
        cfg_key.as_deref(),
        &opts,
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Panel firmware variants the daemon will serve OTA images for.
/// Allowlist, not a path join of user input: anything else is a 404,
/// which makes traversal structurally impossible.
pub const FIRMWARE_VARIANTS: [&str; 4] =
    ["slint-p4", "agc-p4", "crowpanel-s3", "crowpanel-s3-small"];

/// Largest panel firmware file served (P4 OTA slot is 8 MiB; margin
/// for the manifest and future slots, refuse anything absurd).
const MAX_FIRMWARE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Resolve a firmware file under `{data_dir}/firmware/{variant}/`.
/// `file` is a fixed literal from the route handler, never user input.
fn firmware_file_path(
    data_dir: &std::path::Path,
    variant: &str,
    file: &str,
) -> Option<std::path::PathBuf> {
    if !FIRMWARE_VARIANTS.contains(&variant) {
        return None;
    }
    Some(data_dir.join("firmware").join(variant).join(file))
}

/// GET /api/v1/firmware/{variant}/manifest.json and .../firmware.bin
///
/// Serves the signed ESP32 panel firmware placed by the release
/// process under `{data_dir}/firmware/{variant}/` (see
/// firmware/esp32/OTA.md). Public on the LAN by design: panels hold
/// no credentials, the manifest carries no secrets, and the panel
/// verifies the RSA-3072 signature + SHA-256 before writing flash —
/// a tampered or substituted image is refused on-device. The daemon
/// itself never signs or modifies these files.
async fn serve_firmware_file(
    state: &SharedState,
    variant: &str,
    file: &str,
    content_type: &str,
) -> Response {
    let Some(path) = firmware_file_path(&state.data_dir, variant, file) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown firmware variant" })),
        )
            .into_response();
    };
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) if m.is_file() => m,
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({
                    "error": "no firmware published for variant",
                    "variant": variant,
                })),
            )
                .into_response();
        }
    };
    if meta.len() > MAX_FIRMWARE_FILE_BYTES {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "firmware file too large" })),
        )
            .into_response();
    }
    // Phase 1.2 (audit 2.3): stream the image (ReaderStream) —
    // never buffer a multi-MiB firmware file in RAM per panel poll.
    match tokio::fs::File::open(&path).await {
        Ok(file) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type.to_string()),
                (header::CONTENT_LENGTH, meta.len().to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file)),
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "no firmware published for variant",
                "variant": variant,
            })),
        )
            .into_response(),
    }
}

pub async fn get_firmware_manifest(
    State(state): State<Arc<SharedState>>,
    Path(variant): Path<String>,
) -> Response {
    serve_firmware_file(&state, &variant, "manifest.json", "application/json").await
}

pub async fn get_firmware_image(
    State(state): State<Arc<SharedState>>,
    Path(variant): Path<String>,
) -> Response {
    serve_firmware_file(&state, &variant, "firmware.bin", "application/octet-stream").await
}

pub async fn post_sys_ota_rollback(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    // F3: same serialization as apply — see `post_sys_ota_apply`.
    let _ota_guard = state.ota_lock.lock().await;
    let cfg_key = state
        .config
        .load()
        .appliance
        .ota_mldsa87_public_key_hex
        .clone();
    let data_dir = state.data_dir.clone();
    let rolled =
        tokio::task::spawn_blocking(move || rollback_ota_version(&data_dir, cfg_key.as_deref()))
            .await;
    match rolled.unwrap_or_else(|e| Err(anyhow::anyhow!("OTA rollback task failed: {e}"))) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Restores a stored plugin API token when the client sends the redacted
/// sentinel (`"***"`) back, exactly like `AppConfig::preserve_redacted_secrets_from`
/// does for PUT /api/v1/config. Without this, the Ecosystem UI — which only
/// ever receives the redacted value from GET /api/v1/config — would store the
/// literal string `"***"` as the token (or `null`, wiping a stored Amber /
/// Shelly token entirely) on every plugin save.
pub fn preserve_redacted_plugin_tokens(incoming: &mut PluginsConfig, existing: &PluginsConfig) {
    if incoming.spot_tariff.api_token.as_deref() == Some(REDACTED_SECRET) {
        incoming.spot_tariff.api_token = existing.spot_tariff.api_token.clone();
    }
    if incoming.smart_meter.api_token.as_deref() == Some(REDACTED_SECRET) {
        incoming.smart_meter.api_token = existing.smart_meter.api_token.clone();
    }
}

/// Returns a cloned copy of `PluginsConfig` with non-empty API tokens replaced
/// by `REDACTED_SECRET` (`"***"`) so `PUT /api/v1/plugins/config` never echoes
/// plaintext stored secrets back to the caller.
pub fn redact_plugins_config(plugins: &PluginsConfig) -> PluginsConfig {
    let mut out = plugins.clone();
    if out
        .spot_tariff
        .api_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        out.spot_tariff.api_token = Some(REDACTED_SECRET.to_string());
    }
    if out
        .smart_meter
        .api_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        out.smart_meter.api_token = Some(REDACTED_SECRET.to_string());
    }
    out
}

pub async fn put_plugins_config(
    State(state): State<Arc<SharedState>>,
    Json(mut plugins): Json<PluginsConfig>,
) -> impl IntoResponse {
    {
        let _w = state.config.lock_writes().await;
        // Never let a redacted sentinel or a draft `null` overwrite a stored
        // token: "***" means "unchanged", and the web UI only ever sends
        // `null` when the user explicitly clicks "Clear token".
        preserve_redacted_plugin_tokens(&mut plugins, &state.config.load().plugins);
        let (_, cfg) = state.config.update(|c| c.plugins = plugins.clone());
        if let Err(e) = state.storage.save_config_arc_async(cfg).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    }
    let fresh = fetch_spot_tariff_schedule(&plugins.spot_tariff).await;
    *state.spot_schedule.write().await = Some(fresh);
    Json(redact_plugins_config(&plugins)).into_response()
}

/// An ML-DSA-87 OTA release-signing public key is 2,592 bytes = 5,184 hex
/// chars. Anything else is rejected so a typo can never brick OTA verification.
pub fn validate_ota_mldsa87_public_key_hex(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.len() != MLDSA87_PUBLIC_KEY_HEX_CHARS || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "OTA public key must be 5184 hex characters (2592-byte ML-DSA-87 public key)"
                .to_string(),
        );
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateOtaKeyBody {
    pub public_key_hex: String,
    /// Current admin password is required to re-authenticate OTA signing-key rotation.
    pub password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}

/// Dedicated OTA signing-key rotation. PUT /api/v1/config deliberately
/// forbids changing `appliance.ota_mldsa87_public_key_hex` (see
/// `validate_and_clamp_config`), so rotation goes through this endpoint
/// only — admin-authenticated, re-authenticated with the current admin
/// password (+ TOTP code when 2FA is enabled), rate-limited, validated, and
/// persisted to the same config store.
pub async fn post_sys_ota_rotate_key(
    State(state): State<Arc<SharedState>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<RotateOtaKeyBody>,
) -> impl IntoResponse {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:ota-key"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed OTA key rotation attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    if !state.auth.verify_admin_password(&body.password).await {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "Current admin password is required to rotate the OTA signing key"
            })),
        )
            .into_response();
    }

    if state.auth.totp_enabled().await {
        match body
            .totp_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": "Invalid 2FA TOTP code" })),
                )
                    .into_response();
            }
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "2FA TOTP code required to rotate OTA signing key",
                        "totp_required": true,
                    })),
                )
                    .into_response();
            }
        }
    }

    if let Err(e) = validate_ota_mldsa87_public_key_hex(&body.public_key_hex) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    state.auth.rate_limiter.record_success(&keys);
    let key = body.public_key_hex.trim().to_lowercase();
    let fingerprint = key.chars().take(8).collect::<String>();
    {
        let _w = state.config.lock_writes().await;
        let (_, cfg) = state
            .config
            .update(|c| c.appliance.ota_mldsa87_public_key_hex = Some(key));
        if let Err(e) = state.storage.save_config_arc_async(cfg).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    }
    Json(serde_json::json!({
        "ok": true,
        "fingerprint": fingerprint,
        "message": format!(
            "OTA signing key rotated (fingerprint {fingerprint}…). Future OTA releases must be signed with the new key."
        ),
    }))
    .into_response()
}

pub async fn get_spot_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    if let Some(cached) = state.spot_schedule.read().await.clone() {
        return Json(cached).into_response();
    }
    let cfg = state.config.load().plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}

pub async fn post_refresh_spot_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}

pub async fn get_smart_meter_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.smart_meter.clone();
    let reading = poll_smart_meter(&cfg).await;
    Json(reading).into_response()
}

pub async fn get_ev_charger_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_deref()).await;
    Json(status).into_response()
}

pub async fn post_ev_charger_control(
    State(state): State<Arc<SharedState>>,
    Json(cmd): Json<EvControlCommand>,
) -> impl IntoResponse {
    let cfg = state.config.load().plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_deref()).await;
    match dispatch_ev_control(&cfg, &cmd, &status.recommendation).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Evaluate the OTA boot watchdog once: if an upgrade slot is still `pending_health_confirm`
/// past `appliance.ota_watchdog_seconds`, roll back `versions/current` to the verified previous slot.
pub fn run_ota_boot_watchdog_check(
    data_dir: &std::path::Path,
    appliance: &ApplianceConfig,
    now: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<Option<opensolar_sys::OtaActionResult>> {
    opensolar_sys::enforce_ota_boot_watchdog(
        data_dir,
        appliance.ota_watchdog_seconds.max(15),
        appliance.ota_mldsa87_public_key_hex.as_deref(),
        now,
    )
}

/// Spawn a periodic 15-second OTA boot watchdog loop so any staged/booted slot that fails to
/// confirm healthy within `ota_watchdog_seconds` is automatically rolled back to the verified previous slot.
pub fn spawn_ota_boot_watchdog(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            interval.tick().await;
            let appliance = state.config.load().appliance.clone();
            let data_dir = state.data_dir.clone();
            let now = chrono::Utc::now();
            match tokio::task::spawn_blocking(move || {
                run_ota_boot_watchdog_check(&data_dir, &appliance, now)
            })
            .await
            {
                Ok(Ok(Some(res))) => {
                    tracing::error!(
                        "OTA boot watchdog rolled back unconfirmed slot to {}: {}",
                        res.active_version,
                        res.message
                    );
                    let _ = state
                        .storage
                        .record_alert_async("critical", "OTA Boot Watchdog Rollback", &res.message)
                        .await;
                }
                Ok(Err(e)) => {
                    tracing::warn!("OTA boot watchdog check error: {e}");
                }
                Err(e) => {
                    tracing::error!("OTA boot watchdog task join error: {e}");
                }
                Ok(Ok(None)) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_plugins(spot: Option<&str>, meter: Option<&str>) -> PluginsConfig {
        let mut p = PluginsConfig::default();
        p.spot_tariff.api_token = spot.map(|s| s.to_string());
        p.smart_meter.api_token = meter.map(|s| s.to_string());
        p
    }

    #[test]
    fn redacted_sentinel_preserves_stored_plugin_tokens() {
        let existing = token_plugins(Some("amber-live-token"), Some("shelly-token"));
        let mut incoming = token_plugins(Some("***"), Some("***"));
        preserve_redacted_plugin_tokens(&mut incoming, &existing);
        assert_eq!(
            incoming.spot_tariff.api_token.as_deref(),
            Some("amber-live-token")
        );
        assert_eq!(
            incoming.smart_meter.api_token.as_deref(),
            Some("shelly-token")
        );
    }

    #[test]
    fn explicit_null_clears_token_and_new_token_replaces() {
        let existing = token_plugins(Some("amber-live-token"), Some("shelly-token"));
        // Explicit clear (user clicked "Clear token") is honoured.
        let mut incoming = token_plugins(None, Some("new-meter-token"));
        preserve_redacted_plugin_tokens(&mut incoming, &existing);
        assert_eq!(incoming.spot_tariff.api_token, None);
        assert_eq!(
            incoming.smart_meter.api_token.as_deref(),
            Some("new-meter-token")
        );
        // A fresh draft with no stored token stays null instead of gaining "***".
        let existing_empty = token_plugins(None, None);
        let mut incoming = token_plugins(Some("***"), Some("***"));
        preserve_redacted_plugin_tokens(&mut incoming, &existing_empty);
        assert_eq!(incoming.spot_tariff.api_token, None);
        assert_eq!(incoming.smart_meter.api_token, None);
    }

    #[test]
    fn ota_key_validation_accepts_5184_hex_and_rejects_everything_else() {
        assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(2592)).is_ok());
        assert!(validate_ota_mldsa87_public_key_hex(&"AB".repeat(2592)).is_ok());
        assert!(validate_ota_mldsa87_public_key_hex("deadbeef").is_err());
        assert!(validate_ota_mldsa87_public_key_hex(&"zz".repeat(2592)).is_err());
        assert!(validate_ota_mldsa87_public_key_hex("").is_err());
        assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(2593)).is_err());
        // Old 64-char Ed25519 length is not a key anymore
        assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(32)).is_err());
    }
    #[test]
    fn firmware_path_allowlist_rejects_traversal_and_unknown_variants() {
        let dir = std::path::Path::new("/data");
        for v in FIRMWARE_VARIANTS {
            assert_eq!(
                firmware_file_path(dir, v, "manifest.json"),
                Some(dir.join("firmware").join(v).join("manifest.json"))
            );
        }
        for bad in [
            "../etc",
            "..",
            "slint-p4/../agc-p4",
            "unknown",
            "",
            "SLINT-P4",
        ] {
            assert_eq!(firmware_file_path(dir, bad, "firmware.bin"), None, "{bad}");
        }
    }
}
