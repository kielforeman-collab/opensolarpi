#[allow(unused_imports)]
use super::*;

/// Stateful Smart Generator Auto-Start (AGS) engine.
/// Evaluates SOC, voltage sag, sustained L1/L2 overload, quiet hours with emergency override,
/// bulk-only fuel saver stop, scheduled exercises, warm-up/cool-down, safety interlocks
/// (max runtime, low fuel, over-temperature, actuation fault), and fuel/oil maintenance.
#[derive(Debug, Clone)]
pub struct AgsController {
    pub state: AgsRunState,
    pub active_reason: String,
    pub manual_override: Option<String>,
    pub state_entered_at: DateTime<Utc>,
    pub run_started_at: Option<DateTime<Utc>>,
    pub overload_since: Option<DateTime<Utc>>,
    pub last_tick_at: DateTime<Utc>,
    pub fault_reason: Option<String>,
    pub actuation_failures: u32,
    pub interlock_warnings: Vec<String>,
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
            fault_reason: None,
            actuation_failures: 0,
            interlock_warnings: Vec::new(),
            stats,
        }
    }

    pub fn set_interlock_warnings(&mut self, warnings: Vec<String>) {
        self.interlock_warnings = warnings;
    }

    /// Records the outcome of a physical AGS actuation attempt.
    /// Returns `true` ONCE when consecutive failures first reach the alert threshold (`== 3`).
    pub fn record_actuation_result(&mut self, ok: bool, detail: &str, now: DateTime<Utc>) -> bool {
        if ok {
            self.actuation_failures = 0;
            self.fault_reason = None;
            false
        } else {
            self.actuation_failures = self.actuation_failures.saturating_add(1);
            self.fault_reason = Some(detail.to_string());
            if matches!(
                self.state,
                AgsRunState::WarmingUp | AgsRunState::Running | AgsRunState::ExerciseRun
            ) {
                self.manual_override = None;
                self.transition(
                    AgsRunState::CoolingDown,
                    format!("AGS FAULT: {detail} — forcing cool-down"),
                    now,
                );
            }
            self.actuation_failures == 3
        }
    }

    /// Records a permanent configuration refusal (e.g., `InverterDryContact` configured on a
    /// profile with no `generator_dry_contact_enable` register) so it faults clearly once.
    pub fn record_unsupported_mode(&mut self, detail: &str, now: DateTime<Utc>) {
        self.fault_reason = Some(detail.to_string());
        self.manual_override = None;
        if matches!(
            self.state,
            AgsRunState::WarmingUp | AgsRunState::Running | AgsRunState::ExerciseRun
        ) {
            self.transition(
                AgsRunState::CoolingDown,
                format!("AGS UNSUPPORTED: {detail}"),
                now,
            );
        } else {
            self.active_reason = format!("AGS UNSUPPORTED: {detail}");
        }
    }

    pub fn is_quiet_hours(
        now_utc: DateTime<Utc>,
        tz_offset_hours: i32,
        cfg: &GeneratorAgsConfig,
    ) -> bool {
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

    pub fn apply_manual_command(
        &mut self,
        cmd: &str,
        fuel_units: Option<f64>,
        now: DateTime<Utc>,
    ) -> String {
        match cmd {
            "start" => {
                self.manual_override = Some("force_start".into());
                self.transition(
                    AgsRunState::WarmingUp,
                    "Manual generator start requested",
                    now,
                );
                self.run_started_at = Some(now);
                self.stats.total_starts += 1;
                "Manual generator start initiated (warming up).".into()
            }
            "exercise" => {
                self.manual_override = Some("exercise".into());
                self.transition(
                    AgsRunState::ExerciseRun,
                    "Manual scheduled exercise run",
                    now,
                );
                self.run_started_at = Some(now);
                self.stats.total_starts += 1;
                self.stats.last_exercise_utc = Some(now);
                "Generator exercise run started.".into()
            }
            "stop" => {
                self.manual_override = Some("force_stop".into());
                if matches!(
                    self.state,
                    AgsRunState::Running | AgsRunState::ExerciseRun | AgsRunState::WarmingUp
                ) {
                    self.transition(
                        AgsRunState::CoolingDown,
                        "Manual stop — entering cool-down",
                        now,
                    );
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

    pub(super) fn transition(
        &mut self,
        next: AgsRunState,
        reason: impl Into<String>,
        now: DateTime<Utc>,
    ) {
        if self.state != next {
            self.state = next;
            self.state_entered_at = now;
        }
        self.active_reason = reason.into();
    }

    /// Evaluates one AGS control tick (without external fuel/temp sensors).
    pub fn evaluate(
        &mut self,
        cfg: &GeneratorAgsConfig,
        snap: Option<&SiteSnapshot>,
        tz_offset_hours: i32,
        now: DateTime<Utc>,
    ) -> AgsStatus {
        self.evaluate_with_interlocks(cfg, snap, tz_offset_hours, now, None, None)
    }

    /// Evaluates one AGS control tick with hard safety interlocks (`max_run_minutes`,
    /// low fuel cutoff, over-temperature cutoff, and actuation fault) that force
    /// `CoolingDown` EVEN when `force_start` manual override is active.
    pub fn evaluate_with_interlocks(
        &mut self,
        cfg: &GeneratorAgsConfig,
        snap: Option<&SiteSnapshot>,
        tz_offset_hours: i32,
        now: DateTime<Utc>,
        fuel_pct: Option<f64>,
        gen_temp_c: Option<f64>,
    ) -> AgsStatus {
        let dt_secs = (now - self.last_tick_at)
            .num_milliseconds()
            .clamp(0, 60_000) as f64
            / 1000.0;
        self.last_tick_at = now;

        // Phase 4 #24 — telemetry staleness is a hard fail-safe gate: a
        // stale (or absent) snapshot satisfies NO start or stop condition.
        // The poller writes a fresh snapshot every ~2 s; anything older
        // than TELEMETRY_STALE_AFTER (5 s, the GUI convention) means the
        // poller is dead or the bus is down, and the last good SOC /
        // voltage / load numbers must not drive a generator decision.
        // Time-based behaviour is unaffected: warm-up / cool-down /
        // exercise completion and the max-runtime interlock still run on
        // the clock, and fuel / temperature interlocks still run on their
        // own live sensor inputs. An explicit manual start command is
        // also unaffected — it is an operator decision, not a telemetry
        // input satisfying a condition — and it still has to pass the
        // fuel / temperature / max-runtime interlocks below.
        let telemetry_stale = snap.map(|s| s.is_stale_at(now)).unwrap_or(true);
        let stale_age_s = snap.map(|s| s.age_at(now).as_secs_f64());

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
        // Runtime/fuel accrual below must not run on a frozen generator
        // reading either: with stale telemetry the estimate path (rated
        // kW × 0.65) is used, the same as when there is no live gen CT.
        let gen_w = if telemetry_stale { 0.0 } else { gen_w };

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

        // Track sustained overload dwell — never accumulate it on stale
        // telemetry: a frozen load reading must not arm a start later.
        if !telemetry_stale && load_w >= cfg.overload_assist_w {
            if self.overload_since.is_none() {
                self.overload_since = Some(now);
            }
        } else {
            self.overload_since = None;
        }
        let overload_triggered = !telemetry_stale
            && self
                .overload_since
                .map(|t| (now - t).num_seconds() >= cfg.overload_dwell_s as i64)
                .unwrap_or(false);

        let emergency_low = !telemetry_stale && soc <= cfg.emergency_soc_pct && soc > 0.1;
        let low_soc_or_v = !telemetry_stale
            && ((soc <= cfg.start_soc_pct && soc > 0.1)
                || (batt_v > 20.0 && batt_v <= cfg.start_voltage_v));
        let exercise_due = cfg.exercise_enabled
            && !quiet
            && self
                .stats
                .last_exercise_utc
                .map(|last| (now - last).num_days() >= i64::from(cfg.exercise_interval_days))
                .unwrap_or(false);

        let elapsed_in_state_s = (now - self.state_entered_at).num_seconds().max(0) as u64;
        let run_elapsed_min = self
            .run_started_at
            .map(|t| (now - t).num_seconds().max(0) as f64 / 60.0)
            .unwrap_or(0.0);

        // Hard safety interlocks (override EVEN manual `force_start`)
        let fuel_interlock = fuel_pct.filter(|&f| f <= cfg.min_fuel_cutoff_pct);
        let temp_interlock = gen_temp_c.filter(|&t| t >= cfg.max_temp_cutoff_c);
        let max_run_exceeded =
            cfg.max_run_minutes > 0 && run_elapsed_min >= f64::from(cfg.max_run_minutes);

        if matches!(
            self.state,
            AgsRunState::WarmingUp | AgsRunState::Running | AgsRunState::ExerciseRun
        ) {
            if let Some(f) = fuel_interlock {
                self.manual_override = None;
                self.transition(
                    AgsRunState::CoolingDown,
                    format!(
                        "SAFETY INTERLOCK: Fuel level {f:.1}% ≤ {:.0}% cutoff — forcing cool-down",
                        cfg.min_fuel_cutoff_pct
                    ),
                    now,
                );
                return self.status(cfg, snap, tz_offset_hours, now);
            }
            if let Some(t) = temp_interlock {
                self.manual_override = None;
                self.transition(
                    AgsRunState::CoolingDown,
                    format!(
                        "SAFETY INTERLOCK: Temperature {t:.1}°C ≥ {:.0}°C cutoff — forcing cool-down",
                        cfg.max_temp_cutoff_c
                    ),
                    now,
                );
                return self.status(cfg, snap, tz_offset_hours, now);
            }
            if max_run_exceeded {
                self.manual_override = None;
                self.transition(
                    AgsRunState::CoolingDown,
                    format!(
                        "SAFETY INTERLOCK: Max generator runtime ({} min) reached — forcing cool-down",
                        cfg.max_run_minutes
                    ),
                    now,
                );
                return self.status(cfg, snap, tz_offset_hours, now);
            }
        }

        // State machine transitions
        match self.state {
            AgsRunState::WarmingUp => {
                if elapsed_in_state_s >= cfg.warmup_seconds {
                    self.transition(
                        AgsRunState::Running,
                        "Generator warmed up — active bulk charge/assist",
                        now,
                    );
                }
            }
            AgsRunState::CoolingDown => {
                if elapsed_in_state_s >= cfg.cooldown_seconds {
                    self.run_started_at = None;
                    self.transition(
                        AgsRunState::Stopped,
                        "Cool-down complete — generator stopped",
                        now,
                    );
                }
            }
            AgsRunState::ExerciseRun => {
                if elapsed_in_state_s >= u64::from(cfg.exercise_duration_min) * 60 {
                    self.manual_override = None;
                    self.transition(
                        AgsRunState::CoolingDown,
                        "Scheduled exercise complete — cooling down",
                        now,
                    );
                }
            }
            AgsRunState::Running => {
                // Stop decisions need live telemetry too: a stale "battery
                // full" must not stop a generator the house still needs,
                // and a stale "battery low" must not keep it running on a
                // reading that no longer reflects the bank.
                if !telemetry_stale && self.manual_override.as_deref() != Some("force_start") {
                    if soc >= cfg.stop_soc_pct && !overload_triggered {
                        self.transition(
                            AgsRunState::CoolingDown,
                            format!(
                                "Bulk-Only Fuel Saver reached {:.0}% SOC — cooling down",
                                cfg.stop_soc_pct
                            ),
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
                // Fail safe: no start of any kind — low SOC, emergency
                // SOC, sustained overload, or scheduled exercise — on
                // stale or absent telemetry. The generator stays stopped
                // and the reason says why, until live data resumes.
                if telemetry_stale {
                    if cfg.enabled {
                        self.active_reason = match stale_age_s {
                            Some(age) => format!(
                                "Telemetry stale (last update {age:.0}s ago) — AGS start blocked until live data resumes"
                            ),
                            None => "No telemetry yet — AGS start blocked until live data resumes"
                                .to_string(),
                        };
                    }
                    return self.status(cfg, snap, tz_offset_hours, now);
                }
                let start_blocked = fuel_interlock.is_some() || temp_interlock.is_some();
                if cfg.enabled
                    && !start_blocked
                    && self.manual_override.as_deref() != Some("force_stop")
                {
                    if emergency_low {
                        self.run_started_at = Some(now);
                        self.stats.total_starts += 1;
                        self.transition(
                            AgsRunState::WarmingUp,
                            format!(
                                "EMERGENCY SOC ({soc:.1}% ≤ {:.0}%) overriding quiet hours",
                                cfg.emergency_soc_pct
                            ),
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
                                format!(
                                    "Sustained overload ({load_w:.0}W ≥ {:.0}W)",
                                    cfg.overload_assist_w
                                )
                            } else {
                                format!("Low battery trigger (SOC {soc:.1}%, {batt_v:.1}V)")
                            };
                            self.transition(AgsRunState::WarmingUp, why, now);
                        }
                    } else if exercise_due {
                        self.run_started_at = Some(now);
                        self.stats.total_starts += 1;
                        self.stats.last_exercise_utc = Some(now);
                        self.transition(
                            AgsRunState::ExerciseRun,
                            "Scheduled periodic generator exercise",
                            now,
                        );
                    } else if self.state == AgsRunState::QuietHoursDeferred {
                        self.transition(
                            AgsRunState::Stopped,
                            "Standby — battery recovered above threshold",
                            now,
                        );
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
        // A stale snapshot's generator power is a frozen reading, never a
        // live one — report 0 so no consumer treats it as output.
        let telemetry_stale = snap.map(|s| s.is_stale_at(now)).unwrap_or(true);
        let gen_w = if telemetry_stale {
            0.0
        } else {
            snap.map(|s| s.totals.generator_power_w).unwrap_or(0.0)
        };
        let relay_energized = matches!(
            self.state,
            AgsRunState::WarmingUp | AgsRunState::Running | AgsRunState::ExerciseRun
        );

        let current_run_minutes = self
            .run_started_at
            .filter(|_| relay_energized)
            .map(|t| (now - t).num_seconds().max(0) as f64 / 60.0)
            .unwrap_or(0.0);

        let cost_per_kwh_usd = if self.stats.total_kwh_generated > 0.1 {
            (self.stats.total_fuel_consumed * cfg.fuel_price_per_unit)
                / self.stats.total_kwh_generated
        } else {
            (cfg.fuel_rate_full_load_per_hr * cfg.fuel_price_per_unit) / cfg.rated_kw.max(1.0)
        };

        let hours_until_oil_change =
            (cfg.oil_change_interval_hours - self.stats.hours_since_oil_change).max(0.0);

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
            fault_reason: self.fault_reason.clone(),
            actuation_failures: self.actuation_failures,
            interlock_warnings: self.interlock_warnings.clone(),
            telemetry_stale,
            stats: self.stats.clone(),
            updated_at: now,
        }
    }
}
