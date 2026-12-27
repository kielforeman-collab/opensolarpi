#[allow(unused_imports)]
use super::*;

// --- Phase 5: Off-Grid Autonomy, Generator Intelligence & Zero-Internet Resilience ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OffGridConfig {
    pub ags: GeneratorAgsConfig,
    pub can_bms: VirtualCanBmsConfig,
    pub load_shedding: LoadSheddingConfig,
    pub backup: OfflineBackupConfig,
    pub shunt: DcShuntConfig,
    pub homestead: HomesteadSensorsConfig,
    pub local_alerts: LocalAlertingConfig,
    pub hardware_guard: HardwareGuardConfig,
    pub autonomy_reserve_soc_pct: f64,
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
            autonomy_reserve_soc_pct: 20.0,
            battery_bank_capacity_kwh: 51.2, // 10x RUiXU RX-LFP48100 (5.12 kWh each) = 1000 Ah at 51.2 V,
        }
    }
}
