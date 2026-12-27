// Test setup mutates a Default config field by field for readability.
#![allow(clippy::field_reassign_with_default)]

#[allow(unused_imports)]
use super::*;

pub(super) fn mock_snap(soc: f64, voltage: f64, load_w: f64, ts: DateTime<Utc>) -> SiteSnapshot {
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
pub(super) fn ags_enforces_quiet_hours_emergency_override_and_bulk_only_stop() {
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
pub(super) fn ags_never_starts_on_stale_telemetry() {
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
pub(super) fn ags_stale_telemetry_blocks_stop_decisions_and_exercise() {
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
pub(super) fn ags_safety_interlocks_override_force_start_and_track_actuation_faults() {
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
