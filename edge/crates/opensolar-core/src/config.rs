use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub site_id: String,
    pub site_name: String,
    #[serde(default = "default_tz_offset")]
    pub tz_offset_hours: i32,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_flush_s")]
    pub storage_flush_interval_s: u64,
    #[serde(default)]
    pub read_only_mode: bool,
    #[serde(default)]
    pub control: ControlConfig,
    pub devices: Vec<DeviceConfig>,
    #[serde(default)]
    pub mqtt: MqttConfig,
    #[serde(default)]
    pub remote: RemoteConfig,
    #[serde(default)]
    pub tariff: TariffConfig,
    #[serde(default)]
    pub forecast: ForecastConfig,
    #[serde(default)]
    pub alert_channels: Vec<AlertChannelConfig>,
    #[serde(default)]
    pub appliance: ApplianceConfig,
    #[serde(default)]
    pub plugins: PluginsConfig,
}

fn default_tz_offset() -> i32 {
    -8
}
fn default_poll_ms() -> u64 {
    2000
}
fn default_flush_s() -> u64 {
    60
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            site_id: "home-solar".into(),
            site_name: "Home Split-Phase Solar".into(),
            tz_offset_hours: -8,
            poll_interval_ms: 2000,
            storage_flush_interval_s: 60,
            read_only_mode: true, // Safety default until user explicitly opts in
            control: ControlConfig::default(),
            devices: vec![
                DeviceConfig {
                    id: "inverter_1".into(),
                    name: "RUiXU RX-12K".into(),
                    profile_id: "ruixu_rx12k_saj_h2".into(),
                    enabled: true,
                    allow_writes: true,
                    transport: TransportConfig::ModbusTcp {
                        host: "127.0.0.1".into(),
                        port: 15020,
                        unit_id: 1,
                    },
                },
                DeviceConfig {
                    id: "inverter_2".into(),
                    name: "EG4 12000XP".into(),
                    profile_id: "eg4_12000xp_luxpower".into(),
                    enabled: true,
                    allow_writes: true,
                    transport: TransportConfig::ModbusTcp {
                        host: "127.0.0.1".into(),
                        port: 15021,
                        unit_id: 1,
                    },
                },
                DeviceConfig {
                    id: "battery_1".into(),
                    name: "RUiXU Lithi2-16 Pack 1".into(),
                    profile_id: "ruixu_lithi2_16".into(),
                    enabled: true,
                    allow_writes: false,
                    transport: TransportConfig::ModbusTcp {
                        host: "127.0.0.1".into(),
                        port: 15022,
                        unit_id: 1,
                    },
                },
            ],
            mqtt: MqttConfig::default(),
            remote: RemoteConfig::default(),
            tariff: TariffConfig::default(),
            forecast: ForecastConfig::default(),
            alert_channels: Vec::new(),
            appliance: ApplianceConfig::default(),
            plugins: PluginsConfig::default(),
        }
    }
}

/// Phase 2 bidirectional control & EEPROM wear guard settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlConfig {
    #[serde(default = "default_true")]
    pub allow_ui_writes: bool,
    #[serde(default = "default_true")]
    pub allow_rest_writes: bool,
    #[serde(default = "default_true")]
    pub allow_automation_writes: bool,
    #[serde(default)]
    pub global_dry_run: bool,
    #[serde(default = "default_daily_device_cap")]
    pub default_daily_write_cap: u32,
}

fn default_daily_device_cap() -> u32 {
    60
}

