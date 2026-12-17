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
    #[serde(default)]
    pub offgrid: OffGridConfig,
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
            // Phase 2 #12: a fresh install ships with NO devices. The old
            // default pre-configured Kiel's own rig on the localhost
            // simulator ports (RX-12K on 15020, EG4 on 15021, RX-LFP48100
            // on 15022) — no new user has that rig, and silently polling
            // dead localhost ports is the wrong first-run experience.
            // First run goes through the setup wizard / detection flow
            // (Phase 2 #10-#11) instead. Developers who want the sim rig
            // back opt in explicitly via `AppConfig::sim_rig()` (daemon
            // flag `--sim-rig` / `OPENSOLAR_SIM_RIG=1`).
            devices: Vec::new(),
            mqtt: MqttConfig::default(),
            remote: RemoteConfig::default(),
            tariff: TariffConfig::default(),
            forecast: ForecastConfig::default(),
            alert_channels: Vec::new(),
            appliance: ApplianceConfig::default(),
            plugins: PluginsConfig::default(),
            offgrid: OffGridConfig::default(),
        }
    }
}

impl AppConfig {
    /// Developer/simulator rig — Kiel's own setup on the localhost
    /// `opensolar-sim` ports. Explicit opt-in ONLY: the daemon seeds this
    /// when started with `--sim-rig` / `OPENSOLAR_SIM_RIG=1`, and the egui
    /// app's bundled-demo mode passes that flag when it also starts the
    /// simulator. It is NEVER the default: `AppConfig::default()` ships
    /// an empty device list and the setup wizard adds real devices.
    /// The battery pack uses the dedicated `ruixu_rxlfp48100` profile;
    /// its register map is still unverified for this pack (Phase 3 #19).
    pub fn sim_rig() -> Self {
        let mut cfg = Self::default();
        cfg.devices = vec![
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
                name: "RUiXU RX-LFP48100 Pack 1".into(),
                profile_id: "ruixu_rxlfp48100".into(),
                enabled: true,
                allow_writes: false,
                transport: TransportConfig::ModbusTcp {
                    host: "127.0.0.1".into(),
                    port: 15022,
                    unit_id: 1,
                },
            },
        ];
        cfg
    }
    /// Demo inverter selection for the sim rig (Kiel, Dec 13 2026):
    /// the primary simulated inverter follows the pick, so the
    /// daemon/egui/web demo shows that inverter's model, strings and
    /// metrics. Only profiles the bundled simulator actually answers
    /// are selectable; anything else falls back to the RX-12K rig.
    /// Fresh-database seeding only — this never rewrites a stored
    /// (live) config.
    pub fn sim_rig_with_inverter(profile_id: &str) -> Self {
        let mut cfg = Self::sim_rig();
        let (name, profile) = match profile_id {
            // Legacy aliases ("deye", the old Deye-proxy profile id)
            // still pick the SUNON 12 demo — identity corrected to
            // Sumry GES48120, Dec 13 2026.
            "sunon12_sumry_ges48120" | "sunon12" | "deye" | "sunon12_deye_sg01lp1" => {
                ("RUiXU SUNON 12", "sunon12_sumry_ges48120")
            }
            "eg4_12000xp_luxpower" | "eg4" => ("EG4 12000XP", "eg4_12000xp_luxpower"),
            _ => ("RUiXU RX-12K", "ruixu_rx12k_saj_h2"),
        };
        cfg.devices[0].name = name.into();
        cfg.devices[0].profile_id = profile.into();
        cfg
    }
}

/// Sentinel returned by `GET /api/v1/config` for any configured secret field.
pub const REDACTED_SECRET: &str = "***";

fn redact_opt(opt: &mut Option<String>) {
    if let Some(s) = opt.as_ref() {
        if !s.is_empty() {
            *opt = Some(REDACTED_SECRET.to_string());
        }
    }
}

fn preserve_opt(incoming: &mut Option<String>, existing: &Option<String>) {
    if incoming.as_deref() == Some(REDACTED_SECRET) {
        *incoming = existing.clone();
    }
}

impl AppConfig {
    /// Returns a cloned copy of `AppConfig` with every password, API key, token, secret,
    /// and claim code replaced by `"***"` (never returning plaintext secret values).
    pub fn redacted(&self) -> Self {
        let mut out = self.clone();
        redact_opt(&mut out.mqtt.password);
        redact_opt(&mut out.forecast.solcast_api_key);
        if !out.remote.claim_code.is_empty() {
            out.remote.claim_code = REDACTED_SECRET.to_string();
        }
        for ch in &mut out.alert_channels {
            redact_opt(&mut ch.token_or_secret);
        }
        redact_opt(&mut out.plugins.spot_tariff.api_token);
        redact_opt(&mut out.plugins.smart_meter.api_token);
        out
    }

    /// Serializes `self.redacted()` to JSON and applies a recursive key-name safeguard
    /// ensuring no field matching `password|api_key|token|secret|claim_code` ever leaks plaintext.
    pub fn to_redacted_json(&self) -> serde_json::Value {
        let mut val = serde_json::to_value(self.redacted()).unwrap_or(serde_json::Value::Null);
        redact_secret_keys_in_json(&mut val);
        val
    }

