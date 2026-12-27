//! Demo-history seeding (Phase 2.1: split out of main.rs).

#[allow(unused_imports)]
use crate::*;


/// Seeds 45 days of realistic daily energy totals & 12 hours of 5-minute history
/// when `--seed-demo-history` is enabled and the DB is brand new.
pub(crate) fn seed_demo_data_if_empty(storage: &Storage) -> Result<()> {
    let now = Utc::now();
    if !storage.query_daily_totals(1)?.is_empty() {
        return Ok(());
    }
    tracing::info!("Seeding realistic US split-phase demo history into empty SQLite DB...");

    let mut batch = Vec::new();
    let start_ts = now.timestamp() - 12 * 3600;
    for step in 0..144 {
        let ts = start_ts + step * 300;
        let hour_frac = (step as f64) / 12.0; // 0..12
        let solar_bell = ((hour_frac / 12.0) * std::f64::consts::PI).sin().max(0.0);
        let pv_w = (10800.0 * solar_bell * (0.92 + 0.08 * (step as f64 * 0.4).sin())).max(0.0);
        let load_w = 3400.0 + 1800.0 * ((hour_frac - 3.0) * 0.5).sin().abs();
        let batt_w = (pv_w - load_w).clamp(-4200.0, 5200.0);
        let grid_w = load_w + batt_w - pv_w;
        let soc = (42.0 + 48.0 * (hour_frac / 12.0)).clamp(20.0, 96.0);
        let snap = SiteSnapshot {
            site_id: "home-solar".into(),
            site_name: "Home Split-Phase Solar".into(),
            timestamp: chrono::DateTime::from_timestamp(ts, 0).unwrap_or(now),
            stale: false,
            age_seconds: 0.0,
            totals: opensolar_core::TotalsMetrics {
                pv_power_w: pv_w,
                grid_power_w: grid_w,
                load_power_w: load_w,
                battery_power_w: batt_w,
                battery_soc_pct: soc,
                battery_voltage_v: 51.4 + (soc - 50.0) * 0.04,
                ..Default::default()
            },
            inverters: vec![opensolar_core::InverterMetrics {
                load_power_l1_w: load_w * 0.53,
                load_power_l2_w: load_w * 0.47,
                ..Default::default()
            }],
            battery_bank: opensolar_core::BatteryBankMetrics {
                cell_delta_mv: Some(12 + ((step % 5) as u16)),
                ..Default::default()
            },
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };
        batch.push(snap);
    }
    storage.flush_snapshots(&batch)?;

    let today_date = (now - chrono::Duration::hours(8)).date_naive();
    for days_ago in (1..=45).rev() {
        let d = today_date - chrono::Duration::days(days_ago);
        let factor = 0.78 + ((days_ago as f64 * 0.85).sin().abs()) * 0.35;
        let pv = (56.0 * factor * 10.0).round() / 10.0;
        let load = (41.0 + (days_ago % 4) as f64 * 2.8).round();
        let grid_imp = ((load - pv * 0.82).max(2.4) * 10.0).round() / 10.0;
        let grid_exp = ((pv - load * 0.90).max(0.0) * 10.0).round() / 10.0;
        let savings = (load - grid_imp).max(0.0) * 0.28 + grid_exp * 0.09;
        storage.upsert_daily_totals(&DailyEnergyTotals {
            date: d.format("%Y-%m-%d").to_string(),
            pv_kwh: pv,
            grid_import_kwh: grid_imp,
            grid_export_kwh: grid_exp,
            load_kwh: load,
            battery_charge_kwh: (pv * 0.42 * 10.0).round() / 10.0,
            battery_discharge_kwh: (pv * 0.39 * 10.0).round() / 10.0,
            generator_kwh: 0.0,
            grid_import_cost_usd: (grid_imp * 0.21 * 100.0).round() / 100.0,
            grid_export_credit_usd: (grid_exp * 0.09 * 100.0).round() / 100.0,
            estimated_savings_usd: (savings * 100.0).round() / 100.0,
        })?;
    }
    Ok(())
}
