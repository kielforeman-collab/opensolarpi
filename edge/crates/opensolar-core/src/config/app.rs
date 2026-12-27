#[allow(unused_imports)]
use super::*;

// Phase 2.1 (audit 3.1): every config struct with a `Default` impl uses
// container-level `#[serde(default)]`, so a missing field deserializes to
// the `Default` value by construction — the old per-field
// `#[serde(default = "default_*")]` boilerplate (~340 LOC) could and did
// drift from `Default` (RemoteConfig::lan_hint, TariffConfig::
// fixed_daily_charge_usd, SpotTariffPluginConfig::{provider,
// surcharge_per_kwh} all disagreed). Structs without a `Default`
// (DeviceConfig, TouPeriod, PvArrayConfig, AlertChannelConfig,
// LoadShedTier, DumpLoadConfig) keep per-field defaults: their required
// fields must stay required. Guarded by
// `serde_empty_object_matches_default_for_every_config_struct`.

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub site_id: String,
    pub site_name: String,
    pub tz_offset_hours: i32,
    pub poll_interval_ms: u64,
    pub storage_flush_interval_s: u64,
    pub read_only_mode: bool,
    pub control: ControlConfig,
    pub devices: Vec<DeviceConfig>,
    pub mqtt: MqttConfig,
    pub remote: RemoteConfig,
    pub tariff: TariffConfig,
    pub forecast: ForecastConfig,
    pub alert_channels: Vec<AlertChannelConfig>,
    pub appliance: ApplianceConfig,
    pub plugins: PluginsConfig,
    pub offgrid: OffGridConfig,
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
        Self {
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
            ],
            ..Self::default()
        }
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
