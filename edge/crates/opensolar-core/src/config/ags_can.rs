#[allow(unused_imports)]
use super::*;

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
#[serde(default)]
pub struct GeneratorAgsConfig {
    pub enabled: bool,
    pub relay_mode: AgsRelayMode,
    /// Inverter device_id (for InverterDryContact), GPIO pin number, or Shelly HTTP URL.
    pub relay_target: String,
    pub start_soc_pct: f64,
    /// Bulk-Only Fuel Saver stop SOC (e.g. 85% avoids wasting fuel during slow LFP absorption).
    pub stop_soc_pct: f64,
    /// Critical SOC that overrides Quiet Hours to prevent a total off-grid blackout.
    pub emergency_soc_pct: f64,
    pub start_voltage_v: f64,
    /// Start generator for overload assist if house load exceeds this threshold for `overload_dwell_s`.
    pub overload_assist_w: f64,
    pub overload_dwell_s: u64,
    /// Quiet hours window in local 24h hours (e.g., 22 to 7 = 10 PM – 7 AM).
    pub quiet_hours_start: u8,
    pub quiet_hours_end: u8,
    pub warmup_seconds: u64,
    pub cooldown_seconds: u64,
    pub exercise_enabled: bool,
    pub exercise_interval_days: u32,
    pub exercise_duration_min: u32,
    pub rated_kw: f64,
    /// Estimated fuel burn at full rated load (gallons/hr or liters/hr).
    pub fuel_rate_full_load_per_hr: f64,
    pub fuel_price_per_unit: f64,
    pub fuel_unit: String,
    pub oil_change_interval_hours: f64,
    /// Hard safety cap on continuous generator runtime (minutes); forces CoolDown even under force_start.
    pub max_run_minutes: u32,
    /// Minimum fuel tank level (%) below which AGS forces CoolDown and blocks start.
    pub min_fuel_cutoff_pct: f64,
    /// Maximum generator/inverter temperature (°C) above which AGS forces CoolDown even under force_start.
    pub max_temp_cutoff_c: f64,
}
impl Default for GeneratorAgsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            relay_mode: AgsRelayMode::DryRun,
            relay_target:
                // No device exists by default (Phase 2 #12), so there is no main
                // inverter to point at. The setup wizard / AGS settings pick the
                // target once a real inverter device exists; an empty target means
                // "not configured" and AGS stays disabled until then.
                String::new(),
            start_soc_pct: 20.0,
            stop_soc_pct: 85.0,
            emergency_soc_pct: 12.0,
            start_voltage_v: 49.2,
            overload_assist_w: 9500.0,
            overload_dwell_s: 45,
            quiet_hours_start: 22,
            quiet_hours_end: 7,
            warmup_seconds: 30,
            cooldown_seconds: 120,
            exercise_enabled: true,
            exercise_interval_days: 14,
            exercise_duration_min: 15,
            rated_kw: 7.5,
            fuel_rate_full_load_per_hr: 0.85,
            fuel_price_per_unit: 3.60,
            fuel_unit: "gal".into(),
            oil_change_interval_hours: 100.0,
            max_run_minutes: 480,
            min_fuel_cutoff_pct: 10.0,
            max_temp_cutoff_c: 95.0,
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
#[serde(default)]
pub struct VirtualCanBmsConfig {
    pub enabled: bool,
    pub interface: String,
    pub protocol: CanBmsProtocol,
    pub target_charge_voltage_v: f64,
    pub max_charge_current_a: f64,
    pub max_discharge_current_a: f64,
    /// Start smoothly tapering charge current when highest cell reaches this mV.
    pub cell_taper_start_mv: u16,
    /// Drop CCL to 0A when highest cell reaches this mV (prevents harsh BMS HVD blackout).
    pub cell_hard_cutoff_mv: u16,
    /// Block charging below this temperature (°C) to protect LiFePO4 cells from lithium plating.
    pub cold_charge_cutoff_c: f64,
    /// Energize battery warming pad below this temperature (°C).
    pub heater_on_c: f64,
    /// Turn off battery warming pad once pack warms above this temperature (°C).
    pub heater_off_c: f64,
    pub heater_relay_endpoint: Option<String>,
}
impl Default for VirtualCanBmsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interface: "can0".into(),
            protocol: CanBmsProtocol::PylontechCan,
            target_charge_voltage_v: 55.8,
            max_charge_current_a: 200.0,
            max_discharge_current_a: 250.0,
            cell_taper_start_mv: 3450,
            cell_hard_cutoff_mv: 3550,
            cold_charge_cutoff_c: 2.0,
            heater_on_c: 2.0,
            heater_off_c: 8.0,
            heater_relay_endpoint: None,
        }
    }
}
