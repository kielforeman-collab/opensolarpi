use crate::control::execute_audited_write;
use crate::poller::SharedState;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use opensolar_core::{
    validate_offgrid_bounds, AgsRelayMode, OffGridConfig, WriteRequest, WriteSource,
};
use opensolar_drivers::ProfileRegistry;
use opensolar_offgrid::{
    actuate_circuit_relay, compute_autonomy_forecast, create_encrypted_backup,
    device_download_passphrase, dispatch_gpio_pin, dispatch_gpio_pin_async, dispatch_meshtastic,
    dispatch_shelly_relay, evaluate_offgrid_diagnostics, evaluate_parallel_stack, list_backups,
    poll_homestead_sensors, read_live_shunt_cached, resolve_backup_passphrase,
    restore_encrypted_backup, verify_encrypted_backup, AgsPersistedStats, AgsStatus,
    AutonomyForecast, BackupInventory, HardwareGuardStatus, HomesteadSensorSnapshot,
    LoadManagerStatus, LocalAlertingStatus, OffGridHealthReport, ParallelStackReport,
    VirtualCanBmsStatus,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

/// Dedicated Modbus setting key required on an inverter profile for `AgsRelayMode::InverterDryContact`.
/// We intentionally NEVER fall back to `ac_charge_enable` (which enables grid/AC charging, not a generator starter).
pub(crate) const GENERATOR_DRY_CONTACT_SETTING_KEY: &str = "generator_dry_contact_enable";
const ACTUATION_ALERT_FAILURE_THRESHOLD: u32 = 3;

/// Validates whether the configured AGS relay mode is supported by the target device's profile.
/// Returns `Err(reason)` if `AgsRelayMode::InverterDryContact` is enabled for a device whose
/// profile does not declare an explicit `generator_dry_contact_enable` register.
pub fn validate_ags_relay_support(
    cfg: &opensolar_core::AppConfig,
    profiles: &ProfileRegistry,
) -> Result<(), String> {
    if !cfg.offgrid.ags.enabled || cfg.offgrid.ags.relay_mode != AgsRelayMode::InverterDryContact {
        return Ok(());
    }
    let has_gen_reg = cfg
        .devices
        .iter()
        .find(|d| d.id == cfg.offgrid.ags.relay_target)
        .and_then(|d| profiles.get(&d.profile_id))
        .map(|p| {
            p.settings
                .iter()
                .any(|s| s.key == GENERATOR_DRY_CONTACT_SETTING_KEY)
        })
        .unwrap_or(false);
    if has_gen_reg {
        Ok(())
    } else {
        Err(format!(
            "Inverter `{}` profile does not declare `{GENERATOR_DRY_CONTACT_SETTING_KEY}`; InverterDryContact mode is unsupported on this profile — configure `shelly_relay` or `gpio_pin` instead",
            cfg.offgrid.ags.relay_target
        ))
    }
}

/// Execute one AGS actuation step with one-shot refusal latching for unsupported `InverterDryContact`
/// configs (fails once with a clear fault + single alert, never loops alerts every 5s).
pub(crate) fn automation_actuation_allowed(cfg: &opensolar_core::AppConfig) -> bool {
    !cfg.read_only_mode && !cfg.control.global_dry_run && cfg.control.allow_automation_writes
}
pub(crate) async fn run_ags_actuation_tick(
    state: &SharedState,
    cfg: &opensolar_core::AppConfig,
    ags_status: &AgsStatus,
    now: chrono::DateTime<Utc>,
    last_ags_relay: &mut Option<bool>,
    unsupported_dry_contact_latched: &mut Option<String>,
) {
    if !cfg.offgrid.ags.enabled {
        *unsupported_dry_contact_latched = None;
        return;
    }

    if let Err(refusal) = validate_ags_relay_support(cfg, &state.profiles) {
        if unsupported_dry_contact_latched.as_deref() == Some(cfg.offgrid.ags.relay_target.as_str())
        {
            // Already refused and alerted once for this unsupported target — do not loop alerts
            return;
        }
        *unsupported_dry_contact_latched = Some(cfg.offgrid.ags.relay_target.clone());
        tracing::error!("AGS configuration unsupported (refusing once): {refusal}");
        {
            let mut ags = state.offgrid_ags.write().await;
            ags.record_unsupported_mode(&refusal, now);
        }
        let storage = Arc::clone(&state.storage);
        let msg = refusal.clone();
        let _ = tokio::task::spawn_blocking(move || {
            storage.record_alert("warning", "AGS InverterDryContact Unsupported", &msg)
        })
        .await;
        return;
    }
    *unsupported_dry_contact_latched = None;

    if ags_status.relay_energized && !automation_actuation_allowed(cfg) {
        return;
    }
    if *last_ags_relay == Some(ags_status.relay_energized) {
        return;
    }

    let (ok, detail) = match cfg.offgrid.ags.relay_mode {
        AgsRelayMode::ShellyRelay => {
            let ok =
                dispatch_shelly_relay(&cfg.offgrid.ags.relay_target, ags_status.relay_energized)
                    .await;
            (
                ok,
                format!(
                    "AGS Shelly relay {} -> on={} (ok={ok})",
                    cfg.offgrid.ags.relay_target, ags_status.relay_energized
                ),
            )
        }
        AgsRelayMode::GpioPin => {
            let target = cfg.offgrid.ags.relay_target.clone();
            let energized = ags_status.relay_energized;
            let ok = tokio::task::spawn_blocking(move || dispatch_gpio_pin(&target, energized))
                .await
                .unwrap_or(false);
            (
                ok,
                format!(
                    "AGS GPIO pin {} -> on={} (ok={ok})",
                    cfg.offgrid.ags.relay_target, ags_status.relay_energized
                ),
            )
        }
        AgsRelayMode::InverterDryContact => {
            let req = WriteRequest {
                device_id: cfg.offgrid.ags.relay_target.clone(),
                setting_key: GENERATOR_DRY_CONTACT_SETTING_KEY.into(),
                value: if ags_status.relay_energized { 1.0 } else { 0.0 },
                source: WriteSource::Automation,
                dry_run: false,
                reason: Some(format!("AGS: {}", ags_status.active_reason)),
            };
            let res = execute_audited_write(state, req).await;
            let ok = matches!(
                res.status,
                opensolar_core::WriteStatus::Applied | opensolar_core::WriteStatus::Unchanged
            );
            (
                ok,
                format!(
                    "AGS InverterDryContact {} -> {:?}: {}",
                    cfg.offgrid.ags.relay_target, res.status, res.message
                ),
            )
        }
        AgsRelayMode::DryRun => (true, "AGS DryRun mode".into()),
    };

    if ok {
        tracing::info!("{detail}");
        *last_ags_relay = Some(ags_status.relay_energized);
        let mut ags = state.offgrid_ags.write().await;
        ags.record_actuation_result(true, &detail, now);
    } else {
        tracing::error!("AGS actuation FAILED (will retry next tick): {detail}");
        let should_alert = {
            let mut ags = state.offgrid_ags.write().await;
            ags.record_actuation_result(false, &detail, now)
        };
        if should_alert {
            let storage = Arc::clone(&state.storage);
            let msg = detail.clone();
            let _ = tokio::task::spawn_blocking(move || {
                storage.record_alert("critical", "AGS Generator Actuation Fault", &msg)
            })
            .await;
        }
    }
}

/// Resolves verified sensor inputs for AGS safety interlocks:
/// - Fuel: ONLY accepts live/manual readings (`live:*` or `manual-override`); never feeds simulated
///   or `offline-estimate` fallbacks (62%) into the fuel cutoff, and surfaces a warning instead.
/// - Generator temp: no dedicated generator temperature sensor is currently configured in
///   `HomesteadSensorsConfig`, so returns `None` and surfaces a clear warning instead of
///   misrepresenting inverter heatsink temperature as generator temperature.
pub(crate) fn resolve_ags_interlock_inputs(
    cfg: &opensolar_core::AppConfig,
    homestead: &HomesteadSensorSnapshot,
) -> (Option<f64>, Option<f64>, Vec<String>) {
    let mut warnings = Vec::new();
    let (fuel_pct, fuel_warn) =
        opensolar_offgrid::trusted_fuel_reading(homestead, &cfg.offgrid.homestead);
    if let Some(w) = fuel_warn {
        warnings.push(w);
    }
    let gen_temp_c: Option<f64> = None;
    warnings.push(
        "No dedicated generator temperature sensor configured — generator over-temp interlock inactive (inverter heatsink temperature is not used as generator temperature)".into(),
    );
    (fuel_pct, gen_temp_c, warnings)
}

/// 5-second background off-grid supervisor loop:
/// Evaluates AND actuates Generator AGS (Shelly / Pi GPIO / dedicated Inverter dry-contact),
/// Virtual CAN-BMS (`can0` TX + battery warming-pad relay), hardware watchdog & LVD WAL checkpoint,
/// and cistern-gated load shedding / opportunity dump loads on state edge transitions.
///
/// Safety invariant: `last_*` desired states are ONLY updated when actuation succeeds;
/// failures remain un-acknowledged so the supervisor retries on the next tick and alerts once at N failures.
pub fn spawn_offgrid_supervisor(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick_count: u64 = 0;
        let mut last_ags_relay: Option<bool> = None;
        let mut unsupported_dry_contact_latched: Option<String> = None;
        let mut last_heater_state: Option<bool> = None;
        let mut heater_failures: u32 = 0;
        let mut last_tier_shed: HashMap<String, bool> = HashMap::new();
        let mut tier_failures: HashMap<String, u32> = HashMap::new();
        let mut last_dump_active: HashMap<String, bool> = HashMap::new();
        let mut dump_failures: HashMap<String, u32> = HashMap::new();

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            tick_count += 1;

            let cfg = state.config.load();
            let snap = state.latest.read().await.clone();
            let now = Utc::now();

            // Poll homestead sensors first so live fuel level feeds AGS interlocks honestly
            let homestead =
                poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
            let (fuel_pct, gen_temp_c, interlock_warnings) =
                resolve_ags_interlock_inputs(&cfg, &homestead);

            // Phase 4 #24: the AGS evaluation below takes the raw snapshot
            // and applies the staleness fail-safe itself (a stale input
            // never satisfies a start condition), so it keeps the age for
            // its reason string. The CAN-BMS heater and load-shedding
            // evaluations instead get a staleness-filtered snapshot: with
            // None they fall back to documented-safe defaults (22 °C min
            // cell temp → heater off; 75% SOC / 0 W load → no shed),
            // instead of actuating on frozen readings.
            let snap_for_control = snap.as_deref().filter(|s| !s.is_stale_at(now));

            // 1. Generator Auto-Start (AGS) evaluation (with hard safety interlocks) & actuation
            let (ags_status, stats_snapshot) = {
                let mut ags = state.offgrid_ags.write().await;
                ags.set_interlock_warnings(interlock_warnings);
                let st = ags.evaluate_with_interlocks(
                    &cfg.offgrid.ags,
                    snap.as_deref(),
                    cfg.tz_offset_hours,
                    now,
                    fuel_pct,
                    gen_temp_c,
                );
                (st, ags.stats.clone())
            };

            run_ags_actuation_tick(
                &state,
                &cfg,
                &ags_status,
                now,
                &mut last_ags_relay,
                &mut unsupported_dry_contact_latched,
            )
            .await;

            // 2. Virtual CAN-BMS evaluation + live SocketCAN TX + battery heater pad relay
            let can_status = {
                let mut can_bms = state.offgrid_can_bms.write().await;
                can_bms.evaluate(&cfg.offgrid.can_bms, snap_for_control)
            };

            if let Some(heater_ep) = cfg
                .offgrid
                .can_bms
                .heater_relay_endpoint
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                if (!can_status.heater_pad_active || automation_actuation_allowed(&cfg))
                    && last_heater_state != Some(can_status.heater_pad_active)
                {
                    let ok = dispatch_shelly_relay(heater_ep, can_status.heater_pad_active).await;
                    if ok {
                        tracing::info!(
                            "Battery warming pad {} -> on={}",
                            heater_ep,
                            can_status.heater_pad_active
                        );
                        last_heater_state = Some(can_status.heater_pad_active);
                        heater_failures = 0;
                    } else {
                        heater_failures = heater_failures.saturating_add(1);
                        tracing::error!(
                            "Battery warming pad {} actuation FAILED (attempt #{heater_failures})",
                            heater_ep
                        );
                        if heater_failures == ACTUATION_ALERT_FAILURE_THRESHOLD {
                            let storage = Arc::clone(&state.storage);
                            let msg = format!(
                                "Failed actuating battery warming pad at {heater_ep} {heater_failures} times"
                            );
                            let _ = tokio::task::spawn_blocking(move || {
                                storage.record_alert(
                                    "critical",
                                    "Battery Heater Relay Failure",
                                    &msg,
                                )
                            })
                            .await;
                        }
                    }
                }
            }

            {
                let hw_lock = Arc::clone(&state.offgrid_hw_guard);
                let hw_cfg = cfg.offgrid.hardware_guard.clone();
                let can_iface = cfg.offgrid.can_bms.interface.clone();
                let frames = if cfg.offgrid.can_bms.enabled
                    && cfg.offgrid.hardware_guard.socketcan_tx_enabled
                    && automation_actuation_allowed(&cfg)
                    && snap_for_control.is_some()
                {
                    can_status.frames.clone()
                } else {
                    Vec::new()
                };
                // Phase 4 #24: the LVD safe-shutdown dwell guard reads bus
                // voltage from this snapshot — a frozen low voltage must
                // not arm a shutdown countdown, so it gets the filtered
                // snapshot too (None → healthy 52.8 V default → no trip).
                let snap_clone = snap.clone().filter(|s| !s.is_stale_at(now));
                let storage = Arc::clone(&state.storage);
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(mut hw) = hw_lock.lock() {
                        let _ = hw.tick(
                            &hw_cfg,
                            &can_iface,
                            &frames,
                            snap_clone.as_deref(),
                            Some(&storage),
                            now,
                        );
                    }
                })
                .await;
            }

            // 3. Homestead cistern gate + Load Shedding & Opportunity Dump Load actuation
            let load_status = {
                let mut loads = state.offgrid_loads.write().await;
                loads.evaluate_with_cistern(
                    &cfg.offgrid.load_shedding,
                    snap_for_control,
                    now,
                    Some(homestead.well_pump_allowed_by_cistern),
                )
            };

            if cfg.offgrid.load_shedding.enabled && snap_for_control.is_some() {
                for tier in &load_status.tiers {
                    if (tier.shed || automation_actuation_allowed(&cfg))
                        && last_tier_shed.get(&tier.id).copied() != Some(tier.shed)
                    {
                        let energized = !tier.shed;
                        let ok = if tier.relay_kind == "inverter_smart_load" {
                            let req = WriteRequest {
                                device_id: tier.endpoint.clone(),
                                setting_key: "smart_load_enable".into(),
                                value: if energized { 1.0 } else { 0.0 },
                                source: WriteSource::Automation,
                                dry_run: false,
                                reason: Some(format!(
                                    "LoadShed tier `{}`: {}",
                                    tier.id, tier.reason
                                )),
                            };
                            let res = execute_audited_write(&state, req).await;
                            matches!(
                                res.status,
                                opensolar_core::WriteStatus::Applied
                                    | opensolar_core::WriteStatus::Unchanged
                            )
                        } else {
                            actuate_circuit_relay(&tier.relay_kind, &tier.endpoint, energized).await
                        };
                        if ok {
                            tracing::info!(
                                "LoadShed tier {} ({} {}) -> powered={energized}",
                                tier.id,
                                tier.relay_kind,
                                tier.endpoint
                            );
                            last_tier_shed.insert(tier.id.clone(), tier.shed);
                            tier_failures.remove(&tier.id);
                        } else {
                            let cnt = tier_failures.entry(tier.id.clone()).or_insert(0);
                            *cnt = cnt.saturating_add(1);
                            tracing::error!(
                                "LoadShed tier {} ({} {}) actuation FAILED (attempt #{cnt}, will retry)",
                                tier.id,
                                tier.relay_kind,
                                tier.endpoint
                            );
                            if *cnt == ACTUATION_ALERT_FAILURE_THRESHOLD {
                                let storage = Arc::clone(&state.storage);
                                let msg =
                                    format!("Tier `{}` failed actuation {cnt} times", tier.id);
                                let _ = tokio::task::spawn_blocking(move || {
                                    storage.record_alert(
                                        "warning",
                                        "Load Shedding Relay Failure",
                                        &msg,
                                    )
                                })
                                .await;
                            }
                        }
                    }
                }
                for dl in &load_status.dump_loads {
                    if (!dl.active || automation_actuation_allowed(&cfg))
                        && last_dump_active.get(&dl.id).copied() != Some(dl.active)
                    {
                        let ok =
                            actuate_circuit_relay(&dl.relay_kind, &dl.endpoint, dl.active).await;
                        if ok {
                            tracing::info!(
                                "DumpLoad {} ({} {}) -> active={}",
                                dl.id,
                                dl.relay_kind,
                                dl.endpoint,
                                dl.active
                            );
                            last_dump_active.insert(dl.id.clone(), dl.active);
                            dump_failures.remove(&dl.id);
                        } else {
                            let cnt = dump_failures.entry(dl.id.clone()).or_insert(0);
                            *cnt = cnt.saturating_add(1);
                            tracing::error!(
                                "DumpLoad {} ({} {}) actuation FAILED (attempt #{cnt}, will retry)",
                                dl.id,
                                dl.relay_kind,
                                dl.endpoint
                            );
                            if *cnt == ACTUATION_ALERT_FAILURE_THRESHOLD {
                                let storage = Arc::clone(&state.storage);
                                let msg =
                                    format!("Dump load `{}` failed actuation {cnt} times", dl.id);
                                let _ = tokio::task::spawn_blocking(move || {
                                    storage.record_alert("warning", "Dump Load Relay Failure", &msg)
                                })
                                .await;
                            }
                        }
                    }
                }
            }

            // Persist AGS runtime/fuel/oil counters every 60s (12 ticks)
            if tick_count.is_multiple_of(12) {
                let storage = Arc::clone(&state.storage);
                let _ =
                    tokio::task::spawn_blocking(move || save_ags_stats(&storage, &stats_snapshot))
                        .await;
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
    // Phase 6 Whole-Homestead Off-Grid OS fields
    pub parallel_stack: ParallelStackReport,
    pub homestead: HomesteadSensorSnapshot,
    pub local_alerts: LocalAlertingStatus,
    pub hardware_guard: HardwareGuardStatus,
}

