use crate::auth::EdgeAuthManager;
use crate::system::read_system_metrics;
use chrono::Utc;
use opensolar_automation::AutomationEngine;
use opensolar_core::{
    active_tou_rate, AppConfig, AutomationRule, BatteryBankMetrics, BatteryPackMetrics, DeviceKind,
    EnergyIntegrator, ForecastReport, InverterMetrics, SiteSnapshot, TotalsMetrics,
};
use opensolar_drivers::{
    poll_battery_bms_with_bus, poll_inverter_with_bus, ProfileRegistry, WritePipeline,
};
use opensolar_mqtt::MqttPublishCommand;
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_plugins::SpotTariffSchedule;
use opensolar_storage::Storage;
use opensolar_tunnel::TunnelTelemetry;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, RwLock};

pub struct SharedState {
    pub config: RwLock<AppConfig>,
    pub profiles: Arc<ProfileRegistry>,
    pub storage: Arc<Storage>,
    pub latest: RwLock<Option<SiteSnapshot>>,
    pub live_ring: RwLock<VecDeque<SiteSnapshot>>,
    pub tx: broadcast::Sender<SiteSnapshot>,
    pub mqtt_connected: Arc<AtomicBool>,
    pub write_pipeline: WritePipeline,
    pub automation_engine: RwLock<AutomationEngine>,
    pub automation_rules: RwLock<Vec<AutomationRule>>,
    pub forecast: RwLock<Option<ForecastReport>>,
    pub spot_schedule: RwLock<Option<SpotTariffSchedule>>,
    pub offgrid_ags: RwLock<AgsController>,
    pub offgrid_can_bms: RwLock<VirtualCanBmsEngine>,
    pub offgrid_loads: RwLock<OffGridLoadManager>,
    pub offgrid_local_alerts: RwLock<LocalAlertManager>,
    pub offgrid_hw_guard: RwLock<HardwareGuardEngine>,
    pub mqtt_pub_tx: mpsc::Sender<MqttPublishCommand>,
    pub tunnel_telemetry: Arc<TunnelTelemetry>,
    pub auth: Arc<EdgeAuthManager>,
    pub data_dir: PathBuf,
}

