//! Generator control safety gate & auto-start threshold invariants (PLAN.md §7).
//!
//! Safety rules enforced by construction:
//! 1. `MODBUS_GEN_CONTROL_VERIFIED` is a compile-time constant set to `false`.
//!    It is NOT a runtime setting and CANNOT be toggled from the UI.
//!    Per PLAN.md §7, lifting this lock requires a code change ONLY after:
//!    (a) a live Phase 3 Modbus scan verifies the link,
//!    (b) the generator start/stop register mapping is recorded in the repo, and
//!    (c) that verified mapping is wired into `src/modbus.rs`.
//! 2. Fail-safe re-lock: even if the compile-time lock is lifted in Phase 5, any drop of the
//!    Modbus link or telemetry staleness immediately re-locks Start/Stop controls.
//! 3. Auto-start slider invariants:
//!      - Start SOC: 10..=50% (default 30%)
//!      - Stop SOC:  60..=100% (default 90%)
//!      - Hysteresis gap: `stop_soc - start_soc >= 20`
//!      - Minimum run time: 1..=4 whole hours (default 1; NO 15-min steps, NO max run timer).

/// Compile-time hardware verification lock (PLAN.md §7, §10 Q4).
/// MUST stay `false` until Phase 3 live Modbus scan proves RX-12K generator start/stop registers.
pub const MODBUS_GEN_CONTROL_VERIFIED: bool = false;

pub const START_SOC_MIN: u8 = 10;
pub const START_SOC_MAX: u8 = 50;
pub const STOP_SOC_MIN: u8 = 60;
pub const STOP_SOC_MAX: u8 = 100;
pub const MIN_HYSTERESIS_GAP: u8 = 20;
pub const MIN_RUN_HOURS_MIN: u8 = 1;
pub const MIN_RUN_HOURS_MAX: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorCommand {
    Start,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockReason {
    /// Compile-time lock: Phase 3 live Modbus scan has not verified generator control registers.
    ModbusUnverified,
    /// Fail-safe re-lock: Modbus link dropped or readings went stale (PLAN.md §7).
    LinkLost,
    /// Unlocked (only reachable after Phase 5 lifts `MODBUS_GEN_CONTROL_VERIFIED` + live link).
    Unlocked,
}

impl LockReason {
    pub const fn controls_unlocked(self) -> bool {
        matches!(self, Self::Unlocked)
    }

    /// Always-visible status banner text shown on the Generator screen at every screen size.
    pub const fn status_banner(self) -> &'static str {
        match self {
            Self::ModbusUnverified => "Modbus link not verified — controls locked",
            Self::LinkLost => "Modbus link lost — controls re-locked (fail-safe)",
            Self::Unlocked => "Modbus link verified — manual control armed",
        }
    }
}

/// Evaluate whether manual generator Start/Stop controls may be enabled.
pub const fn evaluate_generator_lock(modbus_link_live: bool, inverter_stale: bool) -> LockReason {
    if !MODBUS_GEN_CONTROL_VERIFIED {
        return LockReason::ModbusUnverified;
    }
    if !modbus_link_live || inverter_stale {
        return LockReason::LinkLost;
    }
    LockReason::Unlocked
}

/// Gate every manual generator command through the compile-time + live-link lock.
pub fn authorize_generator_command(
    cmd: GeneratorCommand,
    modbus_link_live: bool,
    inverter_stale: bool,
) -> Result<GeneratorCommand, LockReason> {
    let lock = evaluate_generator_lock(modbus_link_live, inverter_stale);
    if lock.controls_unlocked() {
        Ok(cmd)
    } else {
        Err(lock)
    }
}

/// Auto-start relay thresholds (PLAN.md §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoStartThresholds {
    /// Battery SOC % at which generator starts (10..=50, default 30).
    pub start_soc_pct: u8,
    /// Battery SOC % at which generator stops (60..=100, default 90).
    pub stop_soc_pct: u8,
    /// Minimum run duration in whole hours (1..=4, default 1).
    pub min_run_hours: u8,
}

impl Default for AutoStartThresholds {
    fn default() -> Self {
        Self {
            start_soc_pct: 30,
            stop_soc_pct: 90,
            min_run_hours: 1,
        }
    }
}

impl AutoStartThresholds {
    /// Update start SOC (10..=50%), pushing stop SOC upward if needed to preserve the 20% gap.
    pub fn set_start_soc(&mut self, value: u8) {
        self.start_soc_pct = value.clamp(START_SOC_MIN, START_SOC_MAX);
        if self.stop_soc_pct < self.start_soc_pct.saturating_add(MIN_HYSTERESIS_GAP) {
            self.stop_soc_pct = (self.start_soc_pct + MIN_HYSTERESIS_GAP).min(STOP_SOC_MAX);
        }
    }

    /// Update stop SOC (60..=100%), pushing start SOC downward if needed to preserve the 20% gap.
    pub fn set_stop_soc(&mut self, value: u8) {
        self.stop_soc_pct = value.clamp(STOP_SOC_MIN, STOP_SOC_MAX);
        if self.stop_soc_pct < self.start_soc_pct.saturating_add(MIN_HYSTERESIS_GAP) {
            self.start_soc_pct = self
                .stop_soc_pct
                .saturating_sub(MIN_HYSTERESIS_GAP)
                .max(START_SOC_MIN);
        }
    }

    /// Update minimum run time (whole hours 1..=4 only — PLAN.md §7).
    pub fn set_min_run_hours(&mut self, hours: u8) {
        self.min_run_hours = hours.clamp(MIN_RUN_HOURS_MIN, MIN_RUN_HOURS_MAX);
    }

    /// Sanitize values loaded from NVS/disk so corrupted storage can never violate bounds.
    pub fn sanitized(mut self) -> Self {
        self.set_start_soc(self.start_soc_pct);
        self.set_stop_soc(self.stop_soc_pct);
        self.set_min_run_hours(self.min_run_hours);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_controls_stay_compile_time_locked() {
        const { assert!(!MODBUS_GEN_CONTROL_VERIFIED); }
        assert_eq!(
            evaluate_generator_lock(true, false),
            LockReason::ModbusUnverified
        );
        assert!(!evaluate_generator_lock(true, false).controls_unlocked());
        assert_eq!(
            authorize_generator_command(GeneratorCommand::Start, true, false),
            Err(LockReason::ModbusUnverified)
        );
        assert_eq!(
            authorize_generator_command(GeneratorCommand::Stop, true, false),
            Err(LockReason::ModbusUnverified)
        );
    }

    #[test]
    fn auto_start_sliders_enforce_bounds_and_20_pct_gap() {
        let mut t = AutoStartThresholds::default();
        assert_eq!((t.start_soc_pct, t.stop_soc_pct, t.min_run_hours), (30, 90, 1));

        // Pushing start to 50 with stop at 60 forces stop up to 70
        t.set_stop_soc(60);
        t.set_start_soc(50);
        assert_eq!(t.start_soc_pct, 50);
        assert_eq!(t.stop_soc_pct, 70);

        // Pulling stop back to 60 pushes start down to 40
        t.set_stop_soc(60);
        assert_eq!(t.start_soc_pct, 40);
        assert_eq!(t.stop_soc_pct, 60);

        // Clamping out-of-range inputs
        t.set_start_soc(0);
        assert_eq!(t.start_soc_pct, 10);
        t.set_stop_soc(150);
        assert_eq!(t.stop_soc_pct, 100);
        t.set_min_run_hours(0);
        assert_eq!(t.min_run_hours, 1);
        t.set_min_run_hours(12);
        assert_eq!(t.min_run_hours, 4);
    }
}
