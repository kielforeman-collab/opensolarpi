use crate::poller::SharedState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use opensolar_core::{ApplianceConfig, HdmiMode, PluginsConfig};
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

pub async fn put_plugins_config(
    State(state): State<Arc<SharedState>>,
    Json(plugins): Json<PluginsConfig>,
) -> impl IntoResponse {
    {
        let mut cfg = state.config.write().await;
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
    Json(plugins).into_response()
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
        appliance.ota_watchdog_seconds.max(15) as u64,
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
