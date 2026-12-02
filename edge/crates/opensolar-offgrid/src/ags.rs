use chrono::{DateTime, Duration, Timelike, Utc};
use opensolar_core::{AgsRelayMode, GeneratorAgsConfig, SiteSnapshot};
use serde::{Deserialize, Serialize};
use std::time::Duration as StdDuration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgsRunState {
    Stopped,
    QuietHoursDeferred,
    WarmingUp,
    Running,
    ExerciseRun,
    CoolingDown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgsPersistedStats {
    pub total_runtime_hours: f64,
    pub hours_since_oil_change: f64,
    pub total_fuel_consumed: f64,
    pub total_kwh_generated: f64,
    pub total_starts: u32,
    pub last_exercise_utc: Option<DateTime<Utc>>,
    pub last_oil_change_utc: Option<DateTime<Utc>>,
}

impl Default for AgsPersistedStats {
    fn default() -> Self {
        Self {
            total_runtime_hours: 0.0,
            hours_since_oil_change: 0.0,
            total_fuel_consumed: 0.0,
            total_kwh_generated: 0.0,
            total_starts: 0,
            last_exercise_utc: None,
            last_oil_change_utc: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgsStatus {
    pub enabled: bool,
    pub state: AgsRunState,
    pub relay_energized: bool,
    pub relay_mode: AgsRelayMode,
    pub active_reason: String,
    pub quiet_hours_active: bool,
    pub manual_override: Option<String>,
    pub current_run_minutes: f64,
    pub estimated_gen_power_w: f64,
    pub cost_per_kwh_usd: f64,
    pub hours_until_oil_change: f64,
    pub oil_change_due: bool,
    pub stats: AgsPersistedStats,
    pub updated_at: DateTime<Utc>,
}

/// Stateful Smart Generator Auto-Start (AGS) engine.
/// Evaluates SOC, voltage sag, sustained L1/L2 overload, quiet hours with emergency override,
/// bulk-only fuel saver stop, scheduled exercises, warm-up/cool-down, and fuel/oil maintenance.
#[derive(Debug, Clone)]
pub struct AgsController {
    pub state: AgsRunState,
    pub active_reason: String,
    pub manual_override: Option<String>,
    pub state_entered_at: DateTime<Utc>,
    pub run_started_at: Option<DateTime<Utc>>,
    pub overload_since: Option<DateTime<Utc>>,
    pub last_tick_at: DateTime<Utc>,
    pub stats: AgsPersistedStats,
}

impl AgsController {
    pub fn new(stats: AgsPersistedStats) -> Self {
        let now = Utc::now();
        Self {
            state: AgsRunState::Stopped,
            active_reason: "Standby — battery SOC above start threshold".into(),
            manual_override: None,
            state_entered_at: now,
            run_started_at: None,
            overload_since: None,
            last_tick_at: now,
            stats,
        }
    }

    pub fn is_quiet_hours(now_utc: DateTime<Utc>, tz_offset_hours: i32, cfg: &GeneratorAgsConfig) -> bool {
        let local = now_utc + Duration::hours(i64::from(tz_offset_hours));
        let h = local.hour() as u8;
        if cfg.quiet_hours_start == cfg.quiet_hours_end {
            return false;
        }
        if cfg.quiet_hours_start > cfg.quiet_hours_end {
            // Wraps midnight (e.g. 22:00 -> 07:00)
            h >= cfg.quiet_hours_start || h < cfg.quiet_hours_end
        } else {
            h >= cfg.quiet_hours_start && h < cfg.quiet_hours_end
        }
    }

    pub fn apply_manual_command(&mut self, cmd: &str, fuel_units: Option<f64>, now: DateTime<Utc>) -> String {
        match cmd {
            "start" => {
                self.manual_override = Some("force_start".into());
                self.transition(AgsRunState::WarmingUp, "Manual generator start requested", now);
                self.run_started_at = Some(now);
                self.stats.total_starts += 1;
                "Manual generator start initiated (warming up).".into()
            }
            "exercise" => {
                self.manual_override = Some("exercise".into());
                self.transition(AgsRunState::ExerciseRun, "Manual scheduled exercise run", now);
                self.run_started_at = Some(now);
                self.stats.total_starts += 1;
                self.stats.last_exercise_utc = Some(now);
                "Generator exercise run started.".into()
            }
            "stop" => {
                self.manual_override = Some("force_stop".into());
                if matches!(self.state, AgsRunState::Running | AgsRunState::ExerciseRun | AgsRunState::WarmingUp) {
                    self.transition(AgsRunState::CoolingDown, "Manual stop — entering cool-down", now);
                } else {
                    self.transition(AgsRunState::Stopped, "Manual stop active", now);
                }
                "Manual generator stop engaged.".into()
            }
            "auto" => {
                self.manual_override = None;
                self.active_reason = "Returned to automatic AGS control".into();
                "Generator returned to automatic AGS mode.".into()
            }
            "log_oil_change" => {
                self.stats.hours_since_oil_change = 0.0;
                self.stats.last_oil_change_utc = Some(now);
                "Oil change logged — maintenance hour counter reset to 0.0h.".into()
            }
            "log_fuel" => {
                let added = fuel_units.unwrap_or(0.0).max(0.0);
                self.stats.total_fuel_consumed += added;
                format!("Logged {added:.2} fuel units into generator fuel ledger.")
            }
            other => format!("Unknown AGS command `{other}`"),
        }
    }

    fn transition(&mut self, next: AgsRunState, reason: impl Into<String>, now: DateTime<Utc>) {
        if self.state != next {
            self.state = next;
            self.state_entered_at = now;
        }
        self.active_reason = reason.into();
    }

    /// Evaluates one AGS control tick and returns the current `AgsStatus` plus whether
    /// the physical generator relay should currently be energized.
    pub fn evaluate(
        &mut self,
        cfg: &GeneratorAgsConfig,
        snap: Option<&SiteSnapshot>,
        tz_offset_hours: i32,
        now: DateTime<Utc>,
    ) -> AgsStatus {
        let dt_secs = (now - self.last_tick_at).num_milliseconds().clamp(0, 60_000) as f64 / 1000.0;
        self.last_tick_at = now;

        let (soc, batt_v, load_w, gen_w) = snap
            .map(|s| {
                (
                    s.totals.battery_soc_pct,
                    s.totals.battery_voltage_v,
                    s.totals.load_power_w,
                    s.totals.generator_power_w,
                )
            })
            .unwrap_or((50.0, 52.5, 0.0, 0.0));

        let quiet = Self::is_quiet_hours(now, tz_offset_hours, cfg);

        // Accumulate runtime, fuel burn, and kWh while generator is running
        if matches!(self.state, AgsRunState::Running | AgsRunState::ExerciseRun) && dt_secs > 0.0 {
            let dt_hrs = dt_secs / 3600.0;
            self.stats.total_runtime_hours += dt_hrs;
            self.stats.hours_since_oil_change += dt_hrs;
            let eff_gen_w = if gen_w > 50.0 {
                gen_w
            } else {
                // Estimate bulk charging + house load when dry-running without live gen CT
                (cfg.rated_kw * 1000.0 * 0.65).min(cfg.rated_kw * 1000.0)
            };
            let load_frac = (eff_gen_w / (cfg.rated_kw.max(1.0) * 1000.0)).clamp(0.25, 1.0);
            // Typical inverter generator fuel curve: ~35% no-load + 65% proportional to load
            let burn_rate = cfg.fuel_rate_full_load_per_hr * (0.35 + 0.65 * load_frac);
            self.stats.total_fuel_consumed += burn_rate * dt_hrs;
            self.stats.total_kwh_generated += (eff_gen_w / 1000.0) * dt_hrs;
        }

        // Track sustained overload dwell
        if load_w >= cfg.overload_assist_w {
            if self.overload_since.is_none() {
                self.overload_since = Some(now);
            }
        } else {
            self.overload_since = None;
        }
        let overload_triggered = self
            .overload_since
            .map(|t| (now - t).num_seconds() >= cfg.overload_dwell_s as i64)
            .unwrap_or(false);

        let emergency_low = soc <= cfg.emergency_soc_pct && soc > 0.1;
        let low_soc_or_v = (soc <= cfg.start_soc_pct && soc > 0.1) || (batt_v > 20.0 && batt_v <= cfg.start_voltage_v);
        let exercise_due = cfg.exercise_enabled
            && !quiet
            && self
                .stats
                .last_exercise_utc
                .map(|last| (now - last).num_days() >= i64::from(cfg.exercise_interval_days))
                .unwrap_or(false);

        let elapsed_in_state_s = (now - self.state_entered_at).num_seconds().max(0) as u64;

        // State machine transitions
        match self.state {
            AgsRunState::WarmingUp => {
                if elapsed_in_state_s >= cfg.warmup_seconds {
                    self.transition(AgsRunState::Running, "Generator warmed up — active bulk charge/assist", now);
                }
            }
            AgsRunState::CoolingDown => {
                if elapsed_in_state_s >= cfg.cooldown_seconds {
                    self.run_started_at = None;
                    self.transition(AgsRunState::Stopped, "Cool-down complete — generator stopped", now);
                }
            }
            AgsRunState::ExerciseRun => {
                if elapsed_in_state_s >= u64::from(cfg.exercise_duration_min) * 60 {
                    self.manual_override = None;
                    self.transition(AgsRunState::CoolingDown, "Scheduled exercise complete — cooling down", now);
                }
            }
            AgsRunState::Running => {
                if self.manual_override.as_deref() != Some("force_start") {
                    if soc >= cfg.stop_soc_pct && !overload_triggered {
                        self.transition(
                            AgsRunState::CoolingDown,
                            format!("Bulk-Only Fuel Saver reached {:.0}% SOC — cooling down", cfg.stop_soc_pct),
                            now,
                        );
                    } else if quiet && !emergency_low && soc >= cfg.start_soc_pct + 5.0 {
                        self.transition(
                            AgsRunState::CoolingDown,
                            "Quiet hours entered with safe SOC — cooling down",
                            now,
                        );
                    }
                }
            }
            AgsRunState::Stopped | AgsRunState::QuietHoursDeferred => {
                if cfg.enabled && self.manual_override.as_deref() != Some("force_stop") {
                    if emergency_low {
                        self.run_started_at = Some(now);
                        self.stats.total_starts += 1;
                        self.transition(
                            AgsRunState::WarmingUp,
                            format!("EMERGENCY SOC ({soc:.1}% ≤ {:.0}%) overriding quiet hours", cfg.emergency_soc_pct),
                            now,
                        );
                    } else if low_soc_or_v || overload_triggered {
                        if quiet {
                            self.transition(
                                AgsRunState::QuietHoursDeferred,
                                format!(
                                    "Start needed (SOC {soc:.1}%, {batt_v:.1}V) but deferred by Quiet Hours ({:02}:00–{:02}:00)",
                                    cfg.quiet_hours_start, cfg.quiet_hours_end
                                ),
                                now,
                            );
                        } else {
                            self.run_started_at = Some(now);
                            self.stats.total_starts += 1;
                            let why = if overload_triggered {
                                format!("Sustained overload ({load_w:.0}W ≥ {:.0}W)", cfg.overload_assist_w)
                            } else {
                                format!("Low battery trigger (SOC {soc:.1}%, {batt_v:.1}V)")
                            };
                            self.transition(AgsRunState::WarmingUp, why, now);
                        }
                    } else if exercise_due {
                        self.run_started_at = Some(now);
                        self.stats.total_starts += 1;
                        self.stats.last_exercise_utc = Some(now);
                        self.transition(AgsRunState::ExerciseRun, "Scheduled periodic generator exercise", now);
                    } else if self.state == AgsRunState::QuietHoursDeferred {
                        self.transition(AgsRunState::Stopped, "Standby — battery recovered above threshold", now);
                    }
                }
            }
        }

        self.status(cfg, snap, tz_offset_hours, now)
    }

    /// Pure read-only AGS status projection (never transitions state, never accrues runtime/fuel).
    pub fn status(
        &self,
        cfg: &GeneratorAgsConfig,
        snap: Option<&SiteSnapshot>,
        tz_offset_hours: i32,
        now: DateTime<Utc>,
    ) -> AgsStatus {
        let quiet = Self::is_quiet_hours(now, tz_offset_hours, cfg);
        let gen_w = snap.map(|s| s.totals.generator_power_w).unwrap_or(0.0);
        let relay_energized = matches!(
            self.state,
            AgsRunState::WarmingUp | AgsRunState::Running | AgsRunState::ExerciseRun | AgsRunState::CoolingDown
        );

        let current_run_minutes = self
            .run_started_at
            .filter(|_| relay_energized)
            .map(|t| (now - t).num_seconds().max(0) as f64 / 60.0)
            .unwrap_or(0.0);

        let cost_per_kwh_usd = if self.stats.total_kwh_generated > 0.1 {
            (self.stats.total_fuel_consumed * cfg.fuel_price_per_unit) / self.stats.total_kwh_generated
        } else {
            (cfg.fuel_rate_full_load_per_hr * cfg.fuel_price_per_unit) / cfg.rated_kw.max(1.0)
        };

        let hours_until_oil_change = (cfg.oil_change_interval_hours - self.stats.hours_since_oil_change).max(0.0);

        AgsStatus {
            enabled: cfg.enabled,
            state: self.state,
            relay_energized,
            relay_mode: cfg.relay_mode,
            active_reason: self.active_reason.clone(),
            quiet_hours_active: quiet,
            manual_override: self.manual_override.clone(),
            current_run_minutes: (current_run_minutes * 10.0).round() / 10.0,
            estimated_gen_power_w: gen_w,
            cost_per_kwh_usd: (cost_per_kwh_usd * 100.0).round() / 100.0,
            hours_until_oil_change: (hours_until_oil_change * 10.0).round() / 10.0,
            oil_change_due: self.stats.hours_since_oil_change >= cfg.oil_change_interval_hours,
            stats: self.stats.clone(),
            updated_at: now,
        }
    }
}

/// Optional local Shelly relay actuation for physical AGS dry-contact start/stop.
pub async fn dispatch_shelly_relay(endpoint: &str, turn_on: bool) -> bool {
    let base = endpoint.trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return false;
    }
    let Ok(client) = reqwest::Client::builder()
        .timeout(StdDuration::from_secs(2))
        .build()
    else {
        return false;
    };
    let on_str = if turn_on { "true" } else { "false" };
    let url = format!("{base}/rpc/Switch.Set?id=0&on={on_str}");
    client
        .get(&url)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

/// Actuates a Raspberry Pi GPIO pin via libgpiod (`gpioset`) or legacy sysfs GPIO.
pub fn dispatch_gpio_pin(pin_str: &str, energized: bool) -> bool {
    let Ok(pin) = pin_str.trim().parse::<u16>() else {
        return false;
    };
    let val = if energized { "1" } else { "0" };
    if let Ok(st) = std::process::Command::new("gpioset")
        .args(["gpiochip0", &format!("{pin}={val}")])
        .status()
    {
        if st.success() {
            return true;
        }
    }
    let sysfs = format!("/sys/class/gpio/gpio{pin}/value");
    if std::path::Path::new(&sysfs).exists() {
        return std::fs::write(&sysfs, format!("{val}\n")).is_ok();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use opensolar_core::{BatteryBankMetrics, SystemMetrics, TotalsMetrics};

    fn mock_snap(soc: f64, voltage: f64, load_w: f64) -> SiteSnapshot {
        SiteSnapshot {
            timestamp: Utc::now(),
            site_id: "cabin".into(),
            site_name: "Off-Grid Cabin".into(),
            totals: TotalsMetrics {
                load_power_w: load_w,
                battery_power_w: -load_w,
                battery_soc_pct: soc,
                battery_voltage_v: voltage,
                battery_current_a: -load_w / voltage.max(1.0),
                ..TotalsMetrics::default()
            },
            inverters: vec![],
            battery_bank: BatteryBankMetrics {
                soc_pct: soc,
                voltage_v: voltage,
                cell_min_mv: Some(3250),
                cell_max_mv: Some(3260),
                cell_delta_mv: Some(10),
                max_temp_c: 22.0,
                estimated_runtime_min: Some(120),
                ..BatteryBankMetrics::default()
            },
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        }
    }

    #[test]
    fn ags_enforces_quiet_hours_emergency_override_and_bulk_only_stop() {
        let mut cfg = GeneratorAgsConfig::default();
        cfg.enabled = true;
        cfg.start_soc_pct = 20.0;
        cfg.stop_soc_pct = 85.0;
        cfg.emergency_soc_pct = 12.0;
        cfg.quiet_hours_start = 22;
        cfg.quiet_hours_end = 7;
        cfg.warmup_seconds = 30;
        cfg.cooldown_seconds = 60;

        let mut ags = AgsController::new(AgsPersistedStats::default());
        // 23:00 local (tz=0) -> inside quiet hours
        let night = Utc.with_ymd_and_hms(2026, 12, 2, 23, 0, 0).unwrap();

        // Low SOC (18%) during quiet hours -> deferred
        let st1 = ags.evaluate(&cfg, Some(&mock_snap(18.0, 51.0, 900.0)), 0, night);
        assert_eq!(st1.state, AgsRunState::QuietHoursDeferred);
        assert!(!st1.relay_energized);

        // Critical Emergency SOC (11%) overrides quiet hours -> WarmingUp
        let st2 = ags.evaluate(&cfg, Some(&mock_snap(11.0, 49.5, 900.0)), 0, night + Duration::seconds(10));
        assert_eq!(st2.state, AgsRunState::WarmingUp);
        assert!(st2.relay_energized);

        // After 35s warm-up -> Running
        let st3 = ags.evaluate(&cfg, Some(&mock_snap(35.0, 52.8, 900.0)), 0, night + Duration::seconds(45));
        assert_eq!(st3.state, AgsRunState::Running);

        // Daytime Bulk-Only Fuel Saver reached (86% >= 85%) -> CoolingDown
        let morning = Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap();
        let st4 = ags.evaluate(&cfg, Some(&mock_snap(86.0, 54.4, 900.0)), 0, morning);
        assert_eq!(st4.state, AgsRunState::CoolingDown);

        // After cool-down -> Stopped
        let st5 = ags.evaluate(&cfg, Some(&mock_snap(86.0, 54.0, 900.0)), 0, morning + Duration::seconds(65));
        assert_eq!(st5.state, AgsRunState::Stopped);
        assert!(!st5.relay_energized);
    }
}