pub async fn get_offgrid_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let forecast = state.forecast.read().await.clone();
    let now = Utc::now();

    let storage = Arc::clone(&state.storage);
    let from_24h = (now - chrono::Duration::hours(24)).timestamp();
    let to_now = now.timestamp();
    let data_dir = state.data_dir.clone();
    let backup_cfg = cfg.offgrid.backup.clone();
    let (history, backups) = tokio::task::spawn_blocking(move || {
        let hist = storage
            .query_history(from_24h, to_now, 60)
            .unwrap_or_default();
        let bks = list_backups(&data_dir, &backup_cfg);
        (hist, bks)
    })
    .await
    .unwrap_or_else(|_| {
        (
            Vec::new(),
            list_backups(&state.data_dir, &cfg.offgrid.backup),
        )
    });

    let ags = {
        let a = state.offgrid_ags.read().await;
        a.status(&cfg.offgrid.ags, snap.as_deref(), cfg.tz_offset_hours, now)
    };
    let can_bms = {
        let c = state.offgrid_can_bms.read().await;
        c.status(&cfg.offgrid.can_bms, snap.as_deref())
    };
    let loads = {
        let l = state.offgrid_loads.read().await;
        l.status(&cfg.offgrid.load_shedding, snap.as_deref(), now)
    };
    let autonomy =
        compute_autonomy_forecast(&cfg.offgrid, snap.as_deref(), &history, forecast.as_ref());
    let diagnostics = evaluate_offgrid_diagnostics(snap.as_deref(), &history, now);
    // VE.Direct shunt (item #27): when a shunt port is configured and attached,
    // read one live block from it and feed the parsed reading into telemetry.
    // Any failure (port unreadable, silent device, garbled block) falls back
    // to fused inverter/BMS telemetry — never to stale or fake shunt data.
    // The read is capped so a silent port cannot stall the status endpoint.
    // Phase 1.2: persistent VE.Direct reader — latest complete
    // block from the cache, no serial-port reopen per status poll.
    let live_shunt = if cfg.offgrid.shunt.enabled
        && std::path::Path::new(&cfg.offgrid.shunt.vedirect_port).exists()
    {
        let port = cfg.offgrid.shunt.vedirect_port.clone();
        let reading = read_live_shunt_cached(&port).await;
        if reading.is_none() {
            tracing::warn!(
                "VE.Direct shunt on {port} has no fresh block — falling back to fused inverter/BMS telemetry"
            );
        }
        reading
    } else {
        None
    };
    let parallel_stack =
        evaluate_parallel_stack(&cfg.offgrid.shunt, snap.as_deref(), now, live_shunt);
    let homestead =
        poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
    let local_alerts = {
        let la = state.offgrid_local_alerts.read().await;
        la.status(&cfg.offgrid.local_alerts)
    };
    let hardware_guard = {
        let hw = state.offgrid_hw_guard.lock().unwrap();
        hw.status(
            &cfg.offgrid.hardware_guard,
            &cfg.offgrid.can_bms.interface,
            snap.as_deref(),
            now,
        )
    };

    Json(OffGridDashboardResponse {
        config: cfg.offgrid.clone(),
        ags,
        can_bms,
        loads,
        autonomy,
        diagnostics,
        backups,
        parallel_stack,
        homestead,
        local_alerts,
        hardware_guard,
    })
    .into_response()
}

