#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgsRunState {
    Stopped,
    QuietHoursDeferred,
    WarmingUp,
    Running,
    ExerciseRun,
    CoolingDown,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgsPersistedStats {
    pub total_runtime_hours: f64,
    pub hours_since_oil_change: f64,
    pub total_fuel_consumed: f64,
    pub total_kwh_generated: f64,
    pub total_starts: u32,
    pub last_exercise_utc: Option<DateTime<Utc>>,
    pub last_oil_change_utc: Option<DateTime<Utc>>,
}
impl Default for AgsPersistedStats {
    fn default() -> Self {
        Self {
            total_runtime_hours: 0.0,
            hours_since_oil_change: 0.0,
            total_fuel_consumed: 0.0,
            total_kwh_generated: 0.0,
            total_starts: 0,
            last_exercise_utc: None,
            last_oil_change_utc: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgsStatus {
    pub enabled: bool,
    pub state: AgsRunState,
    pub relay_energized: bool,
    pub relay_mode: AgsRelayMode,
    pub active_reason: String,
    pub quiet_hours_active: bool,
    pub manual_override: Option<String>,
    pub current_run_minutes: f64,
    pub estimated_gen_power_w: f64,
    pub cost_per_kwh_usd: f64,
    pub hours_until_oil_change: f64,
    pub oil_change_due: bool,
    pub fault_reason: Option<String>,
    pub actuation_failures: u32,
    #[serde(default)]
    pub interlock_warnings: Vec<String>,
    /// True when the telemetry the AGS decision was based on is stale
    /// (older than [`TELEMETRY_STALE_AFTER`](opensolar_core::TELEMETRY_STALE_AFTER)
    /// or absent entirely). A stale input never satisfies a start
    /// condition — see `evaluate_with_interlocks`.
    #[serde(default)]
    pub telemetry_stale: bool,
    pub stats: AgsPersistedStats,
    pub updated_at: DateTime<Utc>,
}
