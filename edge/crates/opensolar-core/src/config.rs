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
    pub devices: Vec<DeviceConfig>,
    #[serde(default)]
    pub mqtt: MqttConfig,
    #[serde(default)]
    pub remote: RemoteConfig,
    #[serde(default)]
    pub tariff: TariffConfig,
    #[serde(default)]
    pub alert_channels: Vec<AlertChannelConfig>,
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
            read_only_mode: true, // Phase 1 safety default
            devices: vec![
                DeviceConfig {
                    id: "inverter_1".into(),
                    name: "RUiXU RX-12K".into(),
                    profile_id: "ruixu_rx12k_saj_h2".into(),
                    enabled: true,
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
            alert_channels: Vec::new(),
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
    pub tailscale_enabled: bool,
    pub cloudflare_tunnel_configured: bool,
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
            tailscale_enabled: false,
            cloudflare_tunnel_configured: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TariffConfig {
    pub plan_name: String,
    pub currency: String,
    pub default_import_rate_usd: f64,
    pub default_export_rate_usd: f64,
    pub periods: Vec<TouPeriod>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TouPeriod {
    pub name: String,
    pub start_hour: u8,
    pub end_hour: u8,
    pub weekdays_only: bool,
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
            periods: vec![
                TouPeriod {
                    name: "Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: true,
                    import_rate_usd: 0.48,
                    export_rate_usd: 0.14,
                },
                TouPeriod {
                    name: "Super Off-Peak".into(),
                    start_hour: 0,
                    end_hour: 6,
                    weekdays_only: false,
                    import_rate_usd: 0.11,
                    export_rate_usd: 0.05,
                },
            ],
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
