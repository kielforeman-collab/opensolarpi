//! Generator control safety gate (PLAN.md §7).
//!
//! The generator Start/Stop controls stay locked until a live Phase 3
//! Modbus scan has verified the generator start/stop registers AND the
//! verified mapping is recorded in the repo and wired into the firmware.
//! The lock is a compile-time constant on purpose: it cannot be toggled
//! from the UI, from settings, or by any runtime input — lifting it takes
//! a code change after the scan.
//!
//! Fail-safe re-lock: even after the compile-time lock is lifted, any drop
//! of the Modbus link or any staleness in the inverter readings re-locks
//! the controls immediately. The UI always shows the current lock reason
//! as a banner, at every screen size.

/// Compile-time hardware verification lock (PLAN.md §7, §10 Q4).
/// MUST stay `false` until the Phase 3 live Modbus scan proves the
/// RX-12K generator start/stop registers.
pub const GEN_CONTROL_VERIFIED: bool = false;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenCommand {
    Start,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenLockReason {
    /// Compile-time lock: Phase 3 scan has not verified the registers.
    ModbusUnverified,
    /// Fail-safe re-lock: Modbus link dropped or readings went stale.
    LinkLost,
    /// Unlocked (only after the compile-time lock is lifted AND live link).
    Unlocked,
}

impl GenLockReason {
    pub const fn controls_unlocked(self) -> bool {
        matches!(self, Self::Unlocked)
    }

    /// Always-visible banner text for the Generator screen.
    pub const fn banner(self) -> &'static str {
        match self {
            Self::ModbusUnverified => "Modbus link not verified — controls locked",
            Self::LinkLost => "Modbus link lost — controls re-locked (fail-safe)",
            Self::Unlocked => "Modbus link verified — manual control armed",
        }
    }
}

/// Evaluate whether manual generator Start/Stop controls may be enabled.
pub const fn evaluate_gen_lock(link_live: bool, inverter_stale: bool) -> GenLockReason {
    if !GEN_CONTROL_VERIFIED {
        return GenLockReason::ModbusUnverified;
    }
    if !link_live || inverter_stale {
        return GenLockReason::LinkLost;
    }
    GenLockReason::Unlocked
}

/// Gate every manual generator command through the compile-time + live-link lock.
pub fn authorize_gen_command(
    cmd: GenCommand,
    link_live: bool,
    inverter_stale: bool,
) -> Result<GenCommand, GenLockReason> {
    let lock = evaluate_gen_lock(link_live, inverter_stale);
    if lock.controls_unlocked() {
        Ok(cmd)
    } else {
        Err(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_controls_stay_compile_time_locked() {
        // The lock is a constant, not a setting: this fails to compile
        // the moment anyone flips it without also updating this test.
        const {
            assert!(!GEN_CONTROL_VERIFIED);
        }
        assert_eq!(
            evaluate_gen_lock(true, false),
            GenLockReason::ModbusUnverified
        );
        assert!(!evaluate_gen_lock(true, false).controls_unlocked());
        assert_eq!(
            authorize_gen_command(GenCommand::Start, true, false),
            Err(GenLockReason::ModbusUnverified)
        );
        assert_eq!(
            authorize_gen_command(GenCommand::Stop, true, false),
            Err(GenLockReason::ModbusUnverified)
        );
        // Even a dead link reports the compile-time reason first.
        assert_eq!(
            authorize_gen_command(GenCommand::Start, false, true),
            Err(GenLockReason::ModbusUnverified)
        );
    }

    #[test]
    fn lock_banner_is_always_a_sentence() {
        // The banner is shown on the Generator screen at every size; it
        // must never be empty for any lock state.
        for reason in [
            GenLockReason::ModbusUnverified,
            GenLockReason::LinkLost,
            GenLockReason::Unlocked,
        ] {
            assert!(!reason.banner().is_empty());
        }
        assert_eq!(
            GenLockReason::ModbusUnverified.banner(),
            "Modbus link not verified — controls locked"
        );
    }
}
