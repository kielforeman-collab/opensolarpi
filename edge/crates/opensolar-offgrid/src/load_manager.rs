use chrono::{DateTime, Utc};
use opensolar_core::{LoadSheddingConfig, SiteSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TierRuntimeState {
    pub id: String,
    pub name: String,
    pub priority: u8,
    pub shed: bool,
    pub shed_below_soc_pct: f64,
    pub manual_override: Option<String>,
    pub dwell_remaining_s: u64,
    pub reason: String,
    pub estimated_watts: f64,
    pub relay_kind: String,
    pub endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DumpLoadRuntimeState {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub manual_override: Option<String>,
    pub dwell_remaining_s: u64,
    pub reason: String,
    pub estimated_watts: f64,
    pub relay_kind: String,
    pub endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitPhaseBalanceStatus {
    pub load_l1_w: f64,
    pub load_l2_w: f64,
    pub imbalance_w: f64,
    pub imbalance_warning: bool,
    pub leg_overload_warning: bool,
    pub heavier_leg: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadManagerStatus {
    pub enabled: bool,
    pub split_phase: SplitPhaseBalanceStatus,
    pub shed_watts_total: f64,
    pub active_dump_watts_total: f64,
    pub tiers: Vec<TierRuntimeState>,
    pub dump_loads: Vec<DumpLoadRuntimeState>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
struct CircuitMemory {
    state: bool,
    last_changed: Option<DateTime<Utc>>,
    manual_override: Option<String>, // "force_on" | "force_off" | None
}

/// Autonomous off-grid load shedding, split-phase L1/L2 imbalance guard, and
/// surplus PV opportunity dump-load controller with compressor-safe dwell hysteresis.
#[derive(Debug, Default, Clone)]
pub struct OffGridLoadManager {
    shed_mem: HashMap<String, CircuitMemory>,
    dump_mem: HashMap<String, CircuitMemory>,
}

impl OffGridLoadManager {
    pub fn set_override(&mut self, kind: &str, id: &str, mode: &str, now: DateTime<Utc>) -> String {
        let map = if kind == "dump" {
            &mut self.dump_mem
        } else {
            &mut self.shed_mem
        };
        let entry = map.entry(id.to_string()).or_insert(CircuitMemory {
            state: false,
            last_changed: None,
            manual_override: None,
        });
        match mode {
            "shed" | "force_on" => {
                entry.manual_override = Some("force_on".into());
                entry.state = true;
                entry.last_changed = Some(now);
                format!("Manual override active for `{id}` -> ON/SHED.")
            }
            "restore" | "force_off" => {
                entry.manual_override = Some("force_off".into());
                entry.state = false;
                entry.last_changed = Some(now);
                format!("Manual override active for `{id}` -> OFF/RESTORED.")
            }
            "auto" => {
                entry.manual_override = None;
                format!("Returned `{id}` to automatic off-grid control.")
            }
            other => format!("Unknown load override `{other}`"),
        }
    }

    /// Pure read-only projection of current load-shedding and dump-load states.
    /// Does not mutate circuit memory, dwell timers, or relay state.
    pub fn status(
        &self,
        cfg: &LoadSheddingConfig,
        snap: Option<&SiteSnapshot>,
        now: DateTime<Utc>,
    ) -> LoadManagerStatus {
        let (l1_w, l2_w) = if let Some(s) = snap {
            let l1: f64 = s.inverters.iter().map(|i| i.load_power_l1_w).sum();
            let l2: f64 = s.inverters.iter().map(|i| i.load_power_l2_w).sum();
            (l1, l2)
        } else {
            (0.0, 0.0)
        };

        let imbalance_w = (l1_w - l2_w).abs();
        let imbalance_warning = imbalance_w >= cfg.split_phase_max_imbalance_w;
        let leg_overload_warning = l1_w >= cfg.leg_overload_w || l2_w >= cfg.leg_overload_w;
        let heavier_leg = if (l1_w - l2_w).abs() < 50.0 {
            "Balanced".into()
        } else if l1_w > l2_w {
            "L1".into()
        } else {
            "L2".into()
        };
        let sp_note = if leg_overload_warning {
            format!(
                "LEG OVERLOAD GUARD: {heavier_leg} at {:.0}W (limit {:.0}W)",
                l1_w.max(l2_w),
                cfg.leg_overload_w
            )
        } else if imbalance_warning {
            format!(
                "Split-phase imbalance {:.0}W exceeds {:.0}W ({heavier_leg} heavier)",
                imbalance_w, cfg.split_phase_max_imbalance_w
            )
        } else {
            format!("Split-phase L1/L2 balanced within {:.0}W", imbalance_w)
        };

        let mut tiers_out = Vec::with_capacity(cfg.tiers.len());
        let mut shed_watts_total = 0.0;
        for tier in &cfg.tiers {
            let mem = self.shed_mem.get(&tier.id);
            let shed = mem.map(|m| m.state).unwrap_or(false);
            let manual_override = mem.and_then(|m| m.manual_override.clone());
            let elapsed_s = mem
                .and_then(|m| m.last_changed)
                .map(|t| (now - t).num_seconds().max(0) as u64)
                .unwrap_or(tier.min_dwell_seconds);
            let dwell_rem = tier.min_dwell_seconds.saturating_sub(elapsed_s);
            let reason = if let Some(ov) = &manual_override {
                format!("Manual override ({ov})")
            } else if !cfg.enabled {
                "Load shedding disabled".into()
            } else if shed {
                format!(
                    "Shed active (restores at {:.0}% SOC)",
                    tier.restore_above_soc_pct
                )
            } else {
                format!("Powered (sheds below {:.0}% SOC)", tier.shed_below_soc_pct)
            };
            if shed {
                shed_watts_total += tier.estimated_watts;
            }
            tiers_out.push(TierRuntimeState {
                id: tier.id.clone(),
                name: tier.name.clone(),
                priority: tier.priority,
                shed,
                shed_below_soc_pct: tier.shed_below_soc_pct,
                manual_override,
                dwell_remaining_s: dwell_rem,
                reason,
                estimated_watts: tier.estimated_watts,
                relay_kind: tier.relay_kind.clone(),
                endpoint: tier.endpoint.clone(),
            });
        }

        let mut dump_out = Vec::with_capacity(cfg.dump_loads.len());
        let mut active_dump_watts_total = 0.0;
        for dl in &cfg.dump_loads {
            let mem = self.dump_mem.get(&dl.id);
            let active = mem.map(|m| m.state).unwrap_or(false);
            let manual_override = mem.and_then(|m| m.manual_override.clone());
            let elapsed_s = mem
                .and_then(|m| m.last_changed)
                .map(|t| (now - t).num_seconds().max(0) as u64)
                .unwrap_or(dl.min_dwell_seconds);
            let dwell_rem = dl.min_dwell_seconds.saturating_sub(elapsed_s);
            let reason = if let Some(ov) = &manual_override {
                format!("Manual override ({ov})")
            } else if !cfg.enabled {
                "Standby (disabled)".into()
            } else if active {
                format!(
                    "Diverting excess PV (stops below {:.0}% SOC)",
                    dl.disable_below_soc_pct
                )
            } else {
                format!(
                    "Standby (enables at SOC ≥ {:.0}% & surplus ≥ {:.0}W)",
                    dl.enable_above_soc_pct, dl.min_surplus_w
                )
            };
            if active {
                active_dump_watts_total += dl.estimated_watts;
            }
            dump_out.push(DumpLoadRuntimeState {
                id: dl.id.clone(),
                name: dl.name.clone(),
                active,
                manual_override,
                dwell_remaining_s: dwell_rem,
                reason,
                estimated_watts: dl.estimated_watts,
                relay_kind: dl.relay_kind.clone(),
                endpoint: dl.endpoint.clone(),
            });
        }

        LoadManagerStatus {
            enabled: cfg.enabled,
            split_phase: SplitPhaseBalanceStatus {
                load_l1_w: l1_w.round(),
                load_l2_w: l2_w.round(),
                imbalance_w: imbalance_w.round(),
                imbalance_warning,
                leg_overload_warning,
                heavier_leg,
                note: sp_note,
            },
            shed_watts_total,
            active_dump_watts_total,
            tiers: tiers_out,
            dump_loads: dump_out,
            updated_at: now,
        }
    }

    pub fn evaluate(
        &mut self,
        cfg: &LoadSheddingConfig,
        snap: Option<&SiteSnapshot>,
        now: DateTime<Utc>,
    ) -> LoadManagerStatus {
        self.evaluate_with_cistern(cfg, snap, now, None)
    }

    pub fn evaluate_with_cistern(
        &mut self,
        cfg: &LoadSheddingConfig,
        snap: Option<&SiteSnapshot>,
        now: DateTime<Utc>,
        cistern_allows_pump: Option<bool>,
    ) -> LoadManagerStatus {
        let (soc, pv_w, load_w, l1_w, l2_w) = if let Some(s) = snap {
            let l1: f64 = s.inverters.iter().map(|i| i.load_power_l1_w).sum();
            let l2: f64 = s.inverters.iter().map(|i| i.load_power_l2_w).sum();
            (
                s.totals.battery_soc_pct,
                s.totals.pv_power_w,
                s.totals.load_power_w,
                l1,
                l2,
            )
        } else {
            (75.0, 0.0, 0.0, 0.0, 0.0)
        };

        let imbalance_w = (l1_w - l2_w).abs();
        let imbalance_warning = imbalance_w >= cfg.split_phase_max_imbalance_w;
        let leg_overload_warning = l1_w >= cfg.leg_overload_w || l2_w >= cfg.leg_overload_w;
        let heavier_leg = if (l1_w - l2_w).abs() < 50.0 {
            "Balanced".into()
        } else if l1_w > l2_w {
            "L1".into()
        } else {
            "L2".into()
        };

        let sp_note = if leg_overload_warning {
            format!(
                "LEG OVERLOAD GUARD: {heavier_leg} at {:.0}W (limit {:.0}W) — shedding Priority 1 tier!",
                l1_w.max(l2_w),
                cfg.leg_overload_w
            )
        } else if imbalance_warning {
            format!(
                "Split-phase imbalance {:.0}W exceeds {:.0}W ({heavier_leg} heavier)",
                imbalance_w, cfg.split_phase_max_imbalance_w
            )
        } else {
            format!("Split-phase L1/L2 balanced within {:.0}W", imbalance_w)
        };

        // 1. Evaluate Load Shedding Tiers
        let mut tiers_out = Vec::with_capacity(cfg.tiers.len());
        let mut shed_watts_total = 0.0;

        for tier in &cfg.tiers {
            let mem = self
                .shed_mem
                .entry(tier.id.clone())
                .or_insert(CircuitMemory {
                    state: false,
                    last_changed: None,
                    manual_override: None,
                });
            let elapsed_s = mem
                .last_changed
                .map(|t| (now - t).num_seconds().max(0) as u64)
                .unwrap_or(tier.min_dwell_seconds);
            let dwell_rem = tier.min_dwell_seconds.saturating_sub(elapsed_s);

            let reason = if let Some(ov) = &mem.manual_override {
                format!("Manual override ({ov})")
            } else if !cfg.enabled {
                mem.state = false;
                "Load shedding disabled".into()
            } else if leg_overload_warning && tier.priority == 1 {
                if !mem.state {
                    mem.state = true;
                    mem.last_changed = Some(now);
                }
                "SHED: Split-phase single-leg overload protection".into()
            } else if !mem.state && soc <= tier.shed_below_soc_pct && soc > 0.1 {
                if dwell_rem == 0 {
                    mem.state = true;
                    mem.last_changed = Some(now);
                    format!("SHED: SOC {soc:.1}% ≤ {:.0}%", tier.shed_below_soc_pct)
                } else {
                    format!("Waiting {dwell_rem}s min-dwell before shedding")
                }
            } else if mem.state && soc >= tier.restore_above_soc_pct && !leg_overload_warning {
                if dwell_rem == 0 {
                    mem.state = false;
                    mem.last_changed = Some(now);
                    format!(
                        "RESTORED: SOC {soc:.1}% ≥ {:.0}%",
                        tier.restore_above_soc_pct
                    )
                } else {
                    format!("Holding shed ({dwell_rem}s compressor dwell remaining)")
                }
            } else if mem.state {
                format!(
                    "Shed active (restores at {:.0}% SOC)",
                    tier.restore_above_soc_pct
                )
            } else {
                format!("Powered (sheds below {:.0}% SOC)", tier.shed_below_soc_pct)
            };

            if mem.state {
                shed_watts_total += tier.estimated_watts;
            }
            tiers_out.push(TierRuntimeState {
                id: tier.id.clone(),
                name: tier.name.clone(),
                priority: tier.priority,
                shed: mem.state,
                shed_below_soc_pct: tier.shed_below_soc_pct,
                manual_override: mem.manual_override.clone(),
                dwell_remaining_s: dwell_rem,
                reason,
                estimated_watts: tier.estimated_watts,
                relay_kind: tier.relay_kind.clone(),
                endpoint: tier.endpoint.clone(),
            });
        }

        // 2. Evaluate Surplus PV Opportunity Dump Loads (with Cistern Level Gate)
        let mut dump_out = Vec::with_capacity(cfg.dump_loads.len());
        let mut active_dump_watts_total = 0.0;
        let surplus_w = (pv_w - load_w).max(0.0);

        for dl in &cfg.dump_loads {
            let mem = self.dump_mem.entry(dl.id.clone()).or_insert(CircuitMemory {
                state: false,
                last_changed: None,
                manual_override: None,
            });
            let elapsed_s = mem
                .last_changed
                .map(|t| (now - t).num_seconds().max(0) as u64)
                .unwrap_or(dl.min_dwell_seconds);
            let dwell_rem = dl.min_dwell_seconds.saturating_sub(elapsed_s);
            let cistern_blocked = dl.id.contains("cistern") && cistern_allows_pump == Some(false);

            let reason = if let Some(ov) = &mem.manual_override {
                format!("Manual override ({ov})")
            } else if !cfg.enabled || leg_overload_warning {
                if mem.state {
                    mem.state = false;
                    mem.last_changed = Some(now);
                }
                "Standby (disabled or overload active)".into()
            } else if cistern_blocked {
                if mem.state {
                    mem.state = false;
                    mem.last_changed = Some(now);
                }
                "PAUSED: Cistern level full — well pump dump load gated".into()
            } else if !mem.state && soc >= dl.enable_above_soc_pct && surplus_w >= dl.min_surplus_w
            {
                if dwell_rem == 0 {
                    mem.state = true;
                    mem.last_changed = Some(now);
                    format!(
                        "ACTIVE: diverting {surplus_w:.0}W surplus PV (SOC {soc:.1}% ≥ {:.0}%)",
                        dl.enable_above_soc_pct
                    )
                } else {
                    format!("Surplus ready ({dwell_rem}s min-dwell remaining)")
                }
            } else if mem.state && soc <= dl.disable_below_soc_pct {
                if dwell_rem == 0 {
                    mem.state = false;
                    mem.last_changed = Some(now);
                    format!("STOPPED: SOC {soc:.1}% ≤ {:.0}%", dl.disable_below_soc_pct)
                } else {
                    format!("Active dump ({dwell_rem}s min-dwell remaining)")
                }
            } else if mem.state {
                format!(
                    "Diverting excess PV (stops below {:.0}% SOC)",
                    dl.disable_below_soc_pct
                )
            } else {
                format!(
                    "Standby (enables at SOC ≥ {:.0}% & surplus ≥ {:.0}W)",
                    dl.enable_above_soc_pct, dl.min_surplus_w
                )
            };

            if mem.state {
                active_dump_watts_total += dl.estimated_watts;
            }
            dump_out.push(DumpLoadRuntimeState {
                id: dl.id.clone(),
                name: dl.name.clone(),
                active: mem.state,
                manual_override: mem.manual_override.clone(),
                dwell_remaining_s: dwell_rem,
                reason,
                estimated_watts: dl.estimated_watts,
                relay_kind: dl.relay_kind.clone(),
                endpoint: dl.endpoint.clone(),
            });
        }

        LoadManagerStatus {
            enabled: cfg.enabled,
            split_phase: SplitPhaseBalanceStatus {
                load_l1_w: l1_w.round(),
                load_l2_w: l2_w.round(),
                imbalance_w: imbalance_w.round(),
                imbalance_warning,
                leg_overload_warning,
                heavier_leg,
                note: sp_note,
            },
            shed_watts_total,
            active_dump_watts_total,
            tiers: tiers_out,
            dump_loads: dump_out,
            updated_at: now,
        }
    }
}

/// Actuates a physical Shelly Gen2, Shelly Gen1, Tasmota, or Raspberry Pi GPIO relay.
pub async fn actuate_circuit_relay(relay_kind: &str, endpoint: &str, energized: bool) -> bool {
    let ep = endpoint.trim().trim_end_matches('/');
    match relay_kind {
        "shelly_gen2" => crate::ags::dispatch_shelly_relay(ep, energized).await,
        "shelly_gen1" => {
            if !ep.starts_with("http://") && !ep.starts_with("https://") {
                return false;
            }
            let client = crate::shared_http_client();
            let turn = if energized { "on" } else { "off" };
            client
                .get(format!("{ep}/relay/0?turn={turn}"))
                .timeout(crate::LAN_TIMEOUT)
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
        }
        "tasmota" => {
            if !ep.starts_with("http://") && !ep.starts_with("https://") {
                return false;
            }
            let client = crate::shared_http_client();
            let cmd = if energized { "On" } else { "Off" };
            client
                .get(format!("{ep}/cm?cmnd=Power%20{cmd}"))
                .timeout(crate::LAN_TIMEOUT)
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false)
        }
        "gpio_pin" => crate::ags::dispatch_gpio_pin_async(ep.to_string(), energized).await,
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test setup mutates Default configs
mod tests {
    use super::*;
    use chrono::Duration;
    use opensolar_core::{BatteryBankMetrics, InverterMetrics, SystemMetrics, TotalsMetrics};

    fn snap_with(soc: f64, pv_w: f64, l1_w: f64, l2_w: f64) -> SiteSnapshot {
        SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "offgrid".into(),
            site_name: "OffGrid".into(),
            totals: TotalsMetrics {
                pv_power_w: pv_w,
                load_power_w: l1_w + l2_w,
                battery_soc_pct: soc,
                ..TotalsMetrics::default()
            },
            inverters: vec![InverterMetrics {
                id: "inv1".into(),
                name: "RX-12K".into(),
                profile_id: "ruixu_rx12k_saj_h2".into(),
                online: true,
                load_power_l1_w: l1_w,
                load_power_l2_w: l2_w,
                load_power_w: l1_w + l2_w,
                ..Default::default()
            }],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        }
    }

    #[test]
    fn load_manager_sheds_tiers_detects_split_phase_overload_and_runs_dump_loads() {
        let mut cfg = LoadSheddingConfig::default();
        cfg.enabled = true;
        cfg.tiers = vec![
            opensolar_core::LoadShedTier {
                id: "tier1".into(),
                name: "Tier 1".into(),
                priority: 1,
                shed_below_soc_pct: 40.0,
                restore_above_soc_pct: 52.0,
                min_dwell_seconds: 300,
                relay_kind: "shelly_gen2".into(),
                endpoint: "http://127.0.0.1".into(),
                estimated_watts: 1000.0,
            },
            opensolar_core::LoadShedTier {
                id: "tier2".into(),
                name: "Tier 2".into(),
                priority: 2,
                shed_below_soc_pct: 18.0,
                restore_above_soc_pct: 28.0,
                min_dwell_seconds: 180,
                relay_kind: "shelly_gen2".into(),
                endpoint: "http://127.0.0.1".into(),
                estimated_watts: 1000.0,
            },
        ];
        cfg.dump_loads = vec![opensolar_core::DumpLoadConfig {
            id: "dump1".into(),
            name: "Dump".into(),
            enable_above_soc_pct: 92.0,
            disable_below_soc_pct: 86.0,
            min_surplus_w: 1500.0,
            min_dwell_seconds: 300,
            relay_kind: "shelly_gen2".into(),
            endpoint: "http://127.0.0.1".into(),
            estimated_watts: 2000.0,
        }];
        let mut mgr = OffGridLoadManager::default();
        let t0 = Utc::now();

        // SOC drops to 35% -> Priority 1 tier (shed <= 40%) sheds immediately
        let s1 = mgr.evaluate(&cfg, Some(&snap_with(35.0, 200.0, 900.0, 900.0)), t0);
        assert!(s1.tiers[0].shed);
        assert!(!s1.tiers[1].shed);
        // 1.7: runtime tiers carry the configured shed threshold for the UI
        // (was rendered as `Shed below undefined%`).
        assert_eq!(s1.tiers[0].shed_below_soc_pct, 40.0);
        assert_eq!(s1.tiers[1].shed_below_soc_pct, 18.0);

        // SOC recovers to 55% within 60s -> dwell holds shed for compressor safety
        let s2 = mgr.evaluate(
            &cfg,
            Some(&snap_with(55.0, 4000.0, 900.0, 900.0)),
            t0 + Duration::seconds(60),
        );
        assert!(s2.tiers[0].shed);

        // After 310s dwell -> restores cleanly
        let s3 = mgr.evaluate(
            &cfg,
            Some(&snap_with(55.0, 4000.0, 900.0, 900.0)),
            t0 + Duration::seconds(310),
        );
        assert!(!s3.tiers[0].shed);

        // Split-phase L1 overload (5800W vs 600W) triggers warning and sheds Priority 1
        let s4 = mgr.evaluate(
            &cfg,
            Some(&snap_with(80.0, 3000.0, 5800.0, 600.0)),
            t0 + Duration::seconds(620),
        );
        assert!(s4.split_phase.leg_overload_warning);
        assert!(s4.split_phase.imbalance_warning);
        assert!(s4.tiers[0].shed);

        // Full battery (94%) + 4000W surplus PV activates DHW opportunity dump load
        let s5 = mgr.evaluate(
            &cfg,
            Some(&snap_with(94.0, 5500.0, 700.0, 700.0)),
            t0 + Duration::seconds(950),
        );
        assert!(s5.dump_loads[0].active);
        assert!(s5.active_dump_watts_total > 0.0);
    }
}
