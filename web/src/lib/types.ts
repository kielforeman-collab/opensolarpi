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

export interface EdgeAuthStatus {
  auth_enforced: boolean;
  /** True only when no owner exists yet (no paired device, no password). */
  setup_required: boolean;
  owner_exists?: boolean;
  /** Whether the optional admin-password fallback is configured. */
  password_configured?: boolean;
  authenticated: boolean;
  username: string | null;
  token_file: string;
  /** True when token-free GUI first-boot setup works from this device. */
  local_setup_available: boolean;
  /** Only present when authenticated: paired-device count. */
  paired_device_count?: number;
  /** Only present when authenticated: whether the admin has TOTP enabled. */
  totp_enabled?: boolean;
  /** Only present when authenticated and TOTP is enabled: unused recovery codes. */
  recovery_codes_remaining?: number;
  /** Google OIDC configured on the daemon (online sign-in). */
  google_sign_in_available?: boolean;
  /** Owner account + local fallback password exist (offline sign-in). */
  local_login_available?: boolean;
  /** Only present when authenticated: the owner's Gmail address. */
  owner_email?: string;
  /** Only present when authenticated: prompt to set the local password. */
  local_password_required?: boolean;
}

/** Google sign-in client config as shown in Settings → Security.
 *  The client secret is never returned — only whether one is set. */
export interface GoogleConfigInfo {
  configured: boolean;
  /** 'stored' = saved in Settings; 'env' = OPENSOLAR_GOOGLE_* fallback. */
  source: 'stored' | 'env' | null;
  client_id: string | null;
  redirect_uris: string[];
  allowed_email: string | null;
  client_secret_configured: boolean;
  /** Env vars also provide a config (fallback if the saved one is removed). */
  env_configured: boolean;
}

export interface TotpSetupData {
  secret: string;
  otpauth_uri: string;
  qr_svg: string;
}

