#[allow(unused_imports)]
use super::*;

/// Server-side enforcement of the bounds the Settings UI already
/// declares on its number inputs (`min`/`max` in
/// `web/src/lib/components/Settings.svelte`). HTML bounds alone do
/// not stop a typed or API-submitted out-of-range value, so the
/// daemon rejects them here instead of persisting them.
///
/// Source of each bound, honestly graded:
/// - Protocol/physical limits: TCP port 1-65535, Modbus unit id
///   1-247, timezone offset -12..=+14, percentages 0-100, quiet
///   hours 0-23, Meshtastic channel 0-255, Pi GPIO pin 0-27.
/// - Existing daemon clamps (poll interval, storage flush, daily
///   write cap, OTA watchdog) are NOT repeated here: those four
///   keep their long-standing clamp-instead-of-reject behaviour in
///   `validate_and_clamp_config`.
/// - Every remaining bound is the pre-existing Settings input
///   bound, enforced as-is. Those caps are UI sanity limits, not
///   manual-derived hardware limits, and no new limit is invented
///   here; tightening any of them to a manual value is a separate
///   change. Register/hardware values remain manual-derived and
///   unverified until a live hardware scan.
pub fn validate_settings_bounds(cfg: &AppConfig) -> Result<(), String> {
    fn check(name: &str, value: f64, min: f64, max: f64) -> Result<(), String> {
        if !value.is_finite() || value < min || value > max {
            return Err(format!(
                "Setting '{name}' value {value} is out of range ({min}..={max})"
            ));
        }
        Ok(())
    }

    check("tz_offset_hours", cfg.tz_offset_hours as f64, -12.0, 14.0)?;
    check("mqtt.port", cfg.mqtt.port as f64, 1.0, 65535.0)?;
    for dev in &cfg.devices {
        match &dev.transport {
            TransportConfig::ModbusTcp { port, unit_id, .. }
            | TransportConfig::RtuOverTcp { port, unit_id, .. } => {
                check("device.transport.port", *port as f64, 1.0, 65535.0)?;
                check("device.transport.unit_id", *unit_id as f64, 1.0, 247.0)?;
            }
            TransportConfig::ModbusRtu {
                baud_rate, unit_id, ..
            }
            | TransportConfig::PassiveRs485 {
                baud_rate, unit_id, ..
            } => {
                check(
                    "device.transport.baud_rate",
                    *baud_rate as f64,
                    300.0,
                    921600.0,
                )?;
                check("device.transport.unit_id", *unit_id as f64, 1.0, 247.0)?;
            }
        }
    }
    validate_offgrid_bounds(&cfg.offgrid)
}
/// Off-grid half of [`validate_settings_bounds`], split out so the
/// dedicated `PUT /api/v1/offgrid/config` endpoint enforces the
/// same bounds as the full-config endpoint.
pub fn validate_offgrid_bounds(o: &OffGridConfig) -> Result<(), String> {
    fn check(name: &str, value: f64, min: f64, max: f64) -> Result<(), String> {
        if !value.is_finite() || value < min || value > max {
            return Err(format!(
                "Setting '{name}' value {value} is out of range ({min}..={max})"
            ));
        }
        Ok(())
    }

    let h = &o.homestead;
    check(
        "offgrid.homestead.cistern_capacity_gallons",
        h.cistern_capacity_gallons,
        0.0,
        100000.0,
    )?;
    check(
        "offgrid.homestead.cistern_stop_pump_pct",
        h.cistern_stop_pump_pct,
        0.0,
        100.0,
    )?;
    check(
        "offgrid.homestead.cistern_low_alert_pct",
        h.cistern_low_alert_pct,
        0.0,
        100.0,
    )?;
    check(
        "offgrid.homestead.fuel_tank_capacity_units",
        h.fuel_tank_capacity_units,
        0.0,
        100000.0,
    )?;
    check(
        "offgrid.homestead.fuel_tank_low_alert_pct",
        h.fuel_tank_low_alert_pct,
        0.0,
        100.0,
    )?;

    let g = &o.hardware_guard;
    check(
        "offgrid.hardware_guard.watchdog_timeout_seconds",
        g.watchdog_timeout_seconds as f64,
        5.0,
        120.0,
    )?;
    check(
        "offgrid.hardware_guard.critical_shutdown_voltage_v",
        g.critical_shutdown_voltage_v,
        0.0,
        100.0,
    )?;
    check(
        "offgrid.hardware_guard.shutdown_dwell_seconds",
        g.shutdown_dwell_seconds as f64,
        0.0,
        3600.0,
    )?;

    check(
        "offgrid.battery_bank_capacity_kwh",
        o.battery_bank_capacity_kwh,
        0.0,
        10000.0,
    )?;
    check(
        "offgrid.autonomy_reserve_soc_pct",
        o.autonomy_reserve_soc_pct,
        0.0,
        100.0,
    )?;

    let b = &o.can_bms;
    check(
        "offgrid.can_bms.target_charge_voltage_v",
        b.target_charge_voltage_v,
        40.0,
        60.0,
    )?;
    check(
        "offgrid.can_bms.max_charge_current_a",
        b.max_charge_current_a,
        0.0,
        400.0,
    )?;
    check(
        "offgrid.can_bms.max_discharge_current_a",
        b.max_discharge_current_a,
        0.0,
        400.0,
    )?;
    check(
        "offgrid.can_bms.cell_taper_start_mv",
        b.cell_taper_start_mv as f64,
        2500.0,
        3650.0,
    )?;
    check(
        "offgrid.can_bms.cell_hard_cutoff_mv",
        b.cell_hard_cutoff_mv as f64,
        2500.0,
        3650.0,
    )?;
    check(
        "offgrid.can_bms.cold_charge_cutoff_c",
        b.cold_charge_cutoff_c,
        -40.0,
        60.0,
    )?;
    check("offgrid.can_bms.heater_on_c", b.heater_on_c, -40.0, 60.0)?;
    check("offgrid.can_bms.heater_off_c", b.heater_off_c, -40.0, 60.0)?;
    if b.cell_taper_start_mv >= b.cell_hard_cutoff_mv {
        return Err("offgrid.can_bms.cell_taper_start_mv must be < cell_hard_cutoff_mv".into());
    }
    if b.heater_on_c >= b.heater_off_c {
        return Err("offgrid.can_bms.heater_on_c must be < heater_off_c".into());
    }

    check(
        "offgrid.shunt.parallel_divergence_alert_pct",
        o.shunt.parallel_divergence_alert_pct,
        0.0,
        100.0,
    )?;

    let a = &o.ags;
    check("offgrid.ags.start_soc_pct", a.start_soc_pct, 0.0, 100.0)?;
    check("offgrid.ags.stop_soc_pct", a.stop_soc_pct, 0.0, 100.0)?;
    check(
        "offgrid.ags.emergency_soc_pct",
        a.emergency_soc_pct,
        0.0,
        100.0,
    )?;
    check("offgrid.ags.start_voltage_v", a.start_voltage_v, 0.0, 100.0)?;
    check(
        "offgrid.ags.overload_assist_w",
        a.overload_assist_w,
        0.0,
        100000.0,
    )?;
    check(
        "offgrid.ags.overload_dwell_s",
        a.overload_dwell_s as f64,
        0.0,
        3600.0,
    )?;
    check(
        "offgrid.ags.quiet_hours_start",
        a.quiet_hours_start as f64,
        0.0,
        23.0,
    )?;
    check(
        "offgrid.ags.quiet_hours_end",
        a.quiet_hours_end as f64,
        0.0,
        23.0,
    )?;
    check(
        "offgrid.ags.warmup_seconds",
        a.warmup_seconds as f64,
        0.0,
        3600.0,
    )?;
    check(
        "offgrid.ags.cooldown_seconds",
        a.cooldown_seconds as f64,
        0.0,
        3600.0,
    )?;
    check(
        "offgrid.ags.exercise_interval_days",
        a.exercise_interval_days as f64,
        1.0,
        365.0,
    )?;
    check(
        "offgrid.ags.exercise_duration_min",
        a.exercise_duration_min as f64,
        1.0,
        1440.0,
    )?;
    check("offgrid.ags.rated_kw", a.rated_kw, 0.0, 500.0)?;
    check(
        "offgrid.ags.fuel_rate_full_load_per_hr",
        a.fuel_rate_full_load_per_hr,
        0.0,
        1000.0,
    )?;
    check(
        "offgrid.ags.fuel_price_per_unit",
        a.fuel_price_per_unit,
        0.0,
        1000.0,
    )?;
    check(
        "offgrid.ags.oil_change_interval_hours",
        a.oil_change_interval_hours,
        0.0,
        100000.0,
    )?;
    check(
        "offgrid.ags.max_run_minutes",
        a.max_run_minutes as f64,
        30.0,
        10080.0,
    )?;
    check(
        "offgrid.ags.min_fuel_cutoff_pct",
        a.min_fuel_cutoff_pct,
        0.0,
        100.0,
    )?;
    check(
        "offgrid.ags.max_temp_cutoff_c",
        a.max_temp_cutoff_c,
        -40.0,
        200.0,
    )?;

    let ls = &o.load_shedding;
    check(
        "offgrid.load_shedding.split_phase_max_imbalance_w",
        ls.split_phase_max_imbalance_w,
        0.0,
        100000.0,
    )?;
    check(
        "offgrid.load_shedding.leg_overload_w",
        ls.leg_overload_w,
        0.0,
        100000.0,
    )?;
    for tier in &ls.tiers {
        check(
            "offgrid.load_shedding.tiers.priority",
            tier.priority as f64,
            1.0,
            99.0,
        )?;
        check(
            "offgrid.load_shedding.tiers.shed_below_soc_pct",
            tier.shed_below_soc_pct,
            0.0,
            100.0,
        )?;
        check(
            "offgrid.load_shedding.tiers.restore_above_soc_pct",
            tier.restore_above_soc_pct,
            0.0,
            100.0,
        )?;
        check(
            "offgrid.load_shedding.tiers.min_dwell_seconds",
            tier.min_dwell_seconds as f64,
            0.0,
            86400.0,
        )?;
        check(
            "offgrid.load_shedding.tiers.estimated_watts",
            tier.estimated_watts,
            0.0,
            100000.0,
        )?;
    }
    for dump in &ls.dump_loads {
        check(
            "offgrid.load_shedding.dump_loads.enable_above_soc_pct",
            dump.enable_above_soc_pct,
            0.0,
            100.0,
        )?;
        check(
            "offgrid.load_shedding.dump_loads.disable_below_soc_pct",
            dump.disable_below_soc_pct,
            0.0,
            100.0,
        )?;
        check(
            "offgrid.load_shedding.dump_loads.min_surplus_w",
            dump.min_surplus_w,
            0.0,
            100000.0,
        )?;
        check(
            "offgrid.load_shedding.dump_loads.min_dwell_seconds",
            dump.min_dwell_seconds as f64,
            0.0,
            86400.0,
        )?;
        check(
            "offgrid.load_shedding.dump_loads.estimated_watts",
            dump.estimated_watts,
            0.0,
            100000.0,
        )?;
    }

    check(
        "offgrid.local_alerts.meshtastic_channel",
        o.local_alerts.meshtastic_channel as f64,
        0.0,
        255.0,
    )?;
    check(
        "offgrid.local_alerts.cabin_beacon_gpio_pin",
        o.local_alerts.cabin_beacon_gpio_pin as f64,
        0.0,
        27.0,
    )?;

    check(
        "offgrid.backup.keep_last",
        o.backup.keep_last as f64,
        1.0,
        1000.0,
    )?;
    check(
        "offgrid.backup.interval_hours",
        o.backup.interval_hours as f64,
        1.0,
        8760.0,
    )?;
    Ok(())
}
