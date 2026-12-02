use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Logical combination operator for rule conditions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicOp {
    #[default]
    And,
    Or,
}

/// Numeric comparison operator for telemetry & forecast conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Lt,
    Lte,
    Gt,
    Gte,
    Eq,
    Neq,
}

/// Condition evaluated locally every 5s against live telemetry, TOU tier, or PV forecast.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleCondition {
    TimeWindow {
        start_hour: u8,
        end_hour: u8,
        #[serde(default)]
        weekdays_only: bool,
    },
    TouPeriod {
        period_name: String,
        #[serde(default)]
        negate: bool,
    },
    BatterySoc {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    BatteryVoltage {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    BatteryTemp {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    PvPower {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    LoadPower {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    LoadL1Power {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    LoadL2Power {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    GridPresent {
        expected: bool,
    },
    ForecastRemainingTodayKwh {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
    ForecastTomorrowKwh {
        op: CompareOp,
        value: f64,
        #[serde(default)]
        hysteresis: f64,
    },
}

/// Action executed when a rule enters its active state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    SetInverterSetting {
        device_id: String,
        setting_key: String,
        value: f64,
    },
    SendAlert {
        severity: String,
        title: String,
        message: String,
        #[serde(default)]
        notify_on_clear: bool,
    },
    Webhook {
        url: String,
        #[serde(default)]
        token: Option<String>,
        #[serde(default)]
        payload_note: Option<String>,
    },
    MqttPublish {
        topic: String,
        payload: String,
    },
}

/// Local on-device automation rule with guardrails (hysteresis, dwell, priority, dry-run).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationRule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_priority")]
    pub priority: i32,
    #[serde(default)]
    pub logic: LogicOp,
    pub conditions: Vec<RuleCondition>,
    pub actions: Vec<RuleAction>,
    /// Condition must remain continuously true for this many seconds before triggering.
    #[serde(default = "default_dwell_s")]
    pub min_dwell_s: u64,
    /// Minimum seconds between successive triggers of this rule.
    #[serde(default = "default_cooldown_s")]
    pub cooldown_s: u64,
    /// When true, rule evaluates and logs outcomes without executing writes or outbound alerts.
    #[serde(default)]
    pub dry_run: bool,
}

fn default_true() -> bool {
    true
}
fn default_priority() -> i32 {
    10
}
fn default_dwell_s() -> u64 {
    15
}
fn default_cooldown_s() -> u64 {
    120
}

/// Live runtime badge state for an automation rule.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleRuntimeState {
    pub rule_id: String,
    pub condition_met: bool,
    pub condition_since: Option<DateTime<Utc>>,
    pub dwell_elapsed_s: u64,
    pub active: bool,
    pub last_triggered: Option<DateTime<Utc>>,
    pub last_cleared: Option<DateTime<Utc>>,
    pub trigger_count: u64,
    pub last_outcome: Option<String>,
}

/// Dry-run simulation result for a single rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleEvalPreview {
    pub rule_id: String,
    pub rule_name: String,
    pub enabled: bool,
    pub priority: i32,
    pub matched: bool,
    pub condition_details: Vec<String>,
    pub planned_actions: Vec<String>,
    pub would_trigger: bool,
    pub reason: String,
}

/// Persisted audit record of an automation rule trigger or clear event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationAuditRecord {
    pub id: i64,
    pub timestamp: String,
    pub rule_id: String,
    pub rule_name: String,
    pub event_kind: String, // "triggered", "dry_run", "cleared", "error"
    pub summary: String,
}

/// Single hourly PV forecast bucket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastHour {
    pub timestamp: DateTime<Utc>,
    pub local_hour: String,
    pub expected_kw: f64,
    pub expected_kwh: f64,
    pub irradiance_w_m2: f64,
    pub cloud_cover_pct: f64,
}

/// Aggregated solar PV forecast across all configured MPPT arrays.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastReport {
    pub provider_used: String,
    pub generated_at: DateTime<Utc>,
    pub latitude: f64,
    pub longitude: f64,
    pub total_array_kwp: f64,
    pub remaining_today_kwh: f64,
    pub today_total_kwh: f64,
    pub tomorrow_total_kwh: f64,
    pub peak_kw_today: f64,
    pub hours: Vec<ForecastHour>,
    pub note: Option<String>,
}