export interface TotpRecoveryCodeInfo {
  id: string;
  /** Last 4 chars of the code, for telling codes apart — never a full code. */
  suffix: string;
  created_at: number;
  used_at?: number | null;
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

export interface DeviceConfig {
  id: string;
  name: string;
  profile_id: string;
  enabled: boolean;
  allow_writes: boolean;
  transport:
    | { type: 'modbus_tcp'; host: string; port: number; unit_id: number }
    | { type: 'rtu_over_tcp'; host: string; port: number; unit_id: number }
    | { type: 'modbus_rtu'; port: string; baud_rate: number; unit_id: number }
    | { type: 'passive_rs485'; port: string; baud_rate: number; unit_id: number };
}

export interface AlertChannelConfig {
  id: string;
  name: string;
  kind: 'ntfy' | 'gotify' | 'telegram' | 'discord' | 'webhook';
  endpoint: string;
  /** Redacted as "***" by GET /api/v1/config; the server preserves it on PUT. */
  token_or_secret: string | null;
  enabled: boolean;
}

export interface AppConfig {
  site_id: string;
  site_name: string;
  tz_offset_hours: number;
  poll_interval_ms: number;
  storage_flush_interval_s: number;
  read_only_mode: boolean;
  control: ControlConfig;
  devices: DeviceConfig[];
  mqtt: {
    enabled: boolean;
    host: string;
    port: number;
    username: string | null;
    /** Redacted as "***" by GET /api/v1/config; the server preserves it on PUT. */
    password: string | null;
    topic_prefix: string;
    ha_discovery: boolean;
    allow_setting_writes: boolean;
  };
  remote: {
    mode: 'local_only' | 'tailscale';
    device_public_key: string;
    claim_code: string;
    lan_hint: string | null;
    tailscale_enabled: boolean;
    tailscale_login_server: string | null;
  };
  tariff: TariffConfig;
  forecast: ForecastConfig;
  alert_channels: AlertChannelConfig[];
  offgrid: OffGridConfig;
  appliance?: ApplianceConfig;
  plugins?: PluginsConfig;
}

// --- Remote access types (Phase 1b Tailscale; the relay is gone, Phase 1c) ---

export type SiteRole = 'viewer' | 'admin' | 'owner';

/** One row of GET /api/v1/alerts/events — the daemon's persisted alert log
 *  (alert_events table). `resolved` is stored but no backend endpoint sets
 *  it yet, so the UI acknowledge/dismiss is local-only (see api.ts). */
export interface AlertEventRecord {
  id: number;
  timestamp: string;
  severity: string;
  title: string;
  message: string;
  resolved: boolean;
}

export interface RemoteStatusResponse {
  mode: 'local_only' | 'tailscale';
  device_public_key: string;
  claim_code: string;
  lan_hint: string | null;
  /** Re-pair QR (the versioned onboarding QR for the current claim code). */
  pairing_qr_svg: string;
  tailscale: {
    installed: boolean;
    running: boolean;
    ip_addresses: string[];
    dns_name: string | null;
    detail: string;
    /** Phase 1b #6 — node-key expiry, when the daemon reports it. Unix seconds; null = unknown. */
    key_expires_at_unix?: number | null;
    /** Tailnet the Pi joined, when known (e.g. `user@gmail.com`). */
    tailnet?: string | null;
  };
}

export interface ActiveConnectionInfo {
  transport: 'lan' | 'tailscale';
  baseUrl: string;
  siteId: string | null;
  siteName: string;
  role: SiteRole;
  probeRttMs: number | null;
  bearerToken: string | null;
}

// --- Phase 1 first-boot QR pairing + Phase 1b Tailscale interactive login ---
//
// Contract note: the setup endpoints landed with Phase 1 (PR #40).
// fetchSetupState still falls back to the remote-status endpoint for
// older daemons that predate them.

/** GET /api/v1/setup/state — is this Pi claimed yet, and what should the
 *  first-run screen show? Served unauthenticated on the LAN / SoftAP only. */
export interface SetupStateResponse {
  claimed: boolean;
  site_id: string;
  site_name: string;
  /** Current claim code (OSP-XXXX-XXXX); null once claimed. */
  claim_code: string | null;
  /** Unix expiry of the current claim code / QR; null = no expiry advertised. */
  claim_expires_at_unix: number | null;
  /** Daemon-rendered onboarding QR SVG (EcLevel H + emblem variant). */
  pairing_qr_svg: string | null;
  host: string | null;
  lan_ip: string | null;
  softap_active: boolean;
  /** Canonical plain setup-link payload, when the daemon supplies it. */
  onboarding_payload?: string | null;
}

/** POST /api/v1/setup/claim — phone presents the claim code (+ its own
 *  device public key) and becomes the owner. Single-use code; the daemon
 *  mints the passwordless owner credential (Phase 1 #5) and returns it as
 *  `owner_token`, which the PWA stores as its Edge token. */
export interface ClaimRequest {
  claim_code: string;
  device_public_key?: string | null;
  device_name?: string | null;
}

export interface ClaimResponse {
  ok: boolean;
  claimed: boolean;
  site_id: string;
  site_name?: string | null;
  /** Passwordless owner credential minted on successful claim
   *  (`osp_dev_v1.sha-512.…`); store it — it IS the admin credential. */
  device_token?: string | null;
  /** Legacy field name some daemon builds used for the same token. */
  owner_token?: string | null;
  device?: PairedDeviceInfo | null;
  /** Short-lived session token issued alongside the device token. */
  token?: string | null;
  expires_at?: string | null;
  error?: string | null;
}

/** A phone paired by the QR claim flow (Settings → Security). */
export interface PairedDeviceInfo {
  id: string;
  name: string;
  device_public_key?: string | null;
  credential_version: number;
  hash_alg: string;
  created_at: number;
  last_used_at?: number | null;
}

/** Tailscale interactive login (Phase 1b #2): the daemon runs
 *  `tailscale up --hostname={site_id}` (no auth key), captures the
 *  `login.tailscale.com/a/…` URL and exposes it for polling. */
export type TailscaleLoginState =
  | 'idle'
  | 'waiting'
  | 'waiting_for_approval'
  | 'connected'
  | 'expired'
  | 'error';

export interface TailscaleLoginStatus {
  state: TailscaleLoginState;
  /** Single-use login URL to render as a QR / open in a browser. */
  login_url: string | null;
  /** Unix expiry of the login URL; null = unknown. */
  expires_at_unix: number | null;
  tailnet: string | null;
  dns_name: string | null;
  ip_addresses: string[];
  /** Node-key expiry (unix seconds); null = unknown. */
  key_expires_at_unix: number | null;
  detail: string | null;
}

/** Phase 2 device-detection engine contract — the daemon endpoints the
 *  wizard calls (POST /api/v1/detection/scan, GET
 *  /api/v1/detection/scan/{id}, POST /api/v1/detection/confirm).
 *  Field names are the contract: do not rename them client-side. */
export type DetectionKind = 'inverter' | 'battery' | 'generator';

export interface DetectionCandidate {
  port: string;
  profile_id: string;
  /** Device kind as reported by the engine ('inverter' | 'battery' |
   *  'generator' …). Kept a plain string: the engine may report kinds
   *  the wizard does not have a step for. */
  kind: string;
  baud: number;
  unit_id: number;
  /** 0..1 — how sure the engine is this candidate is the real device. */
  confidence: number;
  /** Human-readable why: what the engine actually read back. */
  evidence: string;
}

export type DetectionScanState = 'running' | 'done' | 'failed';

export interface ProfileVerificationRecord {
  device_id: string;
  profile_id: string;
  transport_fingerprint: string;
  scan_id: string;
  confidence: number;
  evidence: string[];
  verified_at: string;
  method: string;
  /** True only while the device still matches the profile + transport the scan saw. */
  current?: boolean;
}

export interface AgsPrefill {
  relay_mode: string;
  relay_target: string;
  dry_contact_supported: boolean;
  note: string;
}

export interface DetectionConfirmResponse {
  device: DeviceConfig;
  map_verified: ProfileVerificationRecord | null;
  ags_prefill: AgsPrefill | null;
}

export interface DetectionScanStatus {
  status: DetectionScanState;
  candidates: DetectionCandidate[];
  /** Present when status is 'failed'. The contract does not name this
   *  field, so accept `error` or `message` — never invent candidates. */
  error?: string | null;
  message?: string | null;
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
  ota_mldsa87_public_key_hex: string | null;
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
    /** True while the setup hotspot still uses the well-known default PSK. */
    hotspot_password_is_default: boolean;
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
  /** True when no live market feed could be reached — prices are the offline duck-curve model. */
  fallback_active: boolean;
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

// --- Phase 5 Off-Grid Autonomy, Generator AGS, CAN-BMS, Load Shedding & Offline Backups ---

export interface CustomProfileEntry {
  id: string;
  vendor: string;
  model: string;
  kind: string;
  path: string;
  register_map_verified: boolean;
  error: string | null;
}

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
