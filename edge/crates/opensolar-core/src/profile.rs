use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Declarative YAML device profile — lets community contributors add new
/// Modbus inverters or BMS models without writing Rust code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub kind: DeviceKind,
    #[serde(default)]
    pub phase_config: PhaseConfig,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub wiring_notes: String,
    /// Must be explicitly `true` only when register addresses have been bench-verified against
    /// target inverter firmware. Unverified community maps are blocked from writes unless the
    /// operator explicitly enables `control.allow_unverified_register_writes`.
    #[serde(default)]
    pub register_map_verified: bool,
    /// Optional vendor manual / firmware reference or community map citation.
    #[serde(default)]
    pub source_reference: String,
    pub transport_defaults: TransportDefaults,
    pub read_blocks: Vec<RegisterBlock>,
    /// Holding register ranges covering writable `settings` (not polled in the 2s telemetry loop).
    #[serde(default)]
    pub settings_blocks: Vec<RegisterBlock>,
    pub metrics: Vec<MetricBinding>,
    #[serde(default)]
    pub settings: Vec<SettingBinding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Inverter,
    BatteryBms,
    SmartMeter,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseConfig {
    #[default]
    SplitPhase120_240,
    SinglePhase230,
    ThreePhase,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransportDefaults {
    #[serde(default = "default_baud")]
    pub baud_rate: u32,
    #[serde(default = "default_unit_id")]
    pub unit_id: u8,
    #[serde(default = "default_quiet_ms")]
    pub inter_frame_delay_ms: u64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
}

fn default_baud() -> u32 {
    9600
}
fn default_unit_id() -> u8 {
    1
}
fn default_quiet_ms() -> u64 {
    60
}
fn default_timeout_ms() -> u64 {
    1500
}
fn default_poll_ms() -> u64 {
    2000
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisterSpace {
    Input,   // Modbus FC 0x04
    Holding, // Modbus FC 0x03
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterBlock {
    pub name: String,
    pub space: RegisterSpace,
    pub start: u16,
    pub count: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    #[default]
    U16,
    I16,
    U32Be,
    I32Be,
    U32Le,
    I32Le,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricBinding {
    /// Canonical field name (e.g. `pv_power_1`, `grid_voltage_l1`, `cell_voltage_1`).
    pub field: String,
    pub space: RegisterSpace,
    pub address: u16,
    #[serde(default)]
    pub data_type: DataType,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub invert_sign: bool,
    /// Optional enum lookup for status/mode registers.
    #[serde(default)]
    pub enum_map: HashMap<u16, String>,
}

fn default_scale() -> f64 {
    1.0
}

/// Phase 2 writable setting definition with EEPROM wear guard metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingBinding {
    pub key: String,
    pub label: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub address: u16,
    #[serde(default)]
    pub data_type: DataType,
    #[serde(default = "default_scale")]
    pub scale: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    #[serde(default)]
    pub enum_values: HashMap<u16, String>,
    #[serde(default = "default_cooldown")]
    pub eeprom_cooldown_s: u64,
    #[serde(default = "default_verify_ms")]
    pub verify_delay_ms: u64,
    #[serde(default = "default_daily_write_limit")]
    pub daily_write_limit: u32,
}

fn default_category() -> String {
    "general".into()
}
fn default_cooldown() -> u64 {
    30
}
fn default_verify_ms() -> u64 {
    400
}
fn default_daily_write_limit() -> u32 {
    24
}
