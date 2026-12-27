// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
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

