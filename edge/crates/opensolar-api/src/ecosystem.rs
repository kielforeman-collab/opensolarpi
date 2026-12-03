use crate::poller::SharedState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use opensolar_core::{config::REDACTED_SECRET, ApplianceConfig, HdmiMode, PluginsConfig};
use opensolar_plugins::{
    dispatch_ev_control, fetch_spot_tariff_schedule, poll_ev_charger, poll_smart_meter,
    EvControlCommand,
};
use opensolar_sys::{
    apply_hdmi_mode, detect_wifi_status, get_ota_state, provision_wifi, read_hdmi_status,
    rollback_ota_version, HdmiStatus, OtaReleaseManifest, OtaState, WifiProvisionRequest,
    WifiProvisioningStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Serialize)]
pub struct ApplianceSystemStatus {
    pub hdmi: HdmiStatus,
    pub wifi: WifiProvisioningStatus,
    pub ota: OtaState,
    pub appliance: ApplianceConfig,
}

pub async fn get_sys_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let hdmi = read_hdmi_status(&state.data_dir, cfg.appliance.hdmi_mode);
    let wifi = detect_wifi_status(
        &cfg.appliance.softap_ssid_prefix,
        cfg.appliance.ble_onboarding_enabled,
    );
    let ota = match get_ota_state(&state.data_dir, cfg.appliance.ota_watchdog_seconds) {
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
        appliance: cfg.appliance,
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
    match apply_hdmi_mode(&state.data_dir, body.mode) {
        Ok(res) => {
            let mut cfg = state.config.write().await;
            cfg.appliance.hdmi_mode = body.mode;
            let _ = state.storage.save_config(&cfg);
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
    match provision_wifi(&state.data_dir, &body) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

pub async fn get_sys_ota(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let wd = state.config.read().await.appliance.ota_watchdog_seconds;
    match get_ota_state(&state.data_dir, wd) {
        Ok(o) => Json(o).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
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
    // Strictly verify ONLY against the configured appliance OTA key; fail closed if unset.
    let cfg_key = state.config.read().await.appliance.ota_public_key_hex.clone();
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

pub async fn post_sys_ota_rollback(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg_key = state.config.read().await.appliance.ota_public_key_hex.clone();
    match rollback_ota_version(&state.data_dir, cfg_key.as_deref()) {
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
        let mut cfg = state.config.write().await;
        // Never let a redacted sentinel or a draft `null` overwrite a stored
        // token: "***" means "unchanged", and the web UI only ever sends
        // `null` when the user explicitly clicks "Clear token".
        preserve_redacted_plugin_tokens(&mut plugins, &cfg.plugins);
        cfg.plugins = plugins.clone();
        if let Err(e) = state.storage.save_config(&cfg) {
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

/// An Ed25519 OTA release-signing public key is 32 bytes = 64 hex chars.
/// Anything else is rejected so a typo can never brick OTA verification.
pub fn validate_ota_public_key_hex(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.len() != 64 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "OTA public key must be 64 hex characters (32-byte Ed25519 public key)".to_string(),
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
/// forbids changing `appliance.ota_public_key_hex` (see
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
        match body.totp_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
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

    if let Err(e) = validate_ota_public_key_hex(&body.public_key_hex) {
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
        let mut cfg = state.config.write().await;
        cfg.appliance.ota_public_key_hex = Some(key);
        if let Err(e) = state.storage.save_config(&cfg) {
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
    let cfg = state.config.read().await.plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}

pub async fn post_refresh_spot_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}

pub async fn get_smart_meter_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.plugins.smart_meter.clone();
    let reading = poll_smart_meter(&cfg).await;
    Json(reading).into_response()
}

pub async fn get_ev_charger_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_ref()).await;
    Json(status).into_response()
}

pub async fn post_ev_charger_control(
    State(state): State<Arc<SharedState>>,
    Json(cmd): Json<EvControlCommand>,
) -> impl IntoResponse {
    let cfg = state.config.read().await.plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_ref()).await;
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
        appliance.ota_public_key_hex.as_deref(),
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
            let appliance = state.config.read().await.appliance.clone();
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
                    let storage = Arc::clone(&state.storage);
                    let msg = res.message.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        storage.record_alert("critical", "OTA Boot Watchdog Rollback", &msg)
                    })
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
        assert_eq!(incoming.spot_tariff.api_token.as_deref(), Some("amber-live-token"));
        assert_eq!(incoming.smart_meter.api_token.as_deref(), Some("shelly-token"));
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
    fn ota_key_validation_accepts_64_hex_and_rejects_everything_else() {
        assert!(validate_ota_public_key_hex(&"ab".repeat(32)).is_ok());
        assert!(validate_ota_public_key_hex(&"AB".repeat(32)).is_ok());
        assert!(validate_ota_public_key_hex("deadbeef").is_err());
        assert!(validate_ota_public_key_hex(&"zz".repeat(32)).is_err());
        assert!(validate_ota_public_key_hex("").is_err());
        assert!(validate_ota_public_key_hex(&"ab".repeat(33)).is_err());
    }
}
