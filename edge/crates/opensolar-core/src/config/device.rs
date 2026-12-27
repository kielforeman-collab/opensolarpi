#[allow(unused_imports)]
use super::*;

/// Phase 2 bidirectional control & EEPROM wear guard settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlConfig {
    pub allow_ui_writes: bool,
    pub allow_rest_writes: bool,
    pub allow_automation_writes: bool,
    pub global_dry_run: bool,
    /// Blocks writes to community/unverified YAML register maps until explicitly acknowledged.
    pub allow_unverified_register_writes: bool,
    pub default_daily_write_cap: u32,
}
impl Default for ControlConfig {
    fn default() -> Self {
        Self {
            allow_ui_writes: false,
            allow_rest_writes: false,
            allow_automation_writes: false,
            global_dry_run: false,
            allow_unverified_register_writes: false,
            default_daily_write_cap: 60,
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
    #[serde(default)]
    pub allow_writes: bool,
    pub transport: TransportConfig,
}
pub(super) fn default_true() -> bool {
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
