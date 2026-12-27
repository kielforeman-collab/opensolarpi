// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
export interface OffGridConfig {
  ags: {
    enabled: boolean;
    relay_mode: 'inverter_dry_contact' | 'gpio_pin' | 'shelly_relay' | 'dry_run';
    relay_target: string;
    start_soc_pct: number;
    stop_soc_pct: number;
    emergency_soc_pct: number;
    start_voltage_v: number;
    overload_assist_w: number;
    overload_dwell_s: number;
    quiet_hours_start: number;
    quiet_hours_end: number;
    warmup_seconds: number;
    cooldown_seconds: number;
    exercise_enabled: boolean;
    exercise_interval_days: number;
    exercise_duration_min: number;
    rated_kw: number;
    fuel_rate_full_load_per_hr: number;
    fuel_price_per_unit: number;
    fuel_unit: string;
    oil_change_interval_hours: number;
    max_run_minutes: number;
    min_fuel_cutoff_pct: number;
    max_temp_cutoff_c: number;
  };
  can_bms: {
    enabled: boolean;
    interface: string;
    protocol: 'pylontech_can' | 'luxpower_can';
    target_charge_voltage_v: number;
    max_charge_current_a: number;
    max_discharge_current_a: number;
    cell_taper_start_mv: number;
    cell_hard_cutoff_mv: number;
    cold_charge_cutoff_c: number;
    heater_on_c: number;
    heater_off_c: number;
    heater_relay_endpoint: string | null;
  };
  load_shedding: {
    enabled: boolean;
    split_phase_max_imbalance_w: number;
    leg_overload_w: number;
    tiers: Array<{
      id: string;
      name: string;
      priority: number;
      shed_below_soc_pct: number;
      restore_above_soc_pct: number;
      min_dwell_seconds: number;
      relay_kind: string;
      endpoint: string;
      estimated_watts: number;
    }>;
    dump_loads: Array<{
      id: string;
      name: string;
      enable_above_soc_pct: number;
      disable_below_soc_pct: number;
      min_surplus_w: number;
      min_dwell_seconds: number;
      relay_kind: string;
      endpoint: string;
      estimated_watts: number;
    }>;
  };
  backup: {
    enabled: boolean;
    target_dir: string | null;
    keep_last: number;
    interval_hours: number;
  };
  shunt: {
    enabled: boolean;
    vedirect_port: string;
    external_mppt_vedirect_port: string | null;
    parallel_divergence_alert_pct: number;
  };
  homestead: {
    enabled: boolean;
    cistern_endpoint: string | null;
    cistern_capacity_gallons: number;
    cistern_stop_pump_pct: number;
    cistern_low_alert_pct: number;
    fuel_tank_endpoint: string | null;
    fuel_tank_type: string;
    fuel_tank_capacity_units: number;
    fuel_tank_low_alert_pct: number;
    battery_room_w1_path: string | null;
    barometer_endpoint: string | null;
  };
  local_alerts: {
    meshtastic_enabled: boolean;
    meshtastic_endpoint: string;
    meshtastic_channel: number;
    sms_modem_enabled: boolean;
    sms_modem_port: string;
    sms_recipient_e164: string | null;
    cabin_beacon_enabled: boolean;
    cabin_beacon_gpio_pin: number;
  };
  hardware_guard: {
    socketcan_tx_enabled: boolean;
    watchdog_enabled: boolean;
    watchdog_timeout_seconds: number;
    low_voltage_shutdown_enabled: boolean;
    critical_shutdown_voltage_v: number;
    shutdown_dwell_seconds: number;
  };
  autonomy_reserve_soc_pct: number;
  battery_bank_capacity_kwh: number;
}

