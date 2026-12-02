export interface SiteSnapshot {
  site_id: string;
  site_name: string;
  timestamp: string;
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
  grid_present: boolean;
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
  load_avg_1m: number;
  ram_used_mb: number;
  ram_total_mb: number;
  disk_used_pct: number;
  sd_writes_mb_total: number;
  uptime_seconds: number;
  mqtt_connected: boolean;
  remote_mode: string;
  remote_connected: boolean;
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

export interface TotalsResponse {
  days: DailyTotals[];
  summary_30d: {
    pv_kwh: number;
    load_kwh: number;
    grid_import_kwh: number;
    grid_export_kwh: number;
    estimated_savings_usd: number;
    self_sufficiency_pct: number;
  };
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
}

export interface AppConfig {
  site_id: string;
  site_name: string;
  tz_offset_hours: number;
  poll_interval_ms: number;
  storage_flush_interval_s: number;
  read_only_mode: boolean;
  devices: any[];
  mqtt: {
    enabled: boolean;
    host: string;
    port: number;
    topic_prefix: string;
    ha_discovery: boolean;
    allow_setting_writes: boolean;
  };
  remote: {
    mode: 'local_only' | 'open_relay' | 'tailscale' | 'cloudflare_tunnel';
    relay_url: string;
    device_public_key: string;
    claim_code: string;
    tailscale_enabled: boolean;
    cloudflare_tunnel_configured: boolean;
  };
  tariff: {
    plan_name: string;
    currency: string;
    default_import_rate_usd: number;
    default_export_rate_usd: number;
    periods: any[];
  };
  alert_channels: any[];
}