pub async fn put_offgrid_config(
    State(state): State<Arc<SharedState>>,
    Json(offgrid): Json<OffGridConfig>,
) -> impl IntoResponse {
    let _w = state.config.lock_writes().await;
    let updated_cfg = {
        let mut candidate = (*state.config.load()).clone();
        candidate.offgrid = offgrid.clone();
        // Same Settings bounds as the full-config endpoint.
        if let Err(reason) = validate_offgrid_bounds(&candidate.offgrid) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": reason })),
            )
                .into_response();
        }
        if let Err(reason) = validate_ags_relay_support(&candidate, &state.profiles) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": reason })),
            )
                .into_response();
        }
        state.config.store(candidate.clone());
        candidate
    };
    match state.storage.save_config_async(updated_cfg).await {
        Ok(()) => Json(offgrid).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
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
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let homestead =
        poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
    let (fuel_pct, gen_temp_c, interlock_warnings) = resolve_ags_interlock_inputs(&cfg, &homestead);

    if matches!(body.command.as_str(), "start" | "exercise")
        && (cfg.read_only_mode || cfg.control.global_dry_run || !cfg.control.allow_ui_writes)
    {
        return Json(serde_json::json!({"ok": false, "message": "Manual AGS start refused by write policy or safety interlock", "status": null})).into_response();
    }
    let (message, status, stats) = {
        let mut ags = state.offgrid_ags.write().await;
        ags.set_interlock_warnings(interlock_warnings);
        let msg = ags.apply_manual_command(&body.command, body.fuel_units, now);
        let st = ags.evaluate_with_interlocks(
            &cfg.offgrid.ags,
            snap.as_deref(),
            cfg.tz_offset_hours,
            now,
            fuel_pct,
            gen_temp_c,
        );
        (msg, st, ags.stats.clone())
    };
    {
        let storage = Arc::clone(&state.storage);
        let _ = tokio::task::spawn_blocking(move || save_ags_stats(&storage, &stats)).await;
    }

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
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let (message, status) = {
        let mut loads = state.offgrid_loads.write().await;
        let msg = loads.set_override(&body.kind, &body.id, &body.mode, now);
        let st = loads.evaluate(&cfg.offgrid.load_shedding, snap.as_deref(), now);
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
    let cfg = state.config.load();
    let storage = Arc::clone(&state.storage);
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    match tokio::task::spawn_blocking(move || {
        create_encrypted_backup(&storage, &data_dir, &cfg, &passphrase)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// GET /api/v1/offgrid/backup/download — creates a fresh encrypted
/// `.ospbak` and streams it straight to the browser as a file download.
///
/// No passphrase prompt: the backup is encrypted with the
/// device-derived download key (`device_download_passphrase` — the
/// same HMAC-wrapping pattern as the TOTP secret), so the admin's
/// session IS the authorization and the file restores later with a
/// blank passphrase. The route is admin-gated by the auth middleware
/// (GET /api/v1/offgrid/backup/download is NOT in `is_public_route`).
/// Deliberately a GET with a side effect — a browser file download
/// cannot POST a Bearer token — and documented as such.
pub async fn get_offgrid_backup_download(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    let cfg = state.config.load();
    let storage = Arc::clone(&state.storage);
    let data_dir = state.data_dir.clone();
    let created = tokio::task::spawn_blocking(move || {
        let passphrase = device_download_passphrase(&data_dir)?;
        create_encrypted_backup(&storage, &data_dir, &cfg, &passphrase)
    })
    .await;
    match created {
        Ok(Ok(res)) => {
            // Phase 1.2 (audit 2.3): stream the .ospbak with
            // ReaderStream — never buffer the whole backup in RAM.
            let file = match tokio::fs::File::open(&res.path).await {
                Ok(f) => f,
                Err(e) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({ "error": e.to_string() })),
                    )
                        .into_response()
                }
            };
            let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
            let filename = std::path::Path::new(&res.path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "opensolarpi-backup.ospbak".to_string());
            let mut headers = header::HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("application/octet-stream"),
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                header::HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                    .unwrap_or_else(|_| header::HeaderValue::from_static("attachment")),
            );
            headers.insert(
                header::CONTENT_LENGTH,
                header::HeaderValue::from_str(&len.to_string())
                    .unwrap_or_else(|_| header::HeaderValue::from_static("0")),
            );
            headers.insert(
                "x-backup-sha256",
                header::HeaderValue::from_str(&res.sha256_hex)
                    .unwrap_or_else(|_| header::HeaderValue::from_static("")),
            );
            (
                headers,
                axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file)),
            )
                .into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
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
    if body.filename.contains('/')
        || body.filename.contains('\\')
        || body.filename.contains("..")
        || std::path::Path::new(&body.filename).is_absolute()
        || body.filename.contains(':')
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid backup filename" })),
        )
            .into_response();
    }
    let cfg = state.config.load();
    let dir = opensolar_offgrid::resolve_backup_dir(&state.data_dir, &cfg.offgrid.backup);
    let path: PathBuf = dir.join(&body.filename);
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    match tokio::task::spawn_blocking(move || {
        // Blank means "downloaded from this Pi" — the device-derived key.
        let resolved = resolve_backup_passphrase(&passphrase, &data_dir)?;
        verify_encrypted_backup(&path, &resolved)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct RestoreBackupBody {
    pub filename: String,
    pub passphrase: String,
    #[serde(default)]
    pub dry_run: bool,
}

pub async fn post_offgrid_backup_restore(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<RestoreBackupBody>,
) -> impl IntoResponse {
    if body.filename.contains('/')
        || body.filename.contains('\\')
        || body.filename.contains("..")
        || std::path::Path::new(&body.filename).is_absolute()
        || body.filename.contains(':')
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid backup filename" })),
        )
            .into_response();
    }
    let cfg = state.config.load();
    let dir = opensolar_offgrid::resolve_backup_dir(&state.data_dir, &cfg.offgrid.backup);
    let path: PathBuf = dir.join(&body.filename);
    let stage_dir = state.data_dir.join("restored");
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    let dry_run = body.dry_run;
    match tokio::task::spawn_blocking(move || {
        // Blank means "downloaded from this Pi" — the device-derived key.
        let resolved = resolve_backup_passphrase(&passphrase, &data_dir)?;
        restore_encrypted_backup(&path, &resolved, &stage_dir, dry_run)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct LocalAlertDispatchBody {
    /// `meshtastic_lora` | `usb_gsm_sms` | `cabin_beacon`
    pub channel: String,
    pub severity: String,
    pub message: String,
}

pub async fn post_local_alert_dispatch(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<LocalAlertDispatchBody>,
) -> impl IntoResponse {
    let cfg = state.config.load().offgrid.local_alerts.clone();
    // Phase 1.2 (audit 2.1): transport (Meshtastic HTTP / GPIO drive)
    // runs WITHOUT the manager lock; the lock is taken only to plan
    // and to record the honest outcome.
    let entry = match body.channel.as_str() {
        "meshtastic_lora" => {
            let (delivered, detail) =
                dispatch_meshtastic(&cfg, &body.severity, &body.message).await;
            let mut mgr = state.offgrid_local_alerts.write().await;
            Ok(mgr.record_dispatch(
                "meshtastic_lora",
                &body.severity,
                &body.message,
                delivered,
                detail,
            ))
        }
        "cabin_beacon" => {
            let plan = {
                let mut mgr = state.offgrid_local_alerts.write().await;
                mgr.beacon_announce_plan(&cfg, &body.severity)
            };
            let driven = match plan {
                Some((pin, level)) => Some(dispatch_gpio_pin_async(pin.to_string(), level).await),
                None => None,
            };
            let mut mgr = state.offgrid_local_alerts.write().await;
            if let (Some((_, level)), Some(ok)) = (plan, driven) {
                mgr.note_beacon_drive(level, ok);
            }
            Ok(mgr.finish_beacon_announce(&cfg, &body.severity, &body.message, driven))
        }
        // SMS records synchronously (no transport is opened); unknown
        // channels error from dispatch() as before.
        _ => {
            let mut mgr = state.offgrid_local_alerts.write().await;
            mgr.dispatch(&cfg, &body.channel, &body.severity, &body.message)
                .await
        }
    };
    match entry {
        Ok(entry) => {
            let mgr = state.offgrid_local_alerts.read().await;
            Json(serde_json::json!({
                "ok": true,
                "entry": entry,
                "status": mgr.status(&cfg),
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

pub async fn post_local_alert_silence(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().offgrid.local_alerts.clone();
    // Phase 1.2: pin drive off-lock/off-worker, outcome recorded after.
    let needs_drive = {
        let mut mgr = state.offgrid_local_alerts.write().await;
        mgr.begin_silence()
    };
    let driven = if needs_drive {
        dispatch_gpio_pin_async(cfg.cabin_beacon_gpio_pin.to_string(), false).await
    } else {
        true
    };
    let mut mgr = state.offgrid_local_alerts.write().await;
    if needs_drive {
        mgr.note_beacon_drive(false, driven);
    }
    let message = mgr.finish_silence(driven);
    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": mgr.status(&cfg),
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct ProfileStudioBody {
    pub yaml: String,
}

/// Interactive Modbus Profile Studio: validates YAML syntax, schema, and read_block coverage.
pub async fn post_validate_profile_yaml(Json(body): Json<ProfileStudioBody>) -> impl IntoResponse {
    match ProfileRegistry::validate_profile_yaml(&body.yaml) {
        Ok(prof) => Json(serde_json::json!({
            "ok": true,
            "id": prof.id,
            "vendor": prof.vendor,
            "model": prof.model,
            "kind": prof.kind,
            "read_blocks": prof.read_blocks.len(),
            "metrics": prof.metrics.len(),
            "settings": prof.settings.len(),
            "message": format!(
                "Valid YAML profile `{}` ({} read blocks, {} metrics, {} writable settings).",
                prof.id, prof.read_blocks.len(), prof.metrics.len(), prof.settings.len()
            ),
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Interactive Modbus Profile Studio: validates and saves a custom YAML profile to `<data_dir>/profiles/<id>.yaml`.
pub async fn post_save_custom_profile(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<ProfileStudioBody>,
) -> impl IntoResponse {
    match ProfileRegistry::validate_profile_yaml_ex(&body.yaml, true) {
        Ok(prof) => {
            let dir = state.data_dir.join("profiles");
            if let Err(e) = tokio::fs::create_dir_all(&dir).await {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
            let dest = dir.join(format!("{}.yaml", prof.id));
            // Write temp + rename (F6 race fix): a direct write lets
            // two concurrent saves of the same profile interleave, and
            // a load mid-write reads partial YAML. The rename is atomic
            // on the same filesystem; the tmp name is unique per call.
            let tmp = dest.with_extension(format!(
                "yaml.tmp-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let save_res = match tokio::fs::write(&tmp, &body.yaml).await {
                Ok(()) => tokio::fs::rename(&tmp, &dest).await,
                Err(e) => Err(e),
            };
            if let Err(e) = save_res {
                let _ = tokio::fs::remove_file(&tmp).await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
            Json(serde_json::json!({
                "ok": true,
                "id": prof.id,
                "path": dest.display().to_string(),
                "message": format!("Saved validated custom profile `{}` to {}.", prof.id, dest.display()),
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// A custom profile id is used as a filename (`<data_dir>/profiles/<id>.yaml`),
/// so it must be a plain slug — anything with a path separator or `..` is
/// refused rather than resolved.
pub fn validate_custom_profile_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return Err(format!("Invalid custom profile id '{id}'"));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct CustomProfileEntry {
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub kind: String,
    pub path: String,
    /// Custom profiles can never be bench-verified: the registry refuses
    /// `register_map_verified: true` in the writable custom directory.
    pub register_map_verified: bool,
    pub error: Option<String>,
}

/// Lists the YAML profiles a user saved through Profile Studio
/// (`<data_dir>/profiles/*.yaml`). Shipped profiles are not listed here —
/// they come from GET /api/v1/profiles. The in-memory registry only loads
/// custom profiles at daemon startup, so a profile deleted here (or saved
/// in Studio) takes effect after a restart.
pub async fn list_custom_profiles(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    // Phase 1.2: directory scan + YAML reads off the async worker.
    let dir = state.data_dir.join("profiles");
    let entries = tokio::task::spawn_blocking(move || scan_custom_profiles(&dir))
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "profiles": entries })).into_response()
}

fn scan_custom_profiles(dir: &std::path::Path) -> Vec<CustomProfileEntry> {
    let mut entries: Vec<CustomProfileEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let is_yaml = matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            );
            if !is_yaml {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            match ProfileRegistry::validate_profile_yaml_ex(&text, true) {
                Ok(prof) => entries.push(CustomProfileEntry {
                    id: prof.id,
                    vendor: prof.vendor,
                    model: prof.model,
                    kind: format!("{:?}", prof.kind),
                    path: path.display().to_string(),
                    register_map_verified: false,
                    error: None,
                }),
                Err(e) => entries.push(CustomProfileEntry {
                    id: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("?")
                        .to_string(),
                    vendor: String::new(),
                    model: String::new(),
                    kind: String::new(),
                    path: path.display().to_string(),
                    register_map_verified: false,
                    error: Some(e.to_string()),
                }),
            }
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// Deletes a user-saved custom profile file. Refuses unsafe ids, 404s when
/// the file does not exist, and — like Studio saves — takes effect in the
/// running daemon only after a restart (registry loads at startup).
pub async fn delete_custom_profile(
    State(state): State<Arc<SharedState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    if let Err(e) = validate_custom_profile_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let dir = state.data_dir.join("profiles");
    let yaml_path = dir.join(format!("{id}.yaml"));
    let yml_path = dir.join(format!("{id}.yml"));
    let target = if tokio::fs::try_exists(&yaml_path).await.unwrap_or(false) {
        Some(yaml_path)
    } else if tokio::fs::try_exists(&yml_path).await.unwrap_or(false) {
        Some(yml_path)
    } else {
        None
    };
    let Some(target) = target else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("No custom profile '{id}' found") })),
        )
            .into_response();
    };
    match tokio::fs::remove_file(&target).await {
        Ok(()) => Json(serde_json::json!({
            "ok": true,
            "id": id,
            "message": format!("Deleted custom profile '{id}'. Restart the daemon for the removal to take effect."),
        }))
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
    fn custom_profile_id_validation_rejects_paths() {
        assert!(validate_custom_profile_id("custom_offgrid_mppt").is_ok());
        assert!(validate_custom_profile_id("eg4-12000xp_v2").is_ok());
        assert!(validate_custom_profile_id("").is_err());
        assert!(validate_custom_profile_id("../etc/passwd").is_err());
        assert!(validate_custom_profile_id("a/b").is_err());
        assert!(validate_custom_profile_id("a\\b").is_err());
        assert!(validate_custom_profile_id("a b").is_err());
        assert!(validate_custom_profile_id("a.yaml").is_err());
    }
}
