#[allow(unused_imports)]
use super::*;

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
#[serde(default)]
pub struct TariffConfig {
    pub plan_name: String,
    pub currency: String,
    pub default_import_rate_usd: f64,
    pub default_export_rate_usd: f64,
    pub fixed_daily_charge_usd: f64,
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
pub(super) fn default_array_eff() -> f64 {
    0.85
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ForecastConfig {
    pub enabled: bool,
    pub provider: ForecastProvider,
    pub latitude: f64,
    pub longitude: f64,
    pub solcast_api_key: Option<String>,
    pub solcast_resource_id: Option<String>,
    pub refresh_interval_min: u32,
    pub arrays: Vec<PvArrayConfig>,
}
impl Default for ForecastConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: ForecastProvider::OpenMeteo,
            latitude: 0.0,
            longitude: 0.0,
            solcast_api_key: None,
            solcast_resource_id: None,
            refresh_interval_min: 60,
            arrays: vec![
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
                ],
        }
    }
}