export interface OffGridDashboardResponse {
  config: OffGridConfig;
  ags: {
    enabled: boolean;
    state: string;
    relay_energized: boolean;
    relay_mode: string;
    active_reason: string;
    /** Phase 4 #24 — true when the telemetry the AGS decision was based
     *  on is stale/absent; a stale input never satisfies a start condition. */
    telemetry_stale?: boolean;
    quiet_hours_active: boolean;
    manual_override: string | null;
    current_run_minutes: number;
    estimated_gen_power_w: number;
    cost_per_kwh_usd: number;
    hours_until_oil_change: number;
    oil_change_due: boolean;
    stats: {
      total_runtime_hours: number;
      hours_since_oil_change: number;
      total_fuel_consumed: number;
      total_kwh_generated: number;
      total_starts: number;
      last_exercise_utc: string | null;
      last_oil_change_utc: string | null;
    };
  };
  can_bms: {
    enabled: boolean;
    interface: string;
    socketcan_present: boolean;
    protocol: string;
    aggregated_packs: number;
    charge_voltage_limit_v: number;
    charge_current_limit_a: number;
    discharge_current_limit_a: number;
    pack_soc_pct: number;
    pack_soh_pct: number;
    min_cell_mv: number;
    max_cell_mv: number;
    cell_delta_mv: number;
    min_temp_c: number;
    max_temp_c: number;
    charge_blocked_cold: boolean;
    cell_taper_active: boolean;
    heater_pad_active: boolean;
    derate_reason: string;
    frames: Array<{
      can_id_hex: string;
      label: string;
      payload_hex: string;
    }>;
  };
  loads: {
    enabled: boolean;
    split_phase: {
      load_l1_w: number;
      load_l2_w: number;
      imbalance_w: number;
      imbalance_warning: boolean;
      leg_overload_warning: boolean;
      heavier_leg: string;
      note: string;
    };
    shed_watts_total: number;
    active_dump_watts_total: number;
    tiers: Array<{
      id: string;
      name: string;
      priority: number;
      shed: boolean;
      shed_below_soc_pct: number;
      manual_override: string | null;
      dwell_remaining_s: number;
      reason: string;
      estimated_watts: number;
      relay_kind: string;
      endpoint: string;
    }>;
    dump_loads: Array<{
      id: string;
      name: string;
      active: boolean;
      manual_override: string | null;
      dwell_remaining_s: number;
      reason: string;
      estimated_watts: number;
      endpoint: string;
    }>;
  };
  autonomy: {
    current_soc_pct: number;
    reserve_soc_pct: number;
    usable_kwh_remaining: number;
    avg_load_kw: number;
    hours_until_reserve_no_solar: number;
    days_of_autonomy_with_forecast: number;
    min_projected_soc_48h: number;
    next_generator_run_hint: string | null;
    hourly_projection: Array<{
      local_hour: string;
      projected_soc_pct: number;
      expected_pv_kw: number;
      expected_load_kw: number;
    }>;
  };
  diagnostics: {
    generated_at: string;
    overall_health: string;
    cell_delta_avg_24h_mv: number;
    cell_delta_max_24h_mv: number;
    estimated_sag_mv_per_100a: number;
    findings: Array<{
      category: string;
      severity: string;
      title: string;
      detail: string;
    }>;
  };
  backups: {
    target_dir: string;
    keep_last: number;
    backups: Array<{
      filename: string;
      path: string;
      size_bytes: number;
      created_at: string;
      encrypted: boolean;
    }>;
  };
  // Phase 6 Whole-Homestead Off-Grid OS
  parallel_stack: {
    parallel_units: number;
    total_load_w: number;
    max_divergence_pct: number;
    divergence_warning: boolean;
    note: string;
    units: Array<{
      device_id: string;
      name: string;
      load_w: number;
      load_share_pct: number;
      deviation_from_ideal_pct: number;
      battery_current_a: number;
    }>;
    shunt: {
      online: boolean;
      status: string;
      port: string;
      voltage_v: number;
      current_a: number;
      power_w: number;
      soc_pct: number;
      note: string;
    };
  };
  homestead: {
    enabled: boolean;
    cistern_level_pct: number;
    cistern_gallons: number;
    cistern_capacity_gallons: number;
    cistern_source: string;
    cistern_low_alert: boolean;
    well_pump_allowed_by_cistern: boolean;
    fuel_tank_type: string;
    fuel_tank_pct: number;
    fuel_tank_remaining_units: number;
    fuel_tank_capacity_units: number;
    fuel_tank_low_alert: boolean;
    fuel_tank_source: string;
    estimated_gen_hours_remaining: number;
    battery_room_temp_c: number;
    battery_room_source: string;
    battery_room_freeze_alert: boolean;
    barometric_hpa: number;
    barometric_source: string;
    outdoor_temp_c: number;
    outdoor_source: string;
  };
  local_alerts: {
    meshtastic_enabled: boolean;
    meshtastic_endpoint: string;
    meshtastic_channel: number;
    sms_modem_enabled: boolean;
    sms_modem_port: string;
    sms_recipient_e164: string | null;
    cabin_beacon_mode: string;
    cabin_beacon_gpio_pin: number;
    cabin_beacon_gpio_ok: boolean;
    recent_dispatches: Array<{
      timestamp: string;
      channel: string;
      severity: string;
      message: string;
      delivered_live: boolean;
      dispatch_status: string;
      detail: string;
    }>;
  };
  hardware_guard: {
    socketcan_tx_enabled: boolean;
    socketcan_interface: string;
    socketcan_live_kernel: boolean;
    can_tx_count: number;
    can_bus_recoveries: number;
    sniffer_frames: Array<{
      timestamp: string;
      interface: string;
      direction: string;
      can_id_hex: string;
      payload_hex: string;
      delivered_to_kernel: boolean;
    }>;
    watchdog_enabled: boolean;
    watchdog_device_present: boolean;
    watchdog_timeout_seconds: number;
    watchdog_pets: number;
    low_voltage_shutdown_enabled: boolean;
    critical_shutdown_voltage_v: number;
    low_voltage_countdown_s: number | null;
    safe_shutdown_armed_warning: string | null;
  };
}
