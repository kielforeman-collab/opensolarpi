use crate::poller::SharedState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use opensolar_core::{AgsRelayMode, OffGridConfig};
use opensolar_offgrid::{
    compute_autonomy_forecast, create_encrypted_backup, dispatch_shelly_relay,
    evaluate_offgrid_diagnostics, list_backups, verify_encrypted_backup, AgsPersistedStats,
    AgsStatus, AutonomyForecast, BackupInventory, LoadManagerStatus, OffGridHealthReport,
    VirtualCanBmsStatus,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const AGS_STATS_KV_KEY: &str = "offgrid_ags_stats";

pub fn load_ags_stats(storage: &opensolar_storage::Storage) -> AgsPersistedStats {
    storage
        .load_kv(AGS_STATS_KV_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<AgsPersistedStats>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_ags_stats(storage: &opensolar_storage::Storage, stats: &AgsPersistedStats) {
    if let Ok(json) = serde_json::to_string(stats) {
        let _ = storage.save_kv(AGS_STATS_KV_KEY, &json);
    }
}

/// 5-second background off-grid supervisor loop:
/// Evaluates Generator AGS, Virtual CAN-BMS cold/taper guard, and tiered load shedding / dump loads.
/// Periodically persists generator runtime/fuel stats to SQLite WAL (SD-card safe).
pub fn spawn_offgrid_supervisor(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick_count: u64 = 0;
        let mut last_relay_state: Option<bool> = None;

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            tick_count += 1;

            let cfg = state.config.read().await.clone();
            let snap = state.latest.read().await.clone();
            let now = Utc::now();

            let (ags_status, stats_snapshot) = {
                let mut ags = state.offgrid_ags.write().await;
                let st = ags.evaluate(&cfg.offgrid.ags, snap.as_ref(), cfg.tz_offset_hours, now);
                (st, ags.stats.clone())
            };

            // Actuate Shelly dry-contact relay only on state edge transitions
            if cfg.offgrid.ags.enabled && cfg.offgrid.ags.relay_mode == AgsRelayMode::ShellyRelay {
                if last_relay_state != Some(ags_status.relay_energized) {
                    let ok = dispatch_shelly_relay(
                        &cfg.offgrid.ags.relay_target,
                        ags_status.relay_energized,
                    )
                    .await;
                    tracing::info!(
                        "AGS Shelly relay {} -> on={} (delivered={ok})",
                        cfg.offgrid.ags.relay_target,
                        ags_status.relay_energized
                    );
                    last_relay_state = Some(ags_status.relay_energized);
                }
            }

            {
                let mut can_bms = state.offgrid_can_bms.write().await;
                let _ = can_bms.evaluate(&cfg.offgrid.can_bms, snap.as_ref());
            }

            {
                let mut loads = state.offgrid_loads.write().await;
                let _ = loads.evaluate(&cfg.offgrid.load_shedding, snap.as_ref(), now);
            }

            // Persist AGS runtime/fuel/oil counters every 60s (12 ticks)
            if tick_count % 12 == 0 {
                save_ags_stats(&state.storage, &stats_snapshot);
            }
        }
    })
}

#[derive(Debug, Serialize)]
pub struct OffGridDashboardResponse {
    pub config: OffGridConfig,
    pub ags: AgsStatus,
    pub can_bms: VirtualCanBmsStatus,
    pub loads: LoadManagerStatus,
    pub autonomy: AutonomyForecast,
    pub diagnostics: OffGridHealthReport,
    pub backups: BackupInventory,
}

pub async fn get_offgrid_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let snap = state.latest.read().await.clone();
    let forecast = state.forecast.read().await.clone();
    let now = Utc::now();

    let history = state
        .storage
        .query_history(
            (now - chrono::Duration::hours(24)).timestamp(),
            now.timestamp(),
            60,
        )
        .unwrap_or_default();

    let ags = {
        let mut a = state.offgrid_ags.write().await;
        a.evaluate(&cfg.offgrid.ags, snap.as_ref(), cfg.tz_offset_hours, now)
    };
    let can_bms = {
        let mut c = state.offgrid_can_bms.write().await;
        c.evaluate(&cfg.offgrid.can_bms, snap.as_ref())
    };
    let loads = {
        let mut l = state.offgrid_loads.write().await;
        l.evaluate(&cfg.offgrid.load_shedding, snap.as_ref(), now)
    };
    let autonomy = compute_autonomy_forecast(
        &cfg.offgrid,
        snap.as_ref(),
        &history,
        forecast.as_ref(),
    );
    let diagnostics = evaluate_offgrid_diagnostics(snap.as_ref(), &history, now);
    let backups = list_backups(&state.data_dir, &cfg.offgrid.backup);

    Json(OffGridDashboardResponse {
        config: cfg.offgrid,
        ags,
        can_bms,
        loads,
        autonomy,
        diagnostics,
        backups,
    })
    .into_response()
}

pub async fn put_offgrid_config(
    State(state): State<Arc<SharedState>>,
    Json(offgrid): Json<OffGridConfig>,
) -> impl IntoResponse {
    let mut cfg = state.config.write().await;
    cfg.offgrid = offgrid.clone();
    if let Err(e) = state.storage.save_config(&cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response();
    }
    Json(offgrid).into_response()
}

#[derive(Debug, Deserialize)]
pub struct AgsCommandBody {
    /// `start` | `stop` | `exercise` | `auto` | `log_oil_change` | `log_fuel`
    pub command: String,
    pub fuel_units: Option<f64>,
}

pub async fn post_ags_command(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<AgsCommandBody>,
) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let (message, status, stats) = {
        let mut ags = state.offgrid_ags.write().await;
        let msg = ags.apply_manual_command(&body.command, body.fuel_units, now);
        let st = ags.evaluate(&cfg.offgrid.ags, snap.as_ref(), cfg.tz_offset_hours, now);
        (msg, st, ags.stats.clone())
    };
    save_ags_stats(&state.storage, &stats);

    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": status,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct LoadOverrideBody {
    /// `shed` (load-shed tier) or `dump` (opportunity dump load)
    pub kind: String,
    pub id: String,
    /// `shed` / `force_on`, `restore` / `force_off`, or `auto`
    pub mode: String,
}

pub async fn post_load_override(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<LoadOverrideBody>,
) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let (message, status) = {
        let mut loads = state.offgrid_loads.write().await;
        let msg = loads.set_override(&body.kind, &body.id, &body.mode, now);
        let st = loads.evaluate(&cfg.offgrid.load_shedding, snap.as_ref(), now);
        (msg, st)
    };

    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": status,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct RunBackupBody {
    pub passphrase: String,
}

pub async fn post_offgrid_backup_run(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<RunBackupBody>,
) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    match create_encrypted_backup(&state.storage, &state.data_dir, &cfg, &body.passphrase) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct VerifyBackupBody {
    pub filename: String,
    pub passphrase: String,
}

pub async fn post_offgrid_backup_verify(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<VerifyBackupBody>,
) -> impl IntoResponse {
    if body.filename.contains('/') || body.filename.contains("..") {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid backup filename" })),
        )
            .into_response();
    }
    let cfg = state.config.read().await.clone();
    let dir = opensolar_offgrid::resolve_backup_dir(&state.data_dir, &cfg.offgrid.backup);
    let path: PathBuf = dir.join(&body.filename);
    match verify_encrypted_backup(&path, &body.passphrase) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
