use chrono::{DateTime, Duration, Timelike, Utc};
use opensolar_core::{AgsRelayMode, GeneratorAgsConfig, SiteSnapshot};
use serde::{Deserialize, Serialize};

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
    pub fault_reason: Option<String>,
    pub actuation_failures: u32,
    #[serde(default)]
    pub interlock_warnings: Vec<String>,
    /// True when the telemetry the AGS decision was based on is stale
    /// (older than [`TELEMETRY_STALE_AFTER`](opensolar_core::TELEMETRY_STALE_AFTER)
    /// or absent entirely). A stale input never satisfies a start
    /// condition — see `evaluate_with_interlocks`.
    #[serde(default)]
    pub telemetry_stale: bool,
    pub stats: AgsPersistedStats,
    pub updated_at: DateTime<Utc>,
}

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

    fn transition(&mut self, next: AgsRunState, reason: impl Into<String>, now: DateTime<Utc>) {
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

/// Optional local Shelly relay actuation for physical AGS dry-contact start/stop.
pub async fn dispatch_shelly_relay(endpoint: &str, turn_on: bool) -> bool {
    let base = endpoint.trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return false;
    }
    let client = crate::shared_http_client();
    let on_str = if turn_on { "true" } else { "false" };
    let url = format!("{base}/rpc/Switch.Set?id=0&on={on_str}");
    client
        .get(&url)
        .timeout(crate::LAN_TIMEOUT)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

/// Persistent `gpioset` holder children, one per pin (Phase 1.2,
/// audit 2.1). libgpiod v2 `gpioset` holds the line only while the
/// process lives (and blocks forever if waited on); v1 exits at
/// once and the line is released. The old `.status()` call therefore
/// either hung the caller or dropped the energized state. Now the
/// holder stays alive driving the commanded level until the next
/// dispatch for that pin replaces it. Bench-unverified on real Pi
/// hardware; GPIO writes remain default-off behind config/policy.
fn gpio_holders() -> &'static std::sync::Mutex<std::collections::HashMap<u16, std::process::Child>>
{
    static HOLDERS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<u16, std::process::Child>>,
    > = std::sync::OnceLock::new();
    HOLDERS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Actuates a Raspberry Pi GPIO pin via libgpiod (`gpioset`, held by
/// a persistent child) or legacy sysfs GPIO. Synchronous: callers in
/// async contexts must use [`dispatch_gpio_pin_async`].
pub fn dispatch_gpio_pin(pin_str: &str, energized: bool) -> bool {
    let Ok(pin) = pin_str.trim().parse::<u16>() else {
        return false;
    };
    let val = if energized { "1" } else { "0" };
    {
        let mut holders = gpio_holders().lock().unwrap();
        if let Some(mut prev) = holders.remove(&pin) {
            let _ = prev.kill();
            let _ = prev.wait();
        }
        match std::process::Command::new("gpioset")
            .args(["gpiochip0", &format!("{pin}={val}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // Give gpioset a moment to fail fast (bad chip/pin,
                // permission) vs settle into holding the line (v2)
                // or exit cleanly after setting it (v1).
                std::thread::sleep(std::time::Duration::from_millis(50));
                match child.try_wait() {
                    Ok(None) => {
                        holders.insert(pin, child);
                        return true;
                    }
                    Ok(Some(st)) if st.success() => return true,
                    _ => {}
                }
            }
            Err(_) => {}
        }
    }
    let sysfs = format!("/sys/class/gpio/gpio{pin}/value");
    if std::path::Path::new(&sysfs).exists() {
        return std::fs::write(&sysfs, format!("{val}\n")).is_ok();
    }
    false
}

/// Phase 1.2: GPIO dispatch off the async worker.
pub async fn dispatch_gpio_pin_async(pin: String, energized: bool) -> bool {
    tokio::task::spawn_blocking(move || dispatch_gpio_pin(&pin, energized))
        .await
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use opensolar_core::{BatteryBankMetrics, SystemMetrics, TotalsMetrics};

    fn mock_snap(soc: f64, voltage: f64, load_w: f64, ts: DateTime<Utc>) -> SiteSnapshot {
        SiteSnapshot {
            timestamp: ts,
            stale: false,
            age_seconds: 0.0,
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
        let st1 = ags.evaluate(&cfg, Some(&mock_snap(18.0, 51.0, 900.0, night)), 0, night);
        assert_eq!(st1.state, AgsRunState::QuietHoursDeferred);
        assert!(!st1.relay_energized);

        // Critical Emergency SOC (11%) overrides quiet hours -> WarmingUp
        let st2 = ags.evaluate(
            &cfg,
            Some(&mock_snap(11.0, 49.5, 900.0, night + Duration::seconds(10))),
            0,
            night + Duration::seconds(10),
        );
        assert_eq!(st2.state, AgsRunState::WarmingUp);
        assert!(st2.relay_energized);

        // After 35s warm-up -> Running
        let st3 = ags.evaluate(
            &cfg,
            Some(&mock_snap(35.0, 52.8, 900.0, night + Duration::seconds(45))),
            0,
            night + Duration::seconds(45),
        );
        assert_eq!(st3.state, AgsRunState::Running);

        // Daytime Bulk-Only Fuel Saver reached (86% >= 85%) -> CoolingDown
        let morning = Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap();
        let st4 = ags.evaluate(
            &cfg,
            Some(&mock_snap(86.0, 54.4, 900.0, morning)),
            0,
            morning,
        );
        assert_eq!(st4.state, AgsRunState::CoolingDown);

        // After cool-down -> Stopped
        let st5 = ags.evaluate(
            &cfg,
            Some(&mock_snap(
                86.0,
                54.0,
                900.0,
                morning + Duration::seconds(65),
            )),
            0,
            morning + Duration::seconds(65),
        );
        assert_eq!(st5.state, AgsRunState::Stopped);
        assert!(!st5.relay_energized);
    }

    #[test]
    fn ags_never_starts_on_stale_telemetry() {
        // Phase 4 #24: a dead poller leaves a frozen low-SOC snapshot
        // behind. That frozen reading must NEVER satisfy a start
        // condition — not low SOC, not emergency SOC, not overload.
        let mut cfg = GeneratorAgsConfig::default();
        cfg.enabled = true;
        cfg.start_soc_pct = 20.0;
        cfg.stop_soc_pct = 85.0;
        cfg.emergency_soc_pct = 12.0;
        cfg.quiet_hours_start = 22;
        cfg.quiet_hours_end = 7;
        cfg.warmup_seconds = 30;
        cfg.cooldown_seconds = 60;

        let t0 = Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap();
        let mut ags = AgsController::new(AgsPersistedStats::default());

        // 1. Stale emergency-low SOC (10%) — the strongest start trigger — stays stopped.
        let stale_low = mock_snap(10.0, 48.0, 900.0, t0 - Duration::seconds(30));
        let st1 = ags.evaluate(&cfg, Some(&stale_low), 0, t0);
        assert_eq!(st1.state, AgsRunState::Stopped);
        assert!(!st1.relay_energized);
        assert!(st1.telemetry_stale);
        assert!(st1.active_reason.contains("Telemetry stale"));
        assert_eq!(
            ags.stats.total_starts, 0,
            "stale input must not count a start"
        );

        // 2. No snapshot at all is equally stale — same fail-safe.
        let st2 = ags.evaluate(&cfg, None, 0, t0 + Duration::seconds(5));
        assert_eq!(st2.state, AgsRunState::Stopped);
        assert!(!st2.relay_energized);
        assert!(st2.telemetry_stale);
        assert!(st2.active_reason.contains("No telemetry yet"));

        // 3. Fresh emergency-low SOC starts normally (control case).
        let fresh_low = mock_snap(10.0, 48.0, 900.0, t0 + Duration::seconds(10));
        let st3 = ags.evaluate(&cfg, Some(&fresh_low), 0, t0 + Duration::seconds(10));
        assert_eq!(st3.state, AgsRunState::WarmingUp);
        assert!(st3.relay_energized);
        assert!(!st3.telemetry_stale);
    }

    #[test]
    fn ags_stale_telemetry_blocks_stop_decisions_and_exercise() {
        let mut cfg = GeneratorAgsConfig::default();
        cfg.enabled = true;
        cfg.start_soc_pct = 20.0;
        cfg.stop_soc_pct = 85.0;
        cfg.emergency_soc_pct = 12.0;
        cfg.exercise_enabled = true;
        cfg.exercise_interval_days = 7;
        cfg.warmup_seconds = 10;
        cfg.cooldown_seconds = 30;

        let t0 = Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap();

        // 1. Stale telemetry never starts a scheduled exercise either.
        let mut ags = AgsController::new(AgsPersistedStats::default());
        ags.stats.last_exercise_utc = Some(t0 - Duration::days(10));
        let stale_ok = mock_snap(60.0, 52.5, 500.0, t0 - Duration::seconds(30));
        let st = ags.evaluate(&cfg, Some(&stale_ok), 0, t0);
        assert_eq!(st.state, AgsRunState::Stopped);
        assert!(!st.relay_energized);

        // 2. A running generator does NOT stop on a stale "battery full"
        // reading: the stop condition needs live telemetry.
        let mut ags2 = AgsController::new(AgsPersistedStats::default());
        ags2.apply_manual_command("start", None, t0);
        let fresh = mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(15));
        let st_run = ags2.evaluate(&cfg, Some(&fresh), 0, t0 + Duration::seconds(15));
        assert_eq!(st_run.state, AgsRunState::Running);
        assert_eq!(st_run.estimated_gen_power_w, 0.0);

        let stale_full = mock_snap(96.0, 54.4, 1000.0, t0 + Duration::seconds(15));
        let st_stale = ags2.evaluate(&cfg, Some(&stale_full), 0, t0 + Duration::seconds(45));
        assert_eq!(
            st_stale.state,
            AgsRunState::Running,
            "stale SOC 96% must not satisfy the bulk-only stop"
        );
        assert!(st_stale.telemetry_stale);
        assert_eq!(
            st_stale.estimated_gen_power_w, 0.0,
            "stale gen power is never reported"
        );

        // 3. …but the time-based max-runtime interlock still fires on stale
        // telemetry: it runs on the clock, not on the frozen snapshot.
        cfg.max_run_minutes = 1;
        let st_max = ags2.evaluate(&cfg, Some(&stale_full), 0, t0 + Duration::seconds(90));
        assert_eq!(st_max.state, AgsRunState::CoolingDown);
    }

    #[test]
    fn ags_safety_interlocks_override_force_start_and_track_actuation_faults() {
        let mut cfg = GeneratorAgsConfig::default();
        cfg.enabled = true;
        cfg.max_run_minutes = 60;
        cfg.min_fuel_cutoff_pct = 10.0;
        cfg.max_temp_cutoff_c = 90.0;
        cfg.warmup_seconds = 10;
        cfg.cooldown_seconds = 30;

        let t0 = Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap();

        // 1. max_run_minutes forces CoolingDown even under force_start
        let mut ags1 = AgsController::new(AgsPersistedStats::default());
        ags1.apply_manual_command("start", None, t0);
        let st_run = ags1.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::seconds(20),
            Some(80.0),
            Some(55.0),
        );
        assert_eq!(st_run.state, AgsRunState::Running);
        assert_eq!(st_run.manual_override.as_deref(), Some("force_start"));

        let st_max = ags1.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::minutes(61),
            Some(80.0),
            Some(55.0),
        );
        assert_eq!(st_max.state, AgsRunState::CoolingDown);
        assert!(st_max.manual_override.is_none());
        assert!(st_max.active_reason.contains("Max generator runtime"));

        // 2. Low fuel interlock forces CoolingDown even under force_start
        let mut ags2 = AgsController::new(AgsPersistedStats::default());
        ags2.apply_manual_command("start", None, t0);
        let _ = ags2.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::seconds(20),
            Some(80.0),
            Some(55.0),
        );
        let st_fuel = ags2.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::minutes(5),
            Some(8.0),
            Some(55.0),
        );
        assert_eq!(st_fuel.state, AgsRunState::CoolingDown);
        assert!(st_fuel.manual_override.is_none());
        assert!(st_fuel.active_reason.contains("Fuel level"));

        // 3. Over-temperature interlock forces CoolingDown even under force_start
        let mut ags3 = AgsController::new(AgsPersistedStats::default());
        ags3.apply_manual_command("start", None, t0);
        let _ = ags3.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::seconds(20),
            Some(80.0),
            Some(55.0),
        );
        let st_temp = ags3.evaluate_with_interlocks(
            &cfg,
            Some(&mock_snap(50.0, 52.0, 1000.0, t0 + Duration::seconds(20))),
            0,
            t0 + Duration::minutes(5),
            Some(80.0),
            Some(95.0),
        );
        assert_eq!(st_temp.state, AgsRunState::CoolingDown);
        assert!(st_temp.manual_override.is_none());
        assert!(st_temp.active_reason.contains("Temperature"));

        // 4. Failed actuation records fault, forces CoolingDown, and triggers alert at 3 failures
        let mut ags4 = AgsController::new(AgsPersistedStats::default());
        ags4.apply_manual_command("start", None, t0);
        assert!(!ags4.record_actuation_result(
            false,
            "Modbus write rejected",
            t0 + Duration::seconds(5)
        ));
        assert_eq!(ags4.state, AgsRunState::CoolingDown);
        assert_eq!(ags4.actuation_failures, 1);
        assert!(ags4
            .fault_reason
            .as_deref()
            .unwrap()
            .contains("Modbus write rejected"));
        assert!(!ags4.record_actuation_result(
            false,
            "Modbus write rejected",
            t0 + Duration::seconds(10)
        ));
        assert!(ags4.record_actuation_result(
            false,
            "Modbus write rejected",
            t0 + Duration::seconds(15)
        ));
        assert_eq!(ags4.actuation_failures, 3);
        // Recovery clears fault and counter
        assert!(!ags4.record_actuation_result(true, "ok", t0 + Duration::seconds(20)));
        assert_eq!(ags4.actuation_failures, 0);
        assert!(ags4.fault_reason.is_none());
    }
}