/// Spawn the core 1-2s polling, hybrid battery fusion, energy integration,
/// and 60s SD-safe batched storage flusher loop.
pub fn spawn_poller(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let now = Utc::now();
        let initial_tz = state.config.read().await.tz_offset_hours;
        let mut integrator = EnergyIntegrator::new(now, initial_tz);

        // Restore today's kWh totals from SQLite if restarting mid-day
        if let Ok(days) = state.storage.query_daily_totals(1) {
            if let Some(last_day) = days.into_iter().last() {
                integrator.restore_today(last_day);
            }
        }

        let mut pending_flush: Vec<SiteSnapshot> = Vec::with_capacity(64);
        let mut last_flush = Instant::now();

        loop {
            let cfg = state.config.read().await.clone();
            let poll_interval = Duration::from_millis(cfg.poll_interval_ms.clamp(500, 30_000));
            let flush_interval = Duration::from_secs(cfg.storage_flush_interval_s.clamp(5, 300));
            let tick_start = Instant::now();

            let mut inverters: Vec<InverterMetrics> = Vec::new();
            let mut bms_packs: Vec<BatteryPackMetrics> = Vec::new();
            let mut smart_meter_grid_w: Option<f64> = None;
            let arb = state.write_pipeline.arbitrator();

            for dev in &cfg.devices {
                if !dev.enabled {
                    continue;
                }
                let Some(profile) = state.profiles.get(&dev.profile_id) else {
                    tracing::warn!("Unknown profile '{}' for device '{}'", dev.profile_id, dev.id);
                    continue;
                };
                match profile.kind {
                    DeviceKind::Inverter => {
                        inverters.push(poll_inverter_with_bus(dev, profile, Some(arb)).await);
                    }
                    DeviceKind::BatteryBms => {
                        bms_packs.push(poll_battery_bms_with_bus(dev, profile, Some(arb)).await);
                    }
                    DeviceKind::SmartMeter => {
                        let meter = poll_inverter_with_bus(dev, profile, Some(arb)).await;
                        if meter.online {
                            smart_meter_grid_w =
                                Some(smart_meter_grid_w.unwrap_or(0.0) + meter.grid_power_w);
                        }
                    }
                }
            }

            let ts = Utc::now();
            let battery_bank = fuse_battery_bank(
                &inverters,
                bms_packs,
                cfg.offgrid.battery_bank_capacity_kwh,
            );

            let pv_w: f64 = inverters.iter().map(|i| i.pv_total_power_w).sum();
            let inv_grid_w: f64 = inverters.iter().map(|i| i.grid_power_w).sum();
            let grid_w = smart_meter_grid_w.unwrap_or(inv_grid_w);
            let load_w: f64 = inverters.iter().map(|i| i.load_power_w).sum();
            let gen_w: f64 = inverters.iter().map(|i| i.gen_power_w).sum();
            let smart_load_w: f64 = inverters.iter().map(|i| i.smart_load_power_w).sum();
            let batt_w = battery_bank.power_w;

            if let Some(completed_day) =
                integrator.update(ts, pv_w, grid_w, load_w, batt_w, gen_w, &cfg.tariff)
            {
                let _ = state.storage.upsert_daily_totals(&completed_day);
            }
            let today = integrator.totals();

            let (tou_tier, tou_import_rate, _) =
                active_tou_rate(ts, cfg.tz_offset_hours, &cfg.tariff);

            let totals = TotalsMetrics {
                pv_power_w: pv_w,
                grid_power_w: grid_w,
                load_power_w: load_w,
                battery_power_w: batt_w,
                battery_soc_pct: battery_bank.soc_pct,
                battery_voltage_v: battery_bank.voltage_v,
                battery_current_a: battery_bank.current_a,
                battery_temp_c: battery_bank.max_temp_c,
                generator_power_w: gen_w,
                smart_load_power_w: smart_load_w,
                pv_energy_today_kwh: today.pv_kwh,
                grid_import_today_kwh: today.grid_import_kwh,
                grid_export_today_kwh: today.grid_export_kwh,
                load_energy_today_kwh: today.load_kwh,
                battery_charge_today_kwh: today.battery_charge_kwh,
                battery_discharge_today_kwh: today.battery_discharge_kwh,
                generator_energy_today_kwh: today.generator_kwh,
                estimated_savings_today_usd: today.estimated_savings_usd,
            };

            let tunnel_snap = state.tunnel_telemetry.snapshot().await;
            let system = read_system_metrics(
                &state.data_dir,
                state.mqtt_connected.load(Ordering::Relaxed),
                &cfg.remote,
                tunnel_snap.connected,
                tunnel_snap.rtt_ms,
            );

            let snap = SiteSnapshot {
                site_id: cfg.site_id.clone(),
                site_name: cfg.site_name.clone(),
                timestamp: ts,
                totals,
                inverters,
                battery_bank,
                system,
                active_tou_tier: Some(tou_tier),
                active_tou_rate_usd: Some(tou_import_rate),
            };

            // Update latest snapshot & RAM ring buffer (last 1800 points = ~1 hr at 2s)
            *state.latest.write().await = Some(snap.clone());
            {
                let mut ring = state.live_ring.write().await;
                ring.push_back(snap.clone());
                while ring.len() > 1800 {
                    ring.pop_front();
                }
            }
            let _ = state.tx.send(snap.clone());

            // SD-safe batched persistence
            pending_flush.push(snap);
            if last_flush.elapsed() >= flush_interval || pending_flush.len() >= 30 {
                if let Err(e) = state.storage.flush_snapshots(&pending_flush) {
                    tracing::error!("Failed flushing telemetry batch to SQLite: {e}");
                }
                if let Err(e) = state.storage.upsert_daily_totals(integrator.totals()) {
                    tracing::error!("Failed updating daily energy totals: {e}");
                }
                pending_flush.clear();
                last_flush = Instant::now();
            }

            let elapsed = tick_start.elapsed();
            if elapsed < poll_interval {
                tokio::time::sleep(poll_interval - elapsed).await;
            }
        }
    })
}

