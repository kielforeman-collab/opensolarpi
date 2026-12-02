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
}

export interface ControlConfig {
  allow_ui_writes: boolean;
  allow_rest_writes: boolean;
  allow_automation_writes: boolean;
  global_dry_run: boolean;
  default_daily_write_cap: number;
}

export interface TouPeriod {
  name: string;
  start_hour: number;
  end_hour: number;
  weekdays_only: boolean;
  months: number[];
  import_rate_usd: number;
  export_rate_usd: number;
}

export interface TariffConfig {
  plan_name: string;
  currency: string;
  default_import_rate_usd: number;
  default_export_rate_usd: number;
  fixed_daily_charge_usd: number;
  nem_mode: 'net_billing' | 'net_metering1_to1' | 'zero_export';
  periods: TouPeriod[];
}

export interface PvArrayConfig {
  name: string;
  kwp: number;
  tilt_deg: number;
  azimuth_deg: number;
  efficiency: number;
}

export interface ForecastConfig {
  enabled: boolean;
  provider: 'open_meteo' | 'solcast' | 'clear_sky_offline';
  latitude: number;
  longitude: number;
  solcast_api_key: string | null;
  solcast_resource_id: string | null;
  refresh_interval_min: number;
  arrays: PvArrayConfig[];
}

export interface AppConfig {
  site_id: string;
  site_name: string;
  tz_offset_hours: number;
  poll_interval_ms: number;
  storage_flush_interval_s: number;
  read_only_mode: boolean;
  control: ControlConfig;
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
    lan_hint: string | null;
    ssh_enabled: boolean;
    ssh_port: number;
    tailscale_enabled: boolean;
    tailscale_login_server: string | null;
    cloudflare_tunnel_configured: boolean;
  };
  tariff: TariffConfig;
  forecast: ForecastConfig;
  alert_channels: any[];
  appliance?: ApplianceConfig;
  plugins?: PluginsConfig;
}

// --- Phase 3 Hybrid Remote Access, Multi-Site & RBAC Types ---

export type SiteRole = 'viewer' | 'admin' | 'owner';

export interface SiteLivePill {
  soc_pct: number | null;
  pv_power_w: number | null;
  load_power_w: number | null;
  grid_power_w: number | null;
  online_inverters: number;
  read_only_mode: boolean;
}

export interface RelaySiteItem {
  site_id: string;
  site_name: string;
  online: boolean;
  role: SiteRole;
  ssh_enabled: boolean;
  pi_ssh_enabled: boolean;
  lan_hint: string | null;
  version: string;
  last_seen_at: string | null;
  connected_since: string | null;
  live_pill: SiteLivePill | null;
}

export interface RelayMember {
  site_id: string;
  user_id: string;
  email: string;
  role: SiteRole;
  ssh_enabled: boolean;
}

export interface RelayAlert {
  id: number;
  timestamp: string;
  site_id: string;
  severity: string;
  title: string;
  message: string;
}

export interface RemoteStatusResponse {
  mode: 'local_only' | 'open_relay' | 'tailscale' | 'cloudflare_tunnel';
  relay_url: string;
  device_public_key: string;
  claim_code: string;
  lan_hint: string | null;
  ssh_enabled: boolean;
  ssh_port: number;
  tunnel: {
    connected: boolean;
    claimed: boolean;
    rtt_ms: number | null;
    assigned_site_id: string | null;
    last_error: string | null;
  };
  pairing_qr_svg: string;
  tailscale: {
    installed: boolean;
    running: boolean;
    ip_addresses: string[];
    dns_name: string | null;
    detail: string;
  };
  cloudflare: {
    installed: boolean;
    token_configured: boolean;
    running: boolean;
    detail: string;
  };
}

export interface ActiveConnectionInfo {
  transport: 'lan' | 'relay';
  baseUrl: string;
  siteId: string | null;
  siteName: string;
  role: SiteRole;
  probeRttMs: number | null;
  bearerToken: string | null;
}

// --- Phase 2 Control & Automation Types ---

export interface DeviceSettingState {
  device_id: string;
  device_name: string;
  profile_id: string;
  key: string;
  label: string;
  category: string;
  unit: string | null;
  description: string | null;
  address: number;
  current_value: number | null;
  current_label: string | null;
  min: number | null;
  max: number | null;
  scale: number;
  enum_values: Record<string, string>;
  eeprom_cooldown_s: number;
  cooldown_remaining_s: number;
  writes_today: number;
  daily_write_limit: number;
  writable: boolean;
}

export interface SettingsResponse {
  read_only_mode: boolean;
  control: ControlConfig;
  mqtt_allow_setting_writes: boolean;
  settings: DeviceSettingState[];
}

export interface WriteResult {
  id: string;
  timestamp: string;
  device_id: string;
  setting_key: string;
  address: number;
  previous_value: number | null;
  requested_value: number;
  verified_value: number | null;
  status:
    | 'APPLIED'
    | 'UNCHANGED'
    | 'DRY_RUN'
    | 'REJECTED'
    | 'COOLDOWN_BLOCKED'
    | 'DAILY_CAP_BLOCKED'
    | 'MISMATCH'
    | 'TRANSPORT_ERROR';
  message: string;
  source: string;
  latency_ms: number;
}

export type CompareOp = 'lt' | 'lte' | 'gt' | 'gte' | 'eq' | 'neq';