    /// Restores existing secret values when a client submits `"***"` back on `PUT /api/v1/config`.
    pub fn preserve_redacted_secrets_from(&mut self, existing: &AppConfig) {
        preserve_opt(&mut self.mqtt.password, &existing.mqtt.password);
        preserve_opt(
            &mut self.forecast.solcast_api_key,
            &existing.forecast.solcast_api_key,
        );
        if self.remote.claim_code == REDACTED_SECRET {
            self.remote.claim_code = existing.remote.claim_code.clone();
            self.remote.claim_expires_at_unix = existing.remote.claim_expires_at_unix;
        }
        for ch in &mut self.alert_channels {
            if ch.token_or_secret.as_deref() == Some(REDACTED_SECRET) {
                if let Some(prev) = existing.alert_channels.iter().find(|p| p.id == ch.id) {
                    ch.token_or_secret = prev.token_or_secret.clone();
                } else {
                    ch.token_or_secret = None;
                }
            }
        }
        preserve_opt(
            &mut self.plugins.spot_tariff.api_token,
            &existing.plugins.spot_tariff.api_token,
        );
        preserve_opt(
            &mut self.plugins.smart_meter.api_token,
            &existing.plugins.smart_meter.api_token,
        );
    }
}

fn redact_secret_keys_in_json(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let lower = k.to_ascii_lowercase();
                let is_secret_key = lower.contains("password")
                    || lower.contains("api_key")
                    || lower.contains("token")
                    || lower.contains("secret")
                    || lower == "claim_code";
                if is_secret_key {
                    if let serde_json::Value::String(s) = v {
                        if !s.is_empty() {
                            *s = REDACTED_SECRET.to_string();
                        }
                    }
                } else {
                    redact_secret_keys_in_json(v);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_secret_keys_in_json(item);
            }
        }
        _ => {}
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
    /// Blocks writes to community/unverified YAML register maps until explicitly acknowledged.
    #[serde(default)]
    pub allow_unverified_register_writes: bool,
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
            allow_unverified_register_writes: false,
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

impl TransportConfig {
    /// Canonical fingerprint of this transport (host/port/unit or serial
    /// port/baud/unit). A live-scan verification is recorded against it
    /// (Phase 3 #19), so a later transport or profile change invalidates
    /// the verification instead of silently carrying it over to different
    /// hardware. Deterministic: serde_json serialises the enum fields in
    /// declaration order.
    pub fn fingerprint(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| format!("{self:?}"))
    }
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
    pub device_public_key: String,
    pub claim_code: String,
    #[serde(default)]
    pub lan_hint: Option<String>,
    pub tailscale_enabled: bool,
    #[serde(default)]
    pub tailscale_login_server: Option<String>,
    /// Phase 1: true once a phone has completed the first-boot claim
    /// handshake (`POST /api/v1/setup/claim`). The first-run QR screen
    /// disappears once this is set; re-pair goes through the authenticated
    /// rotate endpoint instead.
    #[serde(default)]
    pub claimed: bool,
    /// Unix expiry of the current claim code / onboarding QR. While
    /// unclaimed the daemon rotates the code every 10 minutes
    /// (Dec 11 2026 first-boot decision); 0 = no expiry recorded yet
    /// (older configs — the next setup-state read rotates).
    #[serde(default)]
    pub claim_expires_at_unix: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMode {
    LocalOnly,
    Tailscale,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            mode: RemoteMode::LocalOnly,
            device_public_key: "ed25519:uninitialized".into(),
            claim_code: String::new(),
            lan_hint: Some("http://opensolar.local:8080".into()),
            tailscale_enabled: false,
            tailscale_login_server: None,
            claimed: false,
            claim_expires_at_unix: 0,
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
    0.0
}
fn default_lon() -> f64 {
    0.0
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
    /// Phase 1 #1: when true (default), a Pi with no owner yet boots into
    /// the kiosk showing the first-run QR screen, regardless of
    /// `hdmi_mode`. Once the site is claimed the daemon falls back to the
    /// user's `hdmi_mode` preference. The Ecosystem & Pi HDMI toggle still
    /// owns `hdmi_mode`; this only governs the pre-claim override.
    #[serde(default = "default_true")]
    pub kiosk_on_first_boot: bool,
    #[serde(default = "default_softap_prefix")]
    pub softap_ssid_prefix: String,
    #[serde(default = "default_true")]
    pub ble_onboarding_enabled: bool,
    #[serde(default = "default_ota_channel")]
    pub ota_channel: String,
    #[serde(default = "default_ota_manifest_url")]
    pub ota_manifest_url: String,
    /// Optional hex-encoded ML-DSA-87 (FIPS 204) release signing public key
    /// for OTA verification (5,184 hex chars = 2,592-byte key). Release
    /// builds bake the official key in as the default via the
    /// `OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX` build-time env var (see
    /// `default_ota_mldsa87_public_key_hex`); dev builds default to None,
    /// so OTA apply fails closed until a key is configured.
    #[serde(default = "default_ota_mldsa87_public_key_hex")]
    pub ota_mldsa87_public_key_hex: Option<String>,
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
    // The releases.opensolarpi.org domain does not exist; the signed
    // manifest is published as a GitHub release asset on every tag.
    "https://github.com/kielforeman-collab/opensolarpi/releases/latest/download/manifest.json"
        .into()
}
fn default_ota_watchdog_s() -> u64 {
    60
}

