// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
import type {
  ApplianceConfig,
  ControlConfig,
  OffGridConfig,
  PluginsConfig,
} from '../types';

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

