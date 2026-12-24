//! Handlers moved verbatim from `main.rs` (config).

use crate::poller::SharedState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use opensolar_core::validate_settings_bounds;
use opensolar_core::AppConfig;
use opensolar_core::RegisterSpace;
use opensolar_core::TransportConfig;
use opensolar_drivers::ProfileRegistry;
use opensolar_hal::discover_serial_ports;
use opensolar_hal::scan_registers;
use opensolar_mqtt::generate_mosquitto_bridge_config;
use serde::Deserialize;
use std::sync::Arc;

pub(crate) async fn list_profiles(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let list: Vec<_> = state.profiles.list().into_iter().cloned().collect();
    Json(list)
}

pub(crate) async fn get_config(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    Json(cfg.to_redacted_json())
}

/// Factory defaults from the daemon's own config schema
/// (`AppConfig::default()`), for Settings "Reset to defaults".
/// The UI copies a panel's slice into its draft; nothing is saved
/// until the operator presses that panel's Save. Identity fields
/// (site id/name, devices, channels, remote claim) are never reset
/// by the UI.
pub(crate) async fn get_config_defaults() -> impl IntoResponse {
    Json(AppConfig::default().to_redacted_json())
}

pub(crate) fn validate_and_clamp_config(
    new_cfg: &mut AppConfig,
    existing: &AppConfig,
    profiles: &ProfileRegistry,
) -> std::result::Result<(), String> {
    new_cfg.preserve_redacted_secrets_from(existing);

    // Forbid rotating OTA release signing public key via generic PUT /api/v1/config
    if new_cfg.appliance.ota_mldsa87_public_key_hex != existing.appliance.ota_mldsa87_public_key_hex
    {
        return Err(
            "Changing appliance.ota_mldsa87_public_key_hex is forbidden via PUT /api/v1/config; use a dedicated OTA key-rotation flow."
                .into(),
        );
    }

    // Validate device IDs (non-empty, safe slug, no duplicates), profile_ids, and transport fields
    let mut seen_ids = std::collections::HashSet::new();
    for dev in &new_cfg.devices {
        let id = dev.id.trim();
        if id.is_empty()
            || id.contains('/')
            || id.contains("..")
            || id.chars().any(char::is_whitespace)
        {
            return Err(format!("Invalid device id '{}'", dev.id));
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(format!("Duplicate device id '{id}'"));
        }
        if profiles.get(&dev.profile_id).is_none() {
            return Err(format!(
                "Unknown profile_id '{}' for device '{id}'",
                dev.profile_id
            ));
        }
        match &dev.transport {
            TransportConfig::ModbusTcp { host, port, .. }
            | TransportConfig::RtuOverTcp { host, port, .. } => {
                if host.trim().is_empty() || *port == 0 {
                    return Err(format!("Device '{id}' has invalid TCP transport host/port"));
                }
            }
            TransportConfig::ModbusRtu {
                port, baud_rate, ..
            }
            | TransportConfig::PassiveRs485 {
                port, baud_rate, ..
            } => {
                if port.trim().is_empty() || *baud_rate == 0 {
                    return Err(format!(
                        "Device '{id}' has invalid serial transport port/baud"
                    ));
                }
            }
        }
    }

    // Reject out-of-range Settings numbers (bounds mirror the
    // Settings UI inputs; see opensolar_core::validate_settings_bounds).
    validate_settings_bounds(new_cfg)?;

    // Clamp control caps and polling/storage intervals to safe bounds
    new_cfg.control.default_daily_write_cap = new_cfg.control.default_daily_write_cap.clamp(1, 500);
    new_cfg.poll_interval_ms = new_cfg.poll_interval_ms.clamp(500, 30_000);
    new_cfg.storage_flush_interval_s = new_cfg.storage_flush_interval_s.clamp(5, 300);
    new_cfg.appliance.ota_watchdog_seconds = new_cfg.appliance.ota_watchdog_seconds.clamp(15, 600);

    Ok(())
}

pub(crate) async fn put_config(
    State(state): State<Arc<SharedState>>,
    Json(mut new_cfg): Json<AppConfig>,
) -> Response {
    // F4 race fix: validate, save, and publish under ONE config write
    // lock. Previously validation ran under a read lock, the save went
    // to SQLite, and the publish took a separate write lock — two
    // concurrent PUTs could interleave as A-save, B-save, B-publish,
    // A-publish, leaving the DB holding B while memory held A. The
    // guard is held across the `spawn_blocking` save await; that is
    // one short SQLite upsert, and no other lock is taken while it is
    // held. The settings cache is cleared after the guard drops (it
    // was never nested under the config lock anywhere).
    let mut cfg_guard = state.config.write().await;
    if let Err(msg) = validate_and_clamp_config(&mut new_cfg, &cfg_guard, &state.profiles) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": msg})),
        )
            .into_response();
    }
    let storage = Arc::clone(&state.storage);
    let cfg_to_save = new_cfg.clone();
    match tokio::task::spawn_blocking(move || storage.save_config(&cfg_to_save)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    }
    *cfg_guard = new_cfg.clone();
    drop(cfg_guard);
    *state.settings_cache.write().await = None;
    Json(new_cfg.to_redacted_json()).into_response()
}

pub(crate) async fn get_serial_ports() -> impl IntoResponse {
    Json(discover_serial_ports())
}

#[derive(Deserialize)]
pub(crate) struct ModbusScanRequest {
    transport: TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: Option<u64>,
}

pub(crate) async fn post_modbus_scan(Json(req): Json<ModbusScanRequest>) -> Response {
    if req.count == 0 || req.count > 256 || req.timeout_ms.map(|v| v > 10000).unwrap_or(false) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"count must be 1..=256 and timeout_ms <= 10000"})),
        )
            .into_response();
    }
    match scan_registers(
        &req.transport,
        req.space,
        req.start,
        req.count,
        req.timeout_ms.unwrap_or(1500),
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

pub(crate) async fn get_mqtt_bridge(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let bridge = generate_mosquitto_bridge_config("<RASPBERRY_PI_LAN_IP>", &cfg.mqtt);
    Json(serde_json::json!({ "mosquitto_bridge_conf": bridge }))
}
