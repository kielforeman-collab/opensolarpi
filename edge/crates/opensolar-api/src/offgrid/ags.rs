#[allow(unused_imports)]
use super::*;

pub(super) const AGS_STATS_KV_KEY: &str = "offgrid_ags_stats";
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
pub(super) const ACTUATION_ALERT_FAILURE_THRESHOLD: u32 = 3;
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
