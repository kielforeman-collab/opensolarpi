#[allow(unused_imports)]
use super::*;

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
pub(super) fn default_load_dwell() -> u64 {
    300
}
pub(super) fn default_relay_kind() -> String {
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
#[serde(default)]
pub struct LoadSheddingConfig {
    pub enabled: bool,
    pub split_phase_max_imbalance_w: f64,
    pub leg_overload_w: f64,
    pub tiers: Vec<LoadShedTier>,
    pub dump_loads: Vec<DumpLoadConfig>,
}
impl Default for LoadSheddingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            split_phase_max_imbalance_w: 3500.0,
            leg_overload_w: 5500.0,
            tiers: Vec::new(),
            dump_loads: Vec::new(),
        }
    }
}