/// Build-time default for the OTA release signing key: release CI exports
/// `OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX` (read from
/// `deploy/ota-mldsa87-public-key.hex`) when building the Pi image / RPM /
/// Windows binaries, so shipped daemons trust official releases out of the
/// box. Unset in dev/test builds -> None -> OTA apply fails closed.
fn default_ota_mldsa87_public_key_hex() -> Option<String> {
    option_env!("OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Default for ApplianceConfig {
    fn default() -> Self {
        Self {
            hdmi_mode: HdmiMode::Disabled,
            kiosk_on_first_boot: true,
            softap_ssid_prefix: default_softap_prefix(),
            ble_onboarding_enabled: true,
            ota_channel: default_ota_channel(),
            ota_manifest_url: default_ota_manifest_url(),
            ota_mldsa87_public_key_hex: default_ota_mldsa87_public_key_hex(),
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

// --- Phase 5: Off-Grid Autonomy, Generator Intelligence & Zero-Internet Resilience ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OffGridConfig {
    #[serde(default)]
    pub ags: GeneratorAgsConfig,
    #[serde(default)]
    pub can_bms: VirtualCanBmsConfig,
    #[serde(default)]
    pub load_shedding: LoadSheddingConfig,
    #[serde(default)]
    pub backup: OfflineBackupConfig,
    #[serde(default)]
    pub shunt: DcShuntConfig,
    #[serde(default)]
    pub homestead: HomesteadSensorsConfig,
    #[serde(default)]
    pub local_alerts: LocalAlertingConfig,
    #[serde(default)]
    pub hardware_guard: HardwareGuardConfig,
    #[serde(default = "default_reserve_soc")]
    pub autonomy_reserve_soc_pct: f64,
    #[serde(default = "default_bank_kwh")]
    pub battery_bank_capacity_kwh: f64,
}

impl Default for OffGridConfig {
    fn default() -> Self {
        Self {
            ags: GeneratorAgsConfig::default(),
            can_bms: VirtualCanBmsConfig::default(),
            load_shedding: LoadSheddingConfig::default(),
            backup: OfflineBackupConfig::default(),
            shunt: DcShuntConfig::default(),
            homestead: HomesteadSensorsConfig::default(),
            local_alerts: LocalAlertingConfig::default(),
            hardware_guard: HardwareGuardConfig::default(),
            autonomy_reserve_soc_pct: default_reserve_soc(),
            battery_bank_capacity_kwh: default_bank_kwh(),
        }
    }
}

fn default_reserve_soc() -> f64 {
    20.0
}
fn default_bank_kwh() -> f64 {
    51.2 // 10x RUiXU RX-LFP48100 (5.12 kWh each) = 1000 Ah at 51.2 V
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgsRelayMode {
    /// Control inverter dry-contact / generator enable register via Modbus.
    InverterDryContact,
    /// Toggle Raspberry Pi GPIO pin (via gpiod / sysfs).
    GpioPin,
    /// Toggle local LAN Shelly/Tasmota dry-contact relay (`http://192.168.1.x`).
    ShellyRelay,
    /// Evaluate full AGS state machine without energizing physical relays.
    #[default]
    DryRun,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratorAgsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub relay_mode: AgsRelayMode,
    /// Inverter device_id (for InverterDryContact), GPIO pin number, or Shelly HTTP URL.
    #[serde(default = "default_ags_target")]
    pub relay_target: String,
    #[serde(default = "default_ags_start_soc")]
    pub start_soc_pct: f64,
    /// Bulk-Only Fuel Saver stop SOC (e.g. 85% avoids wasting fuel during slow LFP absorption).
    #[serde(default = "default_ags_stop_soc")]
    pub stop_soc_pct: f64,
    /// Critical SOC that overrides Quiet Hours to prevent a total off-grid blackout.
    #[serde(default = "default_ags_emerg_soc")]
    pub emergency_soc_pct: f64,
    #[serde(default = "default_ags_start_v")]
    pub start_voltage_v: f64,
    /// Start generator for overload assist if house load exceeds this threshold for `overload_dwell_s`.
    #[serde(default = "default_ags_overload_w")]
    pub overload_assist_w: f64,
    #[serde(default = "default_ags_overload_dwell")]
    pub overload_dwell_s: u64,
    /// Quiet hours window in local 24h hours (e.g., 22 to 7 = 10 PM – 7 AM).
    #[serde(default = "default_quiet_start")]
    pub quiet_hours_start: u8,
    #[serde(default = "default_quiet_end")]
    pub quiet_hours_end: u8,
    #[serde(default = "default_warmup_s")]
    pub warmup_seconds: u64,
    #[serde(default = "default_cooldown_s")]
    pub cooldown_seconds: u64,
    #[serde(default = "default_true")]
    pub exercise_enabled: bool,
    #[serde(default = "default_ex_days")]
    pub exercise_interval_days: u32,
    #[serde(default = "default_ex_min")]
    pub exercise_duration_min: u32,
    #[serde(default = "default_gen_kw")]
    pub rated_kw: f64,
    /// Estimated fuel burn at full rated load (gallons/hr or liters/hr).
    #[serde(default = "default_fuel_rate")]
    pub fuel_rate_full_load_per_hr: f64,
    #[serde(default = "default_fuel_price")]
    pub fuel_price_per_unit: f64,
    #[serde(default = "default_fuel_unit")]
    pub fuel_unit: String,
    #[serde(default = "default_oil_hours")]
    pub oil_change_interval_hours: f64,
    /// Hard safety cap on continuous generator runtime (minutes); forces CoolDown even under force_start.
    #[serde(default = "default_max_run_minutes")]
    pub max_run_minutes: u32,
    /// Minimum fuel tank level (%) below which AGS forces CoolDown and blocks start.
    #[serde(default = "default_min_fuel_cutoff_pct")]
    pub min_fuel_cutoff_pct: f64,
    /// Maximum generator/inverter temperature (°C) above which AGS forces CoolDown even under force_start.
    #[serde(default = "default_max_temp_cutoff_c")]
    pub max_temp_cutoff_c: f64,
}

fn default_ags_target() -> String {
    // No device exists by default (Phase 2 #12), so there is no main
    // inverter to point at. The setup wizard / AGS settings pick the
    // target once a real inverter device exists; an empty target means
    // "not configured" and AGS stays disabled until then.
    String::new()
}
fn default_ags_start_soc() -> f64 {
    20.0
}
fn default_ags_stop_soc() -> f64 {
    85.0
}
fn default_ags_emerg_soc() -> f64 {
    12.0
}
fn default_ags_start_v() -> f64 {
    49.2
}
fn default_ags_overload_w() -> f64 {
    9500.0
}
fn default_ags_overload_dwell() -> u64 {
    45
}
fn default_quiet_start() -> u8 {
    22
}
fn default_quiet_end() -> u8 {
    7
}
fn default_warmup_s() -> u64 {
    30
}
fn default_cooldown_s() -> u64 {
    120
}
fn default_ex_days() -> u32 {
    14
}
fn default_ex_min() -> u32 {
    15
}
fn default_gen_kw() -> f64 {
    7.5
}
fn default_fuel_rate() -> f64 {
    0.85
}
fn default_fuel_price() -> f64 {
    3.60
}
fn default_fuel_unit() -> String {
    "gal".into()
}
fn default_oil_hours() -> f64 {
    100.0
}
fn default_max_run_minutes() -> u32 {
    480
}
fn default_min_fuel_cutoff_pct() -> f64 {
    10.0
}
fn default_max_temp_cutoff_c() -> f64 {
    95.0
}

impl Default for GeneratorAgsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            relay_mode: AgsRelayMode::DryRun,
            relay_target: default_ags_target(),
            start_soc_pct: default_ags_start_soc(),
            stop_soc_pct: default_ags_stop_soc(),
            emergency_soc_pct: default_ags_emerg_soc(),
            start_voltage_v: default_ags_start_v(),
            overload_assist_w: default_ags_overload_w(),
            overload_dwell_s: default_ags_overload_dwell(),
            quiet_hours_start: default_quiet_start(),
            quiet_hours_end: default_quiet_end(),
            warmup_seconds: default_warmup_s(),
            cooldown_seconds: default_cooldown_s(),
            exercise_enabled: true,
            exercise_interval_days: default_ex_days(),
            exercise_duration_min: default_ex_min(),
            rated_kw: default_gen_kw(),
            fuel_rate_full_load_per_hr: default_fuel_rate(),
            fuel_price_per_unit: default_fuel_price(),
            fuel_unit: default_fuel_unit(),
            oil_change_interval_hours: default_oil_hours(),
            max_run_minutes: default_max_run_minutes(),
            min_fuel_cutoff_pct: default_min_fuel_cutoff_pct(),
            max_temp_cutoff_c: default_max_temp_cutoff_c(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanBmsProtocol {
    #[default]
    PylontechCan,
    LuxpowerCan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualCanBmsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_can_iface")]
    pub interface: String,
    #[serde(default)]
    pub protocol: CanBmsProtocol,
    #[serde(default = "default_can_v")]
    pub target_charge_voltage_v: f64,
    #[serde(default = "default_can_ccl")]
    pub max_charge_current_a: f64,
    #[serde(default = "default_can_dcl")]
    pub max_discharge_current_a: f64,
    /// Start smoothly tapering charge current when highest cell reaches this mV.
    #[serde(default = "default_taper_mv")]
    pub cell_taper_start_mv: u16,
    /// Drop CCL to 0A when highest cell reaches this mV (prevents harsh BMS HVD blackout).
    #[serde(default = "default_cutoff_mv")]
    pub cell_hard_cutoff_mv: u16,
    /// Block charging below this temperature (°C) to protect LiFePO4 cells from lithium plating.
    #[serde(default = "default_cold_c")]
    pub cold_charge_cutoff_c: f64,
    /// Energize battery warming pad below this temperature (°C).
    #[serde(default = "default_heater_on_c")]
    pub heater_on_c: f64,
    /// Turn off battery warming pad once pack warms above this temperature (°C).
    #[serde(default = "default_heater_off_c")]
    pub heater_off_c: f64,
    #[serde(default)]
    pub heater_relay_endpoint: Option<String>,
}

fn default_can_iface() -> String {
    "can0".into()
}
fn default_can_v() -> f64 {
    55.8
}
fn default_can_ccl() -> f64 {
    200.0
}
fn default_can_dcl() -> f64 {
    250.0
}
fn default_taper_mv() -> u16 {
    3450
}
fn default_cutoff_mv() -> u16 {
    3550
}
fn default_cold_c() -> f64 {
    2.0
}
fn default_heater_on_c() -> f64 {
    2.0
}
fn default_heater_off_c() -> f64 {
    8.0
}

impl Default for VirtualCanBmsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            interface: default_can_iface(),
            protocol: CanBmsProtocol::PylontechCan,
            target_charge_voltage_v: default_can_v(),
            max_charge_current_a: default_can_ccl(),
            max_discharge_current_a: default_can_dcl(),
            cell_taper_start_mv: default_taper_mv(),
            cell_hard_cutoff_mv: default_cutoff_mv(),
            cold_charge_cutoff_c: default_cold_c(),
            heater_on_c: default_heater_on_c(),
            heater_off_c: default_heater_off_c(),
            heater_relay_endpoint: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadShedTier {
    pub id: String,
    pub name: String,
    pub priority: u8,
    pub shed_below_soc_pct: f64,
    pub restore_above_soc_pct: f64,
    #[serde(default = "default_load_dwell")]
    pub min_dwell_seconds: u64,
    #[serde(default = "default_relay_kind")]
    pub relay_kind: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub estimated_watts: f64,
}

fn default_load_dwell() -> u64 {
    300
}
fn default_relay_kind() -> String {
    "shelly_gen2".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DumpLoadConfig {
    pub id: String,
    pub name: String,
    pub enable_above_soc_pct: f64,
    pub disable_below_soc_pct: f64,
    pub min_surplus_w: f64,
    #[serde(default = "default_load_dwell")]
    pub min_dwell_seconds: u64,
    #[serde(default = "default_relay_kind")]
    pub relay_kind: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub estimated_watts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadSheddingConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_imbalance_w")]
    pub split_phase_max_imbalance_w: f64,
    #[serde(default = "default_leg_overload_w")]
    pub leg_overload_w: f64,
    #[serde(default = "default_shed_tiers")]
    pub tiers: Vec<LoadShedTier>,
    #[serde(default = "default_dump_loads")]
    pub dump_loads: Vec<DumpLoadConfig>,
}

fn default_imbalance_w() -> f64 {
    3500.0
}
fn default_leg_overload_w() -> f64 {
    5500.0
}

fn default_shed_tiers() -> Vec<LoadShedTier> {
    vec![
        LoadShedTier {
            id: "tier_shop_hvac".into(),
            name: "Workshop Mini-Split / Pool Pump".into(),
            priority: 1,
            shed_below_soc_pct: 40.0,
            restore_above_soc_pct: 52.0,
            min_dwell_seconds: 300,
            relay_kind: "shelly_gen2".into(),
            endpoint: "http://192.168.1.61".into(),
            estimated_watts: 1800.0,
        },
        // NOTE: a third default tier used to shed the water heater via the
        // inverter smart-load port (`relay_kind: "inverter_smart_load"`,
        // endpoint `inverter_2`, writing `smart_load_enable`). It is removed:
        // no shipped profile defines a `smart_load_enable` setting — the
        // rebuilt EG4 map has no smart-load enable (its thresholds live in
        // hold 199-232, which are not in the official protocol PDF, and
        // FuncEn is a bitfield the schema cannot represent) — so the write
        // was always rejected and the tier only generated failure alerts
        // below 28% SOC. Wire the water heater to a Shelly/Tasmota tier
        // instead if it needs shedding. The `inverter_smart_load` relay
        // kind itself is kept for custom profiles that do define the
        // setting.
        LoadShedTier {
            id: "tier_non_critical".into(),
            name: "Laundry & Secondary Circuits".into(),
            priority: 2,
            shed_below_soc_pct: 18.0,
            restore_above_soc_pct: 28.0,
            min_dwell_seconds: 180,
            relay_kind: "tasmota".into(),
            endpoint: "http://192.168.1.62".into(),
            estimated_watts: 1200.0,
        },
    ]
}

fn default_dump_loads() -> Vec<DumpLoadConfig> {
    vec![
        DumpLoadConfig {
            id: "dump_dhw_tank".into(),
            name: "Thermal Storage / Water Heater Boost".into(),
            enable_above_soc_pct: 92.0,
            disable_below_soc_pct: 86.0,
            min_surplus_w: 1500.0,
            min_dwell_seconds: 300,
            relay_kind: "shelly_gen2".into(),
            endpoint: "http://192.168.1.63".into(),
            estimated_watts: 2200.0,
        },
        DumpLoadConfig {
            id: "dump_cistern_pump".into(),
            name: "Well Pump / Water Cistern Top-Off".into(),
            enable_above_soc_pct: 95.0,
            disable_below_soc_pct: 89.0,
            min_surplus_w: 1200.0,
            min_dwell_seconds: 300,
            relay_kind: "shelly_gen2".into(),
            endpoint: "http://192.168.1.64".into(),
            estimated_watts: 1100.0,
        },
    ]
}

impl Default for LoadSheddingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            split_phase_max_imbalance_w: default_imbalance_w(),
            leg_overload_w: default_leg_overload_w(),
            tiers: default_shed_tiers(),
            dump_loads: default_dump_loads(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineBackupConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Local USB mount point (e.g. `/mnt/usb-backup`) or fallback `<data_dir>/backups`.
    #[serde(default)]
    pub target_dir: Option<String>,
    #[serde(default = "default_keep_last")]
    pub keep_last: usize,
    #[serde(default = "default_backup_interval_h")]
    pub interval_hours: u32,
}

fn default_keep_last() -> usize {
    14
}
fn default_backup_interval_h() -> u32 {
    24
}

impl Default for OfflineBackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_dir: None,
            keep_last: default_keep_last(),
            interval_hours: default_backup_interval_h(),
        }
    }
}

// --- Phase 6: Whole-Homestead Off-Grid OS, Hardware Resilience & Zero-Internet Alerting ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DcShuntConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Serial device path for Victron SmartShunt / BMV-712 VE.Direct USB cable (19200 8N1).
    #[serde(default = "default_vedirect_port")]
    pub vedirect_port: String,
    /// Optional second VE.Direct serial port for Victron SmartSolar external DC MPPT.
    #[serde(default)]
    pub external_mppt_vedirect_port: Option<String>,
    /// Alert threshold for parallel inverter load-sharing divergence (%).
    #[serde(default = "default_parallel_div_pct")]
    pub parallel_divergence_alert_pct: f64,
}

fn default_vedirect_port() -> String {
    "/dev/serial/by-id/usb-Victron_SmartShunt-if00-port0".into()
}
fn default_parallel_div_pct() -> f64 {
    15.0
}

impl Default for DcShuntConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            vedirect_port: default_vedirect_port(),
            external_mppt_vedirect_port: None,
            parallel_divergence_alert_pct: default_parallel_div_pct(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomesteadSensorsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional local ESPHome HTTP URL for cistern ultrasonic level (`/sensor/cistern_pct`).
    #[serde(default)]
    pub cistern_endpoint: Option<String>,
    #[serde(default = "default_cistern_cap")]
    pub cistern_capacity_gallons: f64,
    /// Gate well-pump opportunity dump load once cistern reaches this fill %.
    #[serde(default = "default_cistern_max_pct")]
    pub cistern_stop_pump_pct: f64,
    #[serde(default = "default_cistern_low_pct")]
    pub cistern_low_alert_pct: f64,
    /// Optional local ESPHome/Modbus URL for propane or diesel generator tank (`/sensor/fuel_pct`).
    #[serde(default)]
    pub fuel_tank_endpoint: Option<String>,
    #[serde(default = "default_fuel_tank_type")]
    pub fuel_tank_type: String,
    #[serde(default = "default_fuel_tank_cap")]
    pub fuel_tank_capacity_units: f64,
    #[serde(default = "default_fuel_low_pct")]
    pub fuel_tank_low_alert_pct: f64,
    /// Optional Linux 1-Wire DS18B20 probe path (`/sys/bus/w1/devices/28-.../w1_slave`).
    #[serde(default)]
    pub battery_room_w1_path: Option<String>,
    /// Optional local ESPHome/I2C weather/barometer endpoint.
    #[serde(default)]
    pub barometer_endpoint: Option<String>,
}

fn default_cistern_cap() -> f64 {
    2500.0
}
fn default_cistern_max_pct() -> f64 {
    90.0
}
fn default_cistern_low_pct() -> f64 {
    25.0
}
fn default_fuel_tank_type() -> String {
    "propane".into()
}
fn default_fuel_tank_cap() -> f64 {
    250.0
}
fn default_fuel_low_pct() -> f64 {
    20.0
}

impl Default for HomesteadSensorsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cistern_endpoint: None,
            cistern_capacity_gallons: default_cistern_cap(),
            cistern_stop_pump_pct: default_cistern_max_pct(),
            cistern_low_alert_pct: default_cistern_low_pct(),
            fuel_tank_endpoint: None,
            fuel_tank_type: default_fuel_tank_type(),
            fuel_tank_capacity_units: default_fuel_tank_cap(),
            fuel_tank_low_alert_pct: default_fuel_low_pct(),
            battery_room_w1_path: None,
            barometer_endpoint: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAlertingConfig {
    #[serde(default)]
    pub meshtastic_enabled: bool,
    /// Local Meshtastic Wi-Fi node HTTP URL (e.g. `http://meshtastic.local`) or serial port.
    #[serde(default = "default_mesh_ep")]
    pub meshtastic_endpoint: String,
    #[serde(default)]
    pub meshtastic_channel: u8,
    #[serde(default)]
    pub sms_modem_enabled: bool,
    #[serde(default = "default_gsm_port")]
    pub sms_modem_port: String,
    #[serde(default)]
    pub sms_recipient_e164: Option<String>,
    #[serde(default = "default_true")]
    pub cabin_beacon_enabled: bool,
    #[serde(default = "default_beacon_pin")]
    pub cabin_beacon_gpio_pin: u8,
}

fn default_mesh_ep() -> String {
    "http://meshtastic.local".into()
}
fn default_gsm_port() -> String {
    "/dev/ttyUSB2".into()
}
fn default_beacon_pin() -> u8 {
    17
}

impl Default for LocalAlertingConfig {
    fn default() -> Self {
        Self {
            meshtastic_enabled: false,
            meshtastic_endpoint: default_mesh_ep(),
            meshtastic_channel: 0,
            sms_modem_enabled: false,
            sms_modem_port: default_gsm_port(),
            sms_recipient_e164: None,
            cabin_beacon_enabled: true,
            cabin_beacon_gpio_pin: default_beacon_pin(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareGuardConfig {
    #[serde(default = "default_true")]
    pub socketcan_tx_enabled: bool,
    #[serde(default = "default_true")]
    pub watchdog_enabled: bool,
    #[serde(default = "default_wd_timeout")]
    pub watchdog_timeout_seconds: u32,
    #[serde(default)]
    pub low_voltage_shutdown_enabled: bool,
    /// Trigger clean SQLite WAL checkpoint + safe Pi poweroff below this bus voltage (V).
    #[serde(default = "default_lvd_v")]
    pub critical_shutdown_voltage_v: f64,
    #[serde(default = "default_lvd_dwell")]
    pub shutdown_dwell_seconds: u64,
}

fn default_wd_timeout() -> u32 {
    15
}
fn default_lvd_v() -> f64 {
    46.0
}
fn default_lvd_dwell() -> u64 {
    60
}

impl Default for HardwareGuardConfig {
    fn default() -> Self {
        Self {
            socketcan_tx_enabled: true,
            watchdog_enabled: true,
            watchdog_timeout_seconds: default_wd_timeout(),
            low_voltage_shutdown_enabled: false, // Safety opt-in before powering off host Pi
            critical_shutdown_voltage_v: default_lvd_v(),
            shutdown_dwell_seconds: default_lvd_dwell(),
        }
    }
}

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
        0.0,
        100.0,
    )?;
    check(
        "offgrid.can_bms.max_charge_current_a",
        b.max_charge_current_a,
        0.0,
        1000.0,
    )?;
    check(
        "offgrid.can_bms.max_discharge_current_a",
        b.max_discharge_current_a,
        0.0,
        1000.0,
    )?;
    check(
        "offgrid.can_bms.cell_taper_start_mv",
        b.cell_taper_start_mv as f64,
        2000.0,
        4500.0,
    )?;
    check(
        "offgrid.can_bms.cell_hard_cutoff_mv",
        b.cell_hard_cutoff_mv as f64,
        2000.0,
        4500.0,
    )?;
    check(
        "offgrid.can_bms.cold_charge_cutoff_c",
        b.cold_charge_cutoff_c,
        -40.0,
        60.0,
    )?;
    check("offgrid.can_bms.heater_on_c", b.heater_on_c, -40.0, 60.0)?;
    check("offgrid.can_bms.heater_off_c", b.heater_off_c, -40.0, 60.0)?;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_ships_no_devices() {
        // Phase 2 #12: a fresh install must not assume Kiel's sim rig.
        let cfg = AppConfig::default();
        assert!(
            cfg.devices.is_empty(),
            "AppConfig::default() must ship an empty device list, got {:?}",
            cfg.devices.iter().map(|d| &d.id).collect::<Vec<_>>()
        );
        assert!(
            !cfg.devices.iter().any(|d| matches!(
                d.transport,
                TransportConfig::ModbusTcp {
                    port: 15020..=15022,
                    ..
                }
            )),
            "default config must not point at the localhost simulator ports"
        );
        // With no devices there is no main inverter for AGS to target.
        assert!(
            cfg.offgrid.ags.relay_target.is_empty(),
            "default AGS relay_target must be empty, got {:?}",
            cfg.offgrid.ags.relay_target
        );
        assert!(!cfg.offgrid.ags.enabled, "AGS stays disabled by default");
    }

    #[test]
    fn sim_rig_is_an_explicit_opt_in_with_the_old_three_devices() {
        let cfg = AppConfig::sim_rig();
        assert_eq!(cfg.devices.len(), 3);
        assert_eq!(cfg.devices[0].id, "inverter_1");
        assert_eq!(cfg.devices[0].profile_id, "ruixu_rx12k_saj_h2");
        assert_eq!(cfg.devices[1].id, "inverter_2");
        assert_eq!(cfg.devices[1].profile_id, "eg4_12000xp_luxpower");
        assert_eq!(cfg.devices[2].id, "battery_1");
        assert_eq!(cfg.devices[2].profile_id, "ruixu_rxlfp48100");
        for (dev, port) in cfg.devices.iter().zip([15020u16, 15021, 15022]) {
            match dev.transport {
                TransportConfig::ModbusTcp {
                    ref host, port: p, ..
                } => {
                    assert_eq!(host, "127.0.0.1");
                    assert_eq!(p, port);
                }
                _ => panic!("sim rig device {} must use ModbusTcp", dev.id),
            }
        }
        // sim_rig() must not be what Default gives you.
        assert_ne!(AppConfig::default().devices.len(), cfg.devices.len());
    }

    #[test]
    fn sim_rig_inverter_selection_follows_pick() {
        let cfg = AppConfig::sim_rig_with_inverter("sunon12_sumry_ges48120");
        assert_eq!(cfg.devices[0].profile_id, "sunon12_sumry_ges48120");
        // Legacy Deye-proxy picks still land on the SUNON 12 demo.
        let cfg = AppConfig::sim_rig_with_inverter("sunon12_deye_sg01lp1");
        assert_eq!(cfg.devices[0].profile_id, "sunon12_sumry_ges48120");
        assert_eq!(cfg.devices[0].name, "RUiXU SUNON 12");
        // Battery + second inverter unchanged; unknown picks fall back.
        assert_eq!(cfg.devices[2].profile_id, "ruixu_rxlfp48100");
        let cfg = AppConfig::sim_rig_with_inverter("victron_venus_vebus");
        assert_eq!(cfg.devices[0].profile_id, "ruixu_rx12k_saj_h2");
        // Selection is a seeding choice only: Default stays device-free.
        assert!(AppConfig::default().devices.is_empty());
    }

    #[test]
    fn default_config_round_trips_through_serde_with_empty_devices() {
        let cfg = AppConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        let back: AppConfig = serde_json::from_str(&json).unwrap();
        assert!(back.devices.is_empty());
        assert!(back.offgrid.ags.relay_target.is_empty());
    }

    #[test]
    fn ota_mldsa87_default_key_tracks_build_env() {
        // Compiled with the bake env var -> the default carries that key;
        // without it -> None, so OTA apply fails closed.
        let def = ApplianceConfig::default();
        match option_env!("OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX") {
            Some(v) => assert_eq!(def.ota_mldsa87_public_key_hex.as_deref(), Some(v.trim())),
            None => assert_eq!(def.ota_mldsa87_public_key_hex, None),
        }
    }
    #[test]
    fn settings_bounds_accept_defaults_and_boundaries() {
        // Factory defaults must always be inside the enforced bounds,
        // or a fresh install could not save its own Settings.
        assert!(validate_settings_bounds(&AppConfig::default()).is_ok());
        let mut cfg = AppConfig::default();
        cfg.tz_offset_hours = -12;
        cfg.offgrid.ags.start_soc_pct = 0.0;
        cfg.offgrid.ags.stop_soc_pct = 100.0;
        cfg.offgrid.ags.quiet_hours_start = 23;
        cfg.offgrid.can_bms.cell_hard_cutoff_mv = 4500;
        assert!(validate_settings_bounds(&cfg).is_ok());
        cfg.tz_offset_hours = 14;
        assert!(validate_settings_bounds(&cfg).is_ok());
    }

    #[test]
    fn settings_bounds_reject_out_of_range_values() {
        // One representative rejection per bound family, each naming
        // the offending field so the UI/API error is actionable.
        let cases: Vec<(&str, Box<dyn Fn(&mut AppConfig)>)> = vec![
            ("tz_offset_hours", Box::new(|c| c.tz_offset_hours = 15)),
            ("tz_offset_hours", Box::new(|c| c.tz_offset_hours = -13)),
            ("mqtt.port", Box::new(|c| c.mqtt.port = 0)),
            (
                "offgrid.ags.start_soc_pct",
                Box::new(|c| c.offgrid.ags.start_soc_pct = 100.1),
            ),
            (
                "offgrid.ags.start_soc_pct",
                Box::new(|c| c.offgrid.ags.start_soc_pct = -0.1),
            ),
            (
                "offgrid.ags.quiet_hours_start",
                Box::new(|c| c.offgrid.ags.quiet_hours_start = 24),
            ),
            (
                "offgrid.ags.max_run_minutes",
                Box::new(|c| c.offgrid.ags.max_run_minutes = 29),
            ),
            (
                "offgrid.ags.rated_kw",
                Box::new(|c| c.offgrid.ags.rated_kw = 500.1),
            ),
            (
                "offgrid.can_bms.target_charge_voltage_v",
                Box::new(|c| c.offgrid.can_bms.target_charge_voltage_v = 100.1),
            ),
            (
                "offgrid.can_bms.cell_taper_start_mv",
                Box::new(|c| c.offgrid.can_bms.cell_taper_start_mv = 1999),
            ),
            (
                "offgrid.can_bms.cold_charge_cutoff_c",
                Box::new(|c| c.offgrid.can_bms.cold_charge_cutoff_c = -40.1),
            ),
            (
                "offgrid.hardware_guard.watchdog_timeout_seconds",
                Box::new(|c| c.offgrid.hardware_guard.watchdog_timeout_seconds = 121),
            ),
            (
                "offgrid.battery_bank_capacity_kwh",
                Box::new(|c| c.offgrid.battery_bank_capacity_kwh = f64::NAN),
            ),
            (
                "offgrid.local_alerts.cabin_beacon_gpio_pin",
                Box::new(|c| c.offgrid.local_alerts.cabin_beacon_gpio_pin = 28),
            ),
            (
                "offgrid.backup.keep_last",
                Box::new(|c| c.offgrid.backup.keep_last = 0),
            ),
            (
                "offgrid.homestead.cistern_capacity_gallons",
                Box::new(|c| c.offgrid.homestead.cistern_capacity_gallons = -1.0),
            ),
        ];
        for (field, mutate) in cases {
            let mut cfg = AppConfig::default();
            mutate(&mut cfg);
            let err = validate_settings_bounds(&cfg)
                .expect_err(&format!("{field} out-of-range value must be rejected"));
            assert!(err.contains(field), "error should name {field}: {err}");
        }
    }

    #[test]
    fn settings_bounds_reject_bad_device_transport_and_tiers() {
        let mut cfg = AppConfig::sim_rig();
        if let TransportConfig::ModbusTcp { unit_id, .. } = &mut cfg.devices[0].transport {
            *unit_id = 248;
        }
        let err = validate_settings_bounds(&cfg).expect_err("unit_id 248 must be rejected");
        assert!(err.contains("unit_id"), "{err}");

        let mut cfg = AppConfig::default();
        cfg.offgrid.load_shedding.tiers.push(LoadShedTier {
            id: "t1".into(),
            name: "Tier 1".into(),
            priority: 100,
            shed_below_soc_pct: 20.0,
            restore_above_soc_pct: 40.0,
            min_dwell_seconds: 60,
            relay_kind: String::new(),
            endpoint: String::new(),
            estimated_watts: 500.0,
        });
        let err = validate_settings_bounds(&cfg).expect_err("tier priority 100 must be rejected");
        assert!(err.contains("priority"), "{err}");
    }
}
