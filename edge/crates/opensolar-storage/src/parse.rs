#[allow(unused_imports)]
use super::*;

pub(super) fn parse_write_status(s: &str) -> WriteStatus {
    match s {
        "APPLIED" => WriteStatus::Applied,
        "UNCHANGED" => WriteStatus::Unchanged,
        "DRY_RUN" => WriteStatus::DryRun,
        "COOLDOWN_BLOCKED" => WriteStatus::CooldownBlocked,
        "DAILY_CAP_BLOCKED" => WriteStatus::DailyCapBlocked,
        "MISMATCH" => WriteStatus::Mismatch,
        "TRANSPORT_ERROR" => WriteStatus::TransportError,
        _ => WriteStatus::Rejected,
    }
}
pub(super) fn parse_write_source(s: &str) -> WriteSource {
    match s {
        "ui" => WriteSource::Ui,
        "web_socket" => WriteSource::WebSocket,
        "mqtt" => WriteSource::Mqtt,
        "automation" => WriteSource::Automation,
        "cli" => WriteSource::Cli,
        _ => WriteSource::Rest,
    }
}