/// Hybrid Battery Telemetry Fusion:
/// Uses inverter closed-loop bank power/voltage by default, and enriches with
/// direct RS485/CAN BMS pack SOC, capacity, and per-cell voltages when online.
fn fuse_battery_bank(
    inverters: &[InverterMetrics],
    packs: Vec<BatteryPackMetrics>,
    configured_bank_kwh: f64,
) -> BatteryBankMetrics {
    let online_packs: Vec<&BatteryPackMetrics> = packs.iter().filter(|p| p.online).collect();
    let online_invs: Vec<&InverterMetrics> = inverters.iter().filter(|i| i.online).collect();

    let inv_power_w: f64 = online_invs.iter().map(|i| i.battery_power_w).sum();
    let inv_current_a: f64 = online_invs.iter().map(|i| i.battery_current_a).sum();
    let inv_voltage_v = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_voltage_v).sum::<f64>() / online_invs.len() as f64
    };
    let inv_soc = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_soc_pct).sum::<f64>() / online_invs.len() as f64
    };
    let inv_temp = online_invs
        .iter()
        .map(|i| i.battery_temp_c)
        .fold(0.0f64, f64::max);

    let (source, soc_pct, soh_pct, voltage_v, current_a, power_w, full_kwh, rem_kwh, max_temp) =
        if !online_packs.is_empty() {
            let avg_soc = online_packs.iter().map(|p| p.soc_pct).sum::<f64>()
                / online_packs.len() as f64;
            let avg_soh = online_packs.iter().map(|p| p.soh_pct).sum::<f64>()
                / online_packs.len() as f64;
            let avg_v = online_packs.iter().map(|p| p.voltage_v).sum::<f64>()
                / online_packs.len() as f64;
            let pack_max_t = online_packs
                .iter()
                .flat_map(|p| p.temperatures_c.iter().copied())
                .fold(inv_temp, f64::max);
            let total_full_ah: f64 = online_packs.iter().map(|p| p.full_ah).sum();
            let total_rem_ah: f64 = online_packs.iter().map(|p| p.remaining_ah).sum();
            let nominal_v = if avg_v > 10.0 { avg_v } else { 51.2 };
            let full_kwh = (total_full_ah * nominal_v) / 1000.0;
            let rem_kwh = (total_rem_ah * nominal_v) / 1000.0;

            let src = if online_invs.is_empty() {
                "direct_bms"
            } else {
                "hybrid"
            };
            let power = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.voltage_v * p.current_a).sum()
            } else {
                inv_power_w
            };
            let current = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.current_a).sum()
            } else {
                inv_current_a
            };
            (
                src.to_string(),
                avg_soc,
                avg_soh,
                avg_v,
                current,
                power,
                full_kwh,
                rem_kwh,
                pack_max_t,
            )
        } else {
            // Closed-loop fallback uses configured bank capacity; SOH=0.0 (unknown) without direct BMS
            let full_kwh = configured_bank_kwh.max(0.0);
            let rem_kwh = full_kwh * (inv_soc / 100.0);
            (
                "inverter_closed_loop".to_string(),
                inv_soc,
                0.0,
                inv_voltage_v,
                inv_current_a,
                inv_power_w,
                full_kwh,
                rem_kwh,
                inv_temp,
            )
        };

    let cell_min_mv = online_packs
        .iter()
        .filter(|p| p.cell_min_mv > 0)
        .map(|p| p.cell_min_mv)
        .min();
    let cell_max_mv = online_packs
        .iter()
        .filter(|p| p.cell_max_mv > 0)
        .map(|p| p.cell_max_mv)
        .max();
    let cell_delta_mv = match (cell_min_mv, cell_max_mv) {
        (Some(lo), Some(hi)) => Some(hi.saturating_sub(lo)),
        _ => None,
    };

    let estimated_runtime_min = if power_w < -50.0 {
        // Discharging: time until 10% reserve SOC
        let usable_kwh = (rem_kwh - full_kwh * 0.10).max(0.0);
        Some(((usable_kwh / (-power_w / 1000.0)) * 60.0).round() as u32)
    } else if power_w > 50.0 {
        // Charging: time until 100% SOC
        let needed_kwh = (full_kwh - rem_kwh).max(0.0);
        Some(((needed_kwh / (power_w / 1000.0)) * 60.0).round() as u32)
    } else {
        None
    };

    BatteryBankMetrics {
        source,
        soc_pct,
        soh_pct,
        voltage_v,
        current_a,
        power_w,
        remaining_kwh: (rem_kwh * 100.0).round() / 100.0,
        full_capacity_kwh: (full_kwh * 100.0).round() / 100.0,
        cell_min_mv,
        cell_max_mv,
        cell_delta_mv,
        max_temp_c: max_temp,
        estimated_runtime_min,
        packs,
    }
}