export type RuleCondition =
  | { type: 'time_window'; start_hour: number; end_hour: number; weekdays_only: boolean }
  | { type: 'tou_period'; period_name: string; negate: boolean }
  | { type: 'battery_soc'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'battery_voltage'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'battery_temp'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'pv_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_l1_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_l2_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'grid_present'; expected: boolean }
  | { type: 'forecast_remaining_today_kwh'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'forecast_tomorrow_kwh'; op: CompareOp; value: number; hysteresis: number };

export type RuleAction =
  | { type: 'set_inverter_setting'; device_id: string; setting_key: string; value: number }
  | { type: 'send_alert'; severity: string; title: string; message: string; notify_on_clear: boolean }
  | { type: 'webhook'; url: string; token?: string | null; payload_note?: string | null }
  | { type: 'mqtt_publish'; topic: string; payload: string };

export interface AutomationRule {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  priority: number;
  logic: 'and' | 'or';
  conditions: RuleCondition[];
  actions: RuleAction[];
  min_dwell_s: number;
  cooldown_s: number;
  dry_run: boolean;
}

export interface RuleRuntimeState {
  rule_id: string;
  condition_met: boolean;
  condition_since: string | null;
  dwell_elapsed_s: number;
  active: boolean;
  last_triggered: string | null;
  last_cleared: string | null;
  trigger_count: number;
  last_outcome: string | null;
}

export interface RuleEvalPreview {
  rule_id: string;
  rule_name: string;
  enabled: boolean;
  priority: number;
  matched: boolean;
  condition_details: string[];
  planned_actions: string[];
  would_trigger: boolean;
  reason: string;
}

export interface AutomationAuditRecord {
  id: number;
  timestamp: string;
  rule_id: string;
  rule_name: string;
  event_kind: string;
  summary: string;
}

export interface ForecastHour {
  timestamp: string;
  local_hour: string;
  expected_kw: number;
  expected_kwh: number;
  irradiance_w_m2: number;
  cloud_cover_pct: number;
}

export interface ForecastReport {
  provider_used: string;
  generated_at: string;
  latitude: number;
  longitude: number;
  total_array_kwp: number;
  remaining_today_kwh: number;
  today_total_kwh: number;
  tomorrow_total_kwh: number;
  peak_kw_today: number;
  hours: ForecastHour[];
  note: string | null;
}

// --- Phase 4 Appliance, OTA & Ecosystem Plugin Types ---

export type HdmiMode = 'disabled' | 'console' | 'kiosk';
export type SpotTariffProvider = 'nord_pool' | 'epex_spot' | 'octopus_agile' | 'amber_electric';
export type SmartMeterKind = 'shelly_pro3_em' | 'shelly_em' | 'emporia_vue';
export type EvChargerKind = 'open_evse' | 'ocpp16j' | 'v2c_trydan';

export interface ApplianceConfig {
  hdmi_mode: HdmiMode;
  softap_ssid_prefix: string;
  ble_onboarding_enabled: boolean;
  ota_channel: string;
  ota_manifest_url: string;
  ota_public_key_hex: string | null;
  ota_watchdog_seconds: number;
}

export interface PluginsConfig {
  spot_tariff: {
    enabled: boolean;
    provider: SpotTariffProvider;
    zone: string;
    currency: string;
    api_token: string | null;
    surcharge_per_kwh: number;
  };
  smart_meter: {
    enabled: boolean;
    kind: SmartMeterKind;
    endpoint: string;
    api_token: string | null;
  };
  ev_charger: {
    enabled: boolean;
    kind: EvChargerKind;
    endpoint: string;
    excess_solar_mode: boolean;
    min_battery_soc_pct: number;
    min_charge_amps: number;
    max_charge_amps: number;
    line_voltage_v: number;
    export_buffer_w: number;
  };
}

export interface ApplianceSystemStatus {
  hdmi: {
    active_mode: HdmiMode;
    mode_file: string;
    is_raspberry_pi: boolean;
    estimated_power_savings_mw: number;
    estimated_ram_savings_mb: number;
    note: string;
  };
  wifi: {
    softap_ssid: string;
    softap_active: boolean;
    ble_service_uuid: string;
    ble_onboarding_enabled: boolean;
    active_ssid: string | null;
    lan_ip: string | null;
    mdns_service: string;
    volatile_journald: boolean;
  };
  ota: {
    active_version: string;
    previous_version: string | null;
    installed_versions: string[];
    ota_root: string;
    watchdog_seconds: number;
    last_updated_at: string | null;
    last_event: string;
  };
  appliance: ApplianceConfig;
}

export interface SpotPriceSlot {
  start_utc: string;
  end_utc: string;
  hour_label: string;
  wholesale_per_kwh: number;
  all_in_per_kwh: number;
}

export interface SpotTariffSchedule {
  provider: SpotTariffProvider;
  zone: string;
  currency: string;
  fetched_at: string;
  source: string;
  current_price_per_kwh: number;
  min_price_per_kwh: number;
  max_price_per_kwh: number;
  avg_price_per_kwh: number;
  cheapest_hours: string[];
  slots: SpotPriceSlot[];
}

export interface SmartMeterReading {
  kind: SmartMeterKind;
  endpoint: string;
  online: boolean;
  timestamp: string;
  total_power_w: number;
  phase_l1_w: number;
  phase_l2_w: number;
  phase_l3_w: number;
  voltage_v: number;
  frequency_hz: number;
  note: string;
}

export interface EvChargerStatus {
  kind: EvChargerKind;
  endpoint: string;
  enabled: boolean;
  online: boolean;
  charging: boolean;
  current_amps: number;
  power_w: number;
  session_kwh: number;
  excess_solar_mode: boolean;
  recommendation: {
    should_charge: boolean;
    target_amps: number;
    estimated_power_w: number;
    available_surplus_w: number;
    reason: string;
  };
  timestamp: string;
  note: string;
}
