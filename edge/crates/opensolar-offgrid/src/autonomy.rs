use chrono::{DateTime, Utc};
use opensolar_core::{ForecastReport, OffGridConfig, SiteSnapshot};
use opensolar_storage::HistoryPoint;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutonomyHourPoint {
    pub local_hour: String,
    pub projected_soc_pct: f64,
    pub expected_pv_kw: f64,
    pub expected_load_kw: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutonomyForecast {
    pub current_soc_pct: f64,
    pub reserve_soc_pct: f64,
    pub usable_kwh_remaining: f64,
    pub avg_load_kw: f64,
    pub hours_until_reserve_no_solar: f64,
    pub days_of_autonomy_with_forecast: f64,
    pub min_projected_soc_48h: f64,
    pub next_generator_run_hint: Option<String>,
    pub hourly_projection: Vec<AutonomyHourPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticFinding {
    pub category: String, // "battery" | "mppt" | "thermal" | "split_phase"
    pub severity: String, // "ok" | "warning" | "critical"
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OffGridHealthReport {
    pub generated_at: DateTime<Utc>,
    pub overall_health: String,
    pub cell_delta_avg_24h_mv: f64,
    pub cell_delta_max_24h_mv: f64,
    pub estimated_sag_mv_per_100a: f64,
    pub findings: Vec<DiagnosticFinding>,
}

/// Projects off-grid days-of-autonomy and 48h SOC trajectory combining battery usable kWh,
/// rolling house-load average (from local SQLite history), and the PV forecast.
pub fn compute_autonomy_forecast(
    cfg: &OffGridConfig,
    snap: Option<&SiteSnapshot>,
    history: &[HistoryPoint],
    forecast: Option<&ForecastReport>,
) -> AutonomyForecast {
    let bank_kwh = cfg.battery_bank_capacity_kwh.max(2.0);
    let reserve = cfg.autonomy_reserve_soc_pct.clamp(5.0, 50.0);
    let current_soc = snap.map(|s| s.totals.battery_soc_pct).unwrap_or(65.0);

    // Derive average house load from recent SQLite history or live snapshot
    let avg_load_w = if !history.is_empty() {
        history.iter().map(|h| h.load_w.max(0.0)).sum::<f64>() / history.len() as f64
    } else {
        snap.map(|s| s.totals.load_power_w.max(350.0))
            .unwrap_or(1100.0)
    };
    let avg_load_kw = (avg_load_w / 1000.0).max(0.2);

    let usable_pct = (current_soc - reserve).max(0.0);
    let usable_kwh_remaining = bank_kwh * (usable_pct / 100.0);
    let hours_no_solar = usable_kwh_remaining / avg_load_kw;

    let mut soc = current_soc;
    let mut min_soc = current_soc;
    let mut next_gen_hint: Option<String> = None;
    let mut hourly_projection = Vec::new();

    if let Some(fc) = forecast {
        for (idx, h) in fc.hours.iter().take(48).enumerate() {
            // Simple diurnal load weighting (higher 17-21h, lower 00-05h)
            let hour_num: u32 = h
                .local_hour
                .split(':')
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or((idx % 24) as u32);
            let load_factor = match hour_num {
                0..=5 => 0.72,
                6..=9 => 1.05,
                10..=15 => 0.95,
                16..=21 => 1.35,
                _ => 0.85,
            };
            let exp_load_kw = avg_load_kw * load_factor;
            let net_kwh = (h.expected_kw - exp_load_kw) * 0.92;
            soc = (soc + (net_kwh / bank_kwh) * 100.0).clamp(0.0, 100.0);
            if soc < min_soc {
                min_soc = soc;
            }
            if next_gen_hint.is_none() && soc <= cfg.ags.start_soc_pct {
                next_gen_hint = Some(format!(
                    "Projected to reach {:.0}% AGS start SOC in ~{}h (around {})",
                    cfg.ags.start_soc_pct,
                    idx + 1,
                    h.local_hour
                ));
            }
            hourly_projection.push(AutonomyHourPoint {
                local_hour: h.local_hour.clone(),
                projected_soc_pct: (soc * 10.0).round() / 10.0,
                expected_pv_kw: (h.expected_kw * 100.0).round() / 100.0,
                expected_load_kw: (exp_load_kw * 100.0).round() / 100.0,
            });
        }
    }

    let days_with_forecast = if min_soc > reserve && !hourly_projection.is_empty() {
        // Self-sustaining through the 48h window -> extrapolate conservative autonomy days
        (2.0 + ((min_soc - reserve) / 100.0 * bank_kwh) / (avg_load_kw * 24.0)).min(7.0)
    } else if !hourly_projection.is_empty() {
        let hit_idx = hourly_projection
            .iter()
            .position(|p| p.projected_soc_pct <= reserve)
            .unwrap_or(hourly_projection.len());
        hit_idx as f64 / 24.0
    } else {
        hours_no_solar / 24.0
    };

    AutonomyForecast {
        current_soc_pct: (current_soc * 10.0).round() / 10.0,
        reserve_soc_pct: reserve,
        usable_kwh_remaining: (usable_kwh_remaining * 100.0).round() / 100.0,
        avg_load_kw: (avg_load_kw * 100.0).round() / 100.0,
        hours_until_reserve_no_solar: (hours_no_solar * 10.0).round() / 10.0,
        days_of_autonomy_with_forecast: (days_with_forecast * 100.0).round() / 100.0,
        min_projected_soc_48h: (min_soc * 10.0).round() / 10.0,
        next_generator_run_hint: next_gen_hint,
        hourly_projection,
    }
}

/// Evaluates zero-internet hardware health diagnostics:
/// - 24h cell imbalance drift & surge voltage sag
/// - MPPT string drop-off (shading / loose MC4 / blown string fuse)
/// - Inverter heatsink thermal rise per kW (clogged fan / intake filter)
pub fn evaluate_offgrid_diagnostics(
    snap: Option<&SiteSnapshot>,
    history: &[HistoryPoint],
    now: DateTime<Utc>,
) -> OffGridHealthReport {
    let mut findings = Vec::new();

    let (avg_delta, max_delta) = if !history.is_empty() {
        let sum: f64 = history.iter().map(|h| h.cell_delta_mv).sum();
        let max = history
            .iter()
            .map(|h| h.cell_delta_mv)
            .fold(0.0_f64, f64::max);
        (sum / history.len() as f64, max)
    } else {
        let d = snap
            .and_then(|s| s.battery_bank.cell_delta_mv)
            .unwrap_or(10) as f64;
        (d, d)
    };

    // Estimate cell voltage sag per 100A from high-load vs idle voltage points in history
    let mut idle_vs = Vec::new();
    let mut heavy_vs = Vec::new();
    for p in history {
        if p.battery_v > 40.0 {
            if p.battery_w.abs() < 400.0 {
                idle_vs.push(p.battery_v);
            } else if p.battery_w < -3000.0 {
                heavy_vs.push((p.battery_v, p.battery_w.abs() / p.battery_v));
            }
        }
    }
    let sag_mv_per_100a = if !idle_vs.is_empty() && !heavy_vs.is_empty() {
        let idle_avg = idle_vs.iter().sum::<f64>() / idle_vs.len() as f64;
        let sag_samples: Vec<f64> = heavy_vs
            .iter()
            .map(|(v, amps)| ((idle_avg - v).max(0.0) * 1000.0 / 16.0) * (100.0 / amps.max(10.0)))
            .collect();
        sag_samples.iter().sum::<f64>() / sag_samples.len() as f64
    } else {
        18.0
    };

    // 1. Battery balance finding
    if max_delta >= 120.0 {
        findings.push(DiagnosticFinding {
            category: "battery".into(),
            severity: "critical".into(),
            title: format!("High 24h Cell Imbalance ({max_delta:.0} mV peak)"),
            detail: "Inspect pack connections and schedule a controlled 55.6V top-balance cycle."
                .into(),
        });
    } else if max_delta >= 60.0 {
        findings.push(DiagnosticFinding {
            category: "battery".into(),
            severity: "warning".into(),
            title: format!("Elevated Cell Drift ({max_delta:.0} mV peak / {avg_delta:.0} mV avg)"),
            detail: "Allow full solar absorption once weekly so active/passive balancers equalize cells.".into(),
        });
    } else {
        findings.push(DiagnosticFinding {
            category: "battery".into(),
            severity: "ok".into(),
            title: format!(
                "LiFePO4 Cell Balance Healthy ({avg_delta:.0} mV avg, {max_delta:.0} mV max)"
            ),
            detail: format!("Estimated surge sag: {sag_mv_per_100a:.1} mV/cell per 100A."),
        });
    }

    // 2. MPPT string fault / drop-off check
    if let Some(s) = snap {
        for inv in &s.inverters {
            if inv.mppts.len() >= 2 {
                let max_pv = inv.mppts.iter().map(|p| p.power_w).fold(0.0_f64, f64::max);
                if max_pv >= 1200.0 {
                    for st in &inv.mppts {
                        if st.power_w < max_pv * 0.45 && st.voltage_v < 80.0 {
                            findings.push(DiagnosticFinding {
                                category: "mppt".into(),
                                severity: "warning".into(),
                                title: format!("{} MPPT {} Possible String Drop-Off", inv.name, st.index),
                                detail: format!(
                                    "String {} is at {:.0}W ({:.0}V) while sibling string produces {:.0}W — check breaker, MC4, or shading.",
                                    st.index, st.power_w, st.voltage_v, max_pv
                                ),
                            });
                        }
                    }
                }
            }

            // 3. Inverter thermal / fan dust check
            let load_kw = (inv.load_power_w + inv.pv_total_power_w * 0.5) / 1000.0;
            if inv.inverter_temp_c >= 65.0 {
                findings.push(DiagnosticFinding {
                    category: "thermal".into(),
                    severity: "critical".into(),
                    title: format!("{} High Heatsink Temp ({:.1}°C)", inv.name, inv.inverter_temp_c),
                    detail: "Clean inverter intake dust filters and verify cooling fans are spinning freely.".into(),
                });
            } else if inv.inverter_temp_c >= 52.0 && load_kw < 3.0 {
                findings.push(DiagnosticFinding {
                    category: "thermal".into(),
                    severity: "warning".into(),
                    title: format!("{} Elevated Temp at Light Load ({:.1}°C @ {:.1}kW)", inv.name, inv.inverter_temp_c, load_kw),
                    detail: "Higher-than-normal °C/kW ratio suggests dusty intake screens or warm battery room.".into(),
                });
            }
        }
    }

    if !findings.iter().any(|f| f.category == "mppt") {
        findings.push(DiagnosticFinding {
            category: "mppt".into(),
            severity: "ok".into(),
            title: "All MPPT Strings Tracking Normally".into(),
            detail: "No string drop-offs or open-circuit voltage faults detected.".into(),
        });
    }
    if !findings.iter().any(|f| f.category == "thermal") {
        findings.push(DiagnosticFinding {
            category: "thermal".into(),
            severity: "ok".into(),
            title: "Inverter Thermal & Fan Efficiency Nominal".into(),
            detail: "All inverter heatsink temperatures within normal operating range.".into(),
        });
    }

    let overall_health = if findings.iter().any(|f| f.severity == "critical") {
        "critical"
    } else if findings.iter().any(|f| f.severity == "warning") {
        "warning"
    } else {
        "healthy"
    };

    OffGridHealthReport {
        generated_at: now,
        overall_health: overall_health.into(),
        cell_delta_avg_24h_mv: (avg_delta * 10.0).round() / 10.0,
        cell_delta_max_24h_mv: (max_delta * 10.0).round() / 10.0,
        estimated_sag_mv_per_100a: (sag_mv_per_100a * 10.0).round() / 10.0,
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_core::{
        BatteryBankMetrics, InverterMetrics, MpptReading, SystemMetrics, TotalsMetrics,
    };

    #[test]
    fn autonomy_and_diagnostics_detect_mppt_dropoff_and_high_imbalance() {
        let cfg = OffGridConfig::default();
        let snap = SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "cabin".into(),
            site_name: "Cabin".into(),
            totals: TotalsMetrics {
                battery_soc_pct: 60.0,
                load_power_w: 1000.0,
                ..TotalsMetrics::default()
            },
            inverters: vec![InverterMetrics {
                id: "inv1".into(),
                name: "RUiXU RX-12K".into(),
                profile_id: "ruixu_rx12k_saj_h2".into(),
                online: true,
                inverter_temp_c: 68.0,
                mppts: vec![
                    MpptReading {
                        index: 1,
                        voltage_v: 340.0,
                        current_a: 8.0,
                        power_w: 2720.0,
                    },
                    MpptReading {
                        index: 2,
                        voltage_v: 12.0,
                        current_a: 0.0,
                        power_w: 0.0,
                    },
                ],
                ..Default::default()
            }],
            battery_bank: BatteryBankMetrics {
                cell_delta_mv: Some(135),
                ..Default::default()
            },
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };

        let auto = compute_autonomy_forecast(&cfg, Some(&snap), &[], None);
        // 40% usable of 51.2 kWh = 20.48 kWh / 1.0 kW = ~20.5 hours
        assert!(auto.hours_until_reserve_no_solar > 12.0);

        let diag = evaluate_offgrid_diagnostics(Some(&snap), &[], Utc::now());
        assert_eq!(diag.overall_health, "critical");
        assert!(diag
            .findings
            .iter()
            .any(|f| f.category == "mppt" && f.severity == "warning"));
        assert!(diag
            .findings
            .iter()
            .any(|f| f.category == "thermal" && f.severity == "critical"));
        assert!(diag
            .findings
            .iter()
            .any(|f| f.category == "battery" && f.severity == "critical"));
    }
}
