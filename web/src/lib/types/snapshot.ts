// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
export interface SiteSnapshot {
  site_id: string;
  site_name: string;
  timestamp: string;
  /** Phase 4 #24 — daemon-assessed staleness: true when the snapshot is
   *  older than the 5 s threshold (TELEMETRY_STALE_AFTER). A stale
   *  snapshot is served with every live reading replaced by unknown —
   *  never trust the numbers when this is true, even if the frame just
   *  arrived (a just-received frame can still carry a dead poller's
   *  frozen values). Absent on payloads from older daemons. */
  stale?: boolean;
  /** Age of the snapshot in seconds at serve time. */
  age_seconds?: number;
  totals: TotalsMetrics;
  inverters: InverterMetrics[];
  battery_bank: BatteryBankMetrics;
  system: SystemMetrics;
  active_tou_tier: string | null;
  active_tou_rate_usd: number | null;
}

export interface TotalsMetrics {
  pv_power_w: number;
  grid_power_w: number;
  load_power_w: number;
  battery_power_w: number;
  battery_soc_pct: number;
  battery_voltage_v: number;
  battery_current_a: number;
  battery_temp_c: number;
  generator_power_w: number;
  smart_load_power_w: number;
  pv_energy_today_kwh: number;
  grid_import_today_kwh: number;
  grid_export_today_kwh: number;
  load_energy_today_kwh: number;
  battery_charge_today_kwh: number;
  battery_discharge_today_kwh: number;
  generator_energy_today_kwh: number;
  estimated_savings_today_usd: number;
}

export interface MpptReading {
  index: number;
  power_w: number;
  voltage_v: number;
  current_a: number;
}

export interface InverterMetrics {
  id: string;
  name: string;
  profile_id: string;
  model: string;
  serial: string | null;
  online: boolean;
  transport_mode: string;
  device_mode: string;
  poll_latency_ms: number;
  last_error: string | null;
  pv_total_power_w: number;
  mppts: MpptReading[];
  grid_power_w: number;
  grid_power_l1_w: number;
  grid_power_l2_w: number;
  grid_voltage_l1_v: number;
  grid_voltage_l2_v: number;
  grid_voltage_l1_l2_v: number;
  grid_frequency_hz: number;
  grid_present: boolean | null;
  load_power_w: number;
  load_power_l1_w: number;
  load_power_l2_w: number;
  load_voltage_l1_v: number;
  load_voltage_l2_v: number;
  load_frequency_hz: number;
  load_percentage: number;
  gen_power_w: number;
  gen_voltage_v: number;
  gen_frequency_hz: number;
  smart_load_power_w: number;
  battery_power_w: number;
  battery_voltage_v: number;
  battery_current_a: number;
  battery_soc_pct: number;
  battery_temp_c: number;
  inverter_temp_c: number;
  mppt_temp_c: number;
  dc_bus_voltage_v: number;
  environment_temp_c: number | null;
  dc_transformer_temp_c: number | null;
  fault_code: number | null;
  overall_state: number | null;
  grid_connected: boolean | null;
  battery_charge_limit_a: number | null;
  battery_discharge_limit_a: number | null;
  daily_pv_kwh: number | null;
  daily_load_kwh: number | null;
  daily_grid_import_kwh: number | null;
  daily_grid_export_kwh: number | null;
  daily_battery_charge_kwh: number | null;
  daily_battery_discharge_kwh: number | null;
  total_pv_kwh: number | null;
  total_load_kwh: number | null;
  fault_codes: string[];
  warning_codes: string[];
}

export interface BatteryBankMetrics {
  source: string;
  soc_pct: number;
  soh_pct: number;
  voltage_v: number;
  current_a: number;
  power_w: number;
  remaining_kwh: number;
  full_capacity_kwh: number;
  cell_min_mv: number | null;
  cell_max_mv: number | null;
  cell_delta_mv: number | null;
  max_temp_c: number;
  estimated_runtime_min: number | null;
  packs: BatteryPackMetrics[];
}

export interface BatteryPackMetrics {
  id: string;
  name: string;
  profile_id: string;
  online: boolean;
  soc_pct: number;
  soh_pct: number;
  voltage_v: number;
  current_a: number;
  remaining_ah: number;
  full_ah: number;
  cycles: number;
  cell_voltages_mv: number[];
  cell_min_mv: number;
  cell_max_mv: number;
  cell_delta_mv: number;
  cell_min_index: number;
  cell_max_index: number;
  temperatures_c: number[];
  mosfet_charge_on: boolean;
  mosfet_discharge_on: boolean;
  balancing_active: boolean;
  alarms: string[];
  warnings: string[];
}

export interface SystemMetrics {
  hostname: string;
  arch: string;
  version: string;
  cpu_temp_c: number | null;
  cpu_usage_pct: number | null;
  load_avg_1m: number;
  ram_used_mb: number;
  ram_total_mb: number;
  disk_used_pct: number;
  sd_writes_mb_total: number;
  uptime_seconds: number;
  mqtt_connected: boolean;
  remote_mode: string;
  remote_connected: boolean;
  tunnel_rtt_ms: number | null;
}

export interface HistoryPoint {
  ts: number;
  pv_w: number;
  grid_w: number;
  load_w: number;
  battery_w: number;
  soc_pct: number;
  battery_v: number;
  load_l1_w: number;
  load_l2_w: number;
  cell_delta_mv: number;
}

export interface DailyTotals {
  date: string;
  pv_kwh: number;
  grid_import_kwh: number;
  grid_export_kwh: number;
  load_kwh: number;
  battery_charge_kwh: number;
  battery_discharge_kwh: number;
  generator_kwh: number;
  grid_import_cost_usd: number;
  grid_export_credit_usd: number;
  estimated_savings_usd: number;
}

export interface PeriodSummary {
  label: string;
  days_count: number;
  pv_kwh: number;
  load_kwh: number;
  grid_import_kwh: number;
  grid_export_kwh: number;
  battery_charge_kwh: number;
  battery_discharge_kwh: number;
  grid_import_cost_usd: number;
  grid_export_credit_usd: number;
  fixed_meter_charges_usd: number;
  estimated_net_bill_usd: number;
  estimated_savings_usd: number;
  self_sufficiency_pct: number;
}

export interface TotalsResponse {
  days: DailyTotals[];
  weekly: PeriodSummary[];
  monthly: PeriodSummary[];
  summary_30d: PeriodSummary;
  mtd: PeriodSummary;
  prev_mtd: PeriodSummary;
  ytd: PeriodSummary;
}

export interface ModbusScanResult {
  space: 'holding' | 'input';
  start: number;
  count: number;
  latency_ms: number;
  registers: Record<string, number>;
  raw_hex: string;
}

export interface DeviceProfileSummary {
  id: string;
  vendor: string;
  model: string;
  kind: string;
  description: string;
  wiring_notes: string;
  /** True only when the map was bench-verified against the OEM manual.
   *  All 19 shipped profiles are false — the UI must never imply otherwise. */
  register_map_verified: boolean;
  source_reference: string;
  metrics: Array<{ field: string }>;
  settings: Array<{ key: string }>;
}

export interface ControlConfig {
  allow_ui_writes: boolean;
  allow_rest_writes: boolean;
  allow_automation_writes: boolean;
  global_dry_run: boolean;
  default_daily_write_cap: number;
  allow_unverified_register_writes?: boolean;
}

