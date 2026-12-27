#[allow(unused_imports)]
use super::*;

/// Phase 4 modular ecosystem plugins: dynamic EU/AU spot tariffs, smart meters, and EV chargers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsConfig {
    pub spot_tariff: SpotTariffPluginConfig,
    pub smart_meter: SmartMeterPluginConfig,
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
#[serde(default)]
pub struct SpotTariffPluginConfig {
    pub enabled: bool,
    pub provider: SpotTariffProvider,
    /// Bidding zone or region code (e.g. `SE3`, `NO1`, `DE-LU`, `C` for Octopus London, `NSW1` for Amber).
    pub zone: String,
    pub currency: String,
    /// Optional API token (used for Amber Electric or paid market feeds).
    pub api_token: Option<String>,
    /// Optional fixed VAT/grid surcharge added to wholesale spot price (per kWh).
    pub surcharge_per_kwh: f64,
}
impl Default for SpotTariffPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: SpotTariffProvider::EpexSpot,
            zone: "DE-LU".into(),
            currency: "EUR".into(),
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
#[serde(default)]
pub struct SmartMeterPluginConfig {
    pub enabled: bool,
    pub kind: SmartMeterKind,
    /// Local HTTP endpoint, e.g. `http://192.168.1.55`.
    pub endpoint: String,
    pub api_token: Option<String>,
}
impl Default for SmartMeterPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: SmartMeterKind::ShellyPro3Em,
            endpoint: "http://192.168.1.55".into(),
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
#[serde(default)]
pub struct EvChargerPluginConfig {
    pub enabled: bool,
    pub kind: EvChargerKind,
    /// Local HTTP endpoint (OpenEVSE/V2C) or OCPP charge-point ID / WS endpoint.
    pub endpoint: String,
    pub excess_solar_mode: bool,
    pub min_battery_soc_pct: f64,
    pub min_charge_amps: u16,
    pub max_charge_amps: u16,
    pub line_voltage_v: f64,
    pub export_buffer_w: f64,
}
impl Default for EvChargerPluginConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: EvChargerKind::OpenEvse,
            endpoint: "http://openevse.local".into(),
            excess_solar_mode: true,
            min_battery_soc_pct: 60.0,
            min_charge_amps: 6,
            max_charge_amps: 32,
            line_voltage_v: 240.0,
            export_buffer_w: 250.0,
        }
    }
}
