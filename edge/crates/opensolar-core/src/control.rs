use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Origin of a settings write request (used for per-interface opt-in gating and audit logs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteSource {
    Ui,
    Rest,
    WebSocket,
    Mqtt,
    Automation,
    Cli,
}

impl WriteSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            WriteSource::Ui => "ui",
            WriteSource::Rest => "rest",
            WriteSource::WebSocket => "web_socket",
            WriteSource::Mqtt => "mqtt",
            WriteSource::Automation => "automation",
            WriteSource::Cli => "cli",
        }
    }
}

/// Structured outcome of the Verified Settings Write Pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WriteStatus {
    /// Holding register written and read-back matched requested value.
    Applied,
    /// Current inverter register already matched requested value (EEPROM write skipped).
    Unchanged,
    /// Validated and diffed, but no register write was executed (dry-run mode).
    DryRun,
    /// Blocked by safety lock, per-interface gate, unknown setting, or bounds validation.
    Rejected,
    /// Blocked by per-register EEPROM cooldown timer.
    CooldownBlocked,
    /// Blocked by daily EEPROM write cap.
    DailyCapBlocked,
    /// Register write completed, but read-back value differed from requested value.
    Mismatch,
    /// Hardware transport or Modbus error during read/write/verify.
    TransportError,
}

impl WriteStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            WriteStatus::Applied => "APPLIED",
            WriteStatus::Unchanged => "UNCHANGED",
            WriteStatus::DryRun => "DRY_RUN",
            WriteStatus::Rejected => "REJECTED",
            WriteStatus::CooldownBlocked => "COOLDOWN_BLOCKED",
            WriteStatus::DailyCapBlocked => "DAILY_CAP_BLOCKED",
            WriteStatus::Mismatch => "MISMATCH",
            WriteStatus::TransportError => "TRANSPORT_ERROR",
        }
    }
}

/// Request to write a single declarative setting on an inverter or BMS.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteRequest {
    pub device_id: String,
    pub setting_key: String,
    pub value: f64,
    #[serde(default = "default_write_source")]
    pub source: WriteSource,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

fn default_write_source() -> WriteSource {
    WriteSource::Rest
}

/// Full audited result returned by the Verified Settings Write Pipeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteResult {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub device_id: String,
    pub setting_key: String,
    pub address: u16,
    pub previous_value: Option<f64>,
    pub requested_value: f64,
    pub verified_value: Option<f64>,
    pub status: WriteStatus,
    pub message: String,
    pub source: WriteSource,
    pub latency_ms: u64,
}

/// Live state + EEPROM guard metadata for a single writable device setting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSettingState {
    pub device_id: String,
    pub device_name: String,
    pub profile_id: String,
    pub key: String,
    pub label: String,
    pub category: String,
    pub unit: Option<String>,
    pub description: Option<String>,
    pub address: u16,
    pub current_value: Option<f64>,
    pub current_label: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub scale: f64,
    pub enum_values: BTreeMap<u16, String>,
    pub eeprom_cooldown_s: u64,
    pub cooldown_remaining_s: u64,
    pub writes_today: u32,
    pub daily_write_limit: u32,
    pub writable: bool,
}