impl Default for ControlConfig {
    fn default() -> Self {
        Self {
            allow_ui_writes: true,
            allow_rest_writes: true,
            allow_automation_writes: true,
            global_dry_run: false,
            default_daily_write_cap: default_daily_device_cap(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub allow_writes: bool,
    pub transport: TransportConfig,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransportConfig {
    /// Standard Modbus TCP (Waveshare Ethernet gateway or virtual simulator).
    ModbusTcp {
        host: String,
        port: u16,
        unit_id: u8,
    },
    /// Raw Modbus RTU frames tunneled over TCP (Waveshare transparent mode).
    RtuOverTcp {
        host: String,
        port: u16,
        unit_id: u8,
    },
    /// Direct USB-RS485 / serial port on Raspberry Pi (`/dev/serial/by-id/...`).
    ModbusRtu {
        port: String,
        baud_rate: u32,
        unit_id: u8,
    },
    /// Passive RS485 bus listener (e.g. RUiXU RX-12K with factory dongle attached).
    PassiveRs485 {
        port: String,
        baud_rate: u32,
        unit_id: u8,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MqttConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub topic_prefix: String,
    pub ha_discovery: bool,
    pub allow_setting_writes: bool,
}

impl Default for MqttConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".into(),
            port: 1883,
            username: None,
            password: None,
            topic_prefix: "opensolar".into(),
            ha_discovery: true,
            allow_setting_writes: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfig {
    pub mode: RemoteMode,
    pub relay_url: String,
    pub device_public_key: String,
    pub claim_code: String,
    #[serde(default)]
    pub lan_hint: Option<String>,
    #[serde(default)]
    pub ssh_enabled: bool,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    pub tailscale_enabled: bool,
    #[serde(default)]
    pub tailscale_login_server: Option<String>,
    pub cloudflare_tunnel_configured: bool,
}

fn default_ssh_port() -> u16 {
    22
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMode {
    LocalOnly,
    OpenRelay,
    Tailscale,
    CloudflareTunnel,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            mode: RemoteMode::LocalOnly,
            relay_url: "wss://relay.opensolarpi.org".into(),
            device_public_key: "ed25519:uninitialized".into(),
            claim_code: "OSP-4829-RX12".into(),
            lan_hint: Some("http://opensolar.local:8080".into()),
            ssh_enabled: false, // Disabled by default per Section 9.2 security policy
            ssh_port: 22,
            tailscale_enabled: false,
            tailscale_login_server: None,
            cloudflare_tunnel_configured: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NemMode {
    /// Separate import rate and export/NEM 3.0 credit rate.
    #[default]
    NetBilling,
    /// 1:1 Net Metering (export credited at active import rate).
    NetMetering1To1,
    /// Zero-export / non-export interconnection (no export credit).
    ZeroExport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TariffConfig {
    pub plan_name: String,
    pub currency: String,
    pub default_import_rate_usd: f64,
    pub default_export_rate_usd: f64,
    #[serde(default)]
    pub fixed_daily_charge_usd: f64,
    #[serde(default)]
    pub nem_mode: NemMode,
    pub periods: Vec<TouPeriod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TouPeriod {
    pub name: String,
    pub start_hour: u8,
    pub end_hour: u8,
    pub weekdays_only: bool,
    /// Optional 1-based month filter (e.g. [6,7,8,9] for Summer). Empty = all year.
    #[serde(default)]
    pub months: Vec<u8>,
    pub import_rate_usd: f64,
    pub export_rate_usd: f64,
}

impl Default for TariffConfig {
    fn default() -> Self {
        Self {
            plan_name: "US Residential TOU-D (4-9 PM Peak)".into(),
            currency: "USD".into(),
            default_import_rate_usd: 0.16,
            default_export_rate_usd: 0.08,
            fixed_daily_charge_usd: 0.40,
            nem_mode: NemMode::NetBilling,
            periods: vec![
                TouPeriod {
                    name: "Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: true,
                    months: vec![],
                    import_rate_usd: 0.48,
                    export_rate_usd: 0.14,
                },
                TouPeriod {
                    name: "Super Off-Peak".into(),
                    start_hour: 0,
                    end_hour: 6,
                    weekdays_only: false,
                    months: vec![],
                    import_rate_usd: 0.11,
                    export_rate_usd: 0.05,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForecastProvider {
    #[default]
    OpenMeteo,
    Solcast,
    ClearSkyOffline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PvArrayConfig {
    pub name: String,
    pub kwp: f64,
    pub tilt_deg: f64,
    /// Compass azimuth in degrees (180 = due South in Northern Hemisphere, 90 = East, 270 = West).
    pub azimuth_deg: f64,
    #[serde(default = "default_array_eff")]
    pub efficiency: f64,
}

fn default_array_eff() -> f64 {
    0.85
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub provider: ForecastProvider,
    #[serde(default = "default_lat")]
    pub latitude: f64,
    #[serde(default = "default_lon")]
    pub longitude: f64,
    #[serde(default)]
    pub solcast_api_key: Option<String>,
    #[serde(default)]
    pub solcast_resource_id: Option<String>,
    #[serde(default = "default_forecast_refresh")]
    pub refresh_interval_min: u32,
    #[serde(default = "default_pv_arrays")]
    pub arrays: Vec<PvArrayConfig>,
}

fn default_lat() -> f64 {
    37.7749
}
fn default_lon() -> f64 {
    -122.4194
}
fn default_forecast_refresh() -> u32 {
    60
}
fn default_pv_arrays() -> Vec<PvArrayConfig> {
    vec![
        PvArrayConfig {
            name: "South Roof MPPT 1-2".into(),
            kwp: 6.4,
            tilt_deg: 22.0,
            azimuth_deg: 180.0,
            efficiency: 0.86,
        },
        PvArrayConfig {
            name: "West Roof MPPT 3-4".into(),
            kwp: 4.8,
            tilt_deg: 22.0,
            azimuth_deg: 255.0,
            efficiency: 0.84,
        },
    ]
}

impl Default for ForecastConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: ForecastProvider::OpenMeteo,
            latitude: default_lat(),
            longitude: default_lon(),
            solcast_api_key: None,
            solcast_resource_id: None,
            refresh_interval_min: default_forecast_refresh(),
            arrays: default_pv_arrays(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertChannelConfig {
    pub id: String,
    pub name: String,
    pub kind: AlertChannelKind,
    pub endpoint: String,
    pub token_or_secret: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertChannelKind {
    Ntfy,
    Gotify,
    Telegram,
    Discord,
    Webhook,
}

/// Phase 4 Raspberry Pi OS appliance settings (HDMI mode, SoftAP/BLE onboarding, signed OTA).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdmiMode {
    /// Default headless mode: saves ~200mW and ~250MB RAM.
    #[default]
    Disabled,
    /// Standard Linux TTY / boot console on HDMI.
    Console,
    /// Fullscreen Chromium touchscreen kiosk displaying the OpenSolarPi PWA.
    Kiosk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplianceConfig {
    #[serde(default)]
    pub hdmi_mode: HdmiMode,
    #[serde(default = "default_softap_prefix")]
    pub softap_ssid_prefix: String,
    #[serde(default = "default_true")]
    pub ble_onboarding_enabled: bool,
    #[serde(default = "default_ota_channel")]
    pub ota_channel: String,
    #[serde(default = "default_ota_manifest_url")]
    pub ota_manifest_url: String,
    /// Optional hex-encoded Ed25519 release signing public key for OTA verification.
    #[serde(default)]
    pub ota_public_key_hex: Option<String>,
    #[serde(default = "default_ota_watchdog_s")]
    pub ota_watchdog_seconds: u64,
}

fn default_softap_prefix() -> String {
    "OpenSolarPi".into()
}
fn default_ota_channel() -> String {
    "stable".into()
}
fn default_ota_manifest_url() -> String {
    "https://releases.opensolarpi.org/stable/manifest.json".into()
}
fn default_ota_watchdog_s() -> u64 {
    60
}

impl Default for ApplianceConfig {
    fn default() -> Self {
        Self {
            hdmi_mode: HdmiMode::Disabled,
            softap_ssid_prefix: default_softap_prefix(),
            ble_onboarding_enabled: true,
            ota_channel: default_ota_channel(),
            ota_manifest_url: default_ota_manifest_url(),
            ota_public_key_hex: None,
            ota_watchdog_seconds: default_ota_watchdog_s(),
        }
    }
}

/// Phase 4 modular ecosystem plugins: dynamic EU/AU spot tariffs, smart meters, and EV chargers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginsConfig {
    #[serde(default)]
    pub spot_tariff: SpotTariffPluginConfig,
    #[serde(default)]
    pub smart_meter: SmartMeterPluginConfig,
    #[serde(default)]
    pub ev_charger: EvChargerPluginConfig,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotTariffProvider {
    #[default]
    NordPool,
    EpexSpot,
    OctopusAgile,
    AmberElectric,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotTariffPluginConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider: SpotTariffProvider,
    /// Bidding zone or region code (e.g. `SE3`, `NO1`, `DE-LU`, `C` for Octopus London, `NSW1` for Amber).
    #[serde(default = "default_spot_zone")]
    pub zone: String,
    #[serde(default = "default_spot_currency")]
    pub currency: String,
    /// Optional API token (used for Amber Electric or paid market feeds).
    #[serde(default)]
    pub api_token: Option<String>,
    /// Optional fixed VAT/grid surcharge added to wholesale spot price (per kWh).
    #[serde(default)]
    pub surcharge_per_kwh: f64,
}

fn default_spot_zone() -> String {
    "DE-LU".into()
}
fn default_spot_currency() -> String {
    "EUR".into()
}

impl Default for SpotTariffPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: SpotTariffProvider::EpexSpot,
            zone: default_spot_zone(),
            currency: default_spot_currency(),
            api_token: None,
            surcharge_per_kwh: 0.08,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmartMeterKind {
    #[default]
    ShellyPro3Em,
    ShellyEm,
    EmporiaVue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartMeterPluginConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kind: SmartMeterKind,
    /// Local HTTP endpoint, e.g. `http://192.168.1.55`.
    #[serde(default = "default_meter_endpoint")]
    pub endpoint: String,
    #[serde(default)]
    pub api_token: Option<String>,
}

fn default_meter_endpoint() -> String {
    "http://192.168.1.55".into()
}

impl Default for SmartMeterPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: SmartMeterKind::ShellyPro3Em,
            endpoint: default_meter_endpoint(),
            api_token: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvChargerKind {
    #[default]
    OpenEvse,
    Ocpp16j,
    V2cTrydan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvChargerPluginConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kind: EvChargerKind,
    /// Local HTTP endpoint (OpenEVSE/V2C) or OCPP charge-point ID / WS endpoint.
    #[serde(default = "default_ev_endpoint")]
    pub endpoint: String,
    #[serde(default = "default_true")]
    pub excess_solar_mode: bool,
    #[serde(default = "default_ev_min_soc")]
    pub min_battery_soc_pct: f64,
    #[serde(default = "default_ev_min_a")]
    pub min_charge_amps: u16,
    #[serde(default = "default_ev_max_a")]
    pub max_charge_amps: u16,
    #[serde(default = "default_ev_voltage")]
    pub line_voltage_v: f64,
    #[serde(default = "default_ev_reserve_w")]
    pub export_buffer_w: f64,
}

fn default_ev_endpoint() -> String {
    "http://openevse.local".into()
}
fn default_ev_min_soc() -> f64 {
    60.0
}
fn default_ev_min_a() -> u16 {
    6
}
fn default_ev_max_a() -> u16 {
    32
}
fn default_ev_voltage() -> f64 {
    240.0
}
fn default_ev_reserve_w() -> f64 {
    250.0
}

impl Default for EvChargerPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: EvChargerKind::OpenEvse,
            endpoint: default_ev_endpoint(),
            excess_solar_mode: true,
            min_battery_soc_pct: default_ev_min_soc(),
            min_charge_amps: default_ev_min_a(),
            max_charge_amps: default_ev_max_a(),
            line_voltage_v: default_ev_voltage(),
            export_buffer_w: default_ev_reserve_w(),
        }
    }
}
