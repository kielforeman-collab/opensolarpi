//! One-sentence spoken answers (plan §10).
//!
//! Formatting rules from the plan: short, one sentence, numbers always
//! with units — kW to one decimal, state of charge as a whole percent,
//! kWh to one decimal, amps whole. Stale data is announced as stale — a
//! frozen number is never read out as if it were live.

use crate::intent::Intent;
use serde_json::Value;

/// Parsed tool results an answer is built from.
#[derive(Debug, Default)]
pub struct ToolData {
    /// Raw text of the `get_metrics` result, if fetched.
    pub metrics_text: Option<String>,
    /// Raw text of the `get_totals` result, if fetched.
    pub totals_text: Option<String>,
    /// Raw text of the `get_alerts` result, if fetched.
    pub alerts_text: Option<String>,
}

/// The refusal for anything outside the §10 list (plan §10).
pub const REFUSAL: &str = "I can't do that.";

pub fn fmt_kw(watts: f64) -> String {
    format!("{:.1} kilowatts", watts / 1000.0)
}

pub fn fmt_kwh(kwh: f64) -> String {
    format!("{:.1} kilowatt-hours", kwh)
}

pub fn fmt_pct(pct: f64) -> String {
    format!("{:.0} percent", pct)
}

/// Extract the JSON value from MCP tool text, which may carry a
/// plain-language header line first ("Live data (age 1 s)." / "STALE DATA
/// — ..."). Returns `None` when there is no JSON object/array in the text.
pub fn json_of(text: &str) -> Option<Value> {
    let start = text.find(['{', '['])?;
    serde_json::from_str(&text[start..]).ok()
}

/// True when the metrics text carries the daemon's staleness header.
pub fn is_stale(metrics_text: &str) -> bool {
    if metrics_text.starts_with("STALE DATA") {
        return true;
    }
    json_of(metrics_text)
        .and_then(|v| v.get("stale").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// Age of the snapshot in seconds, when the payload carries it.
pub fn age_seconds(metrics_text: &str) -> Option<u64> {
    json_of(metrics_text).and_then(|v| {
        v.get("age_seconds").and_then(Value::as_u64).or_else(|| {
            v.get("age_seconds")
                .and_then(Value::as_f64)
                .map(|f| f as u64)
        })
    })
}

/// Look up a number by trying several candidate JSON paths, in order.
/// Paths are dot-separated; `totals.pv_power_w` and bare `pv_power_w`
/// both work. Array elements are not addressed — callers that need them
/// (MPPT strings) use [`string_power_w`] instead.
pub fn find_number(v: &Value, candidates: &[&str]) -> Option<f64> {
    for cand in candidates {
        let mut cur = v;
        let mut ok = true;
        for part in cand.split('.') {
            match cur.get(part) {
                Some(next) => cur = next,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            if let Some(n) = cur.as_f64() {
                return Some(n);
            }
        }
    }
    None
}

/// Power of MPPT string `n` (1-based) in watts, from a metrics payload.
/// `MpptReading.index` is matched 0-based first, then 1-based, so both
/// conventions answer.
pub fn string_power_w(metrics: &Value, n: u8) -> Option<f64> {
    let inverters = metrics.get("inverters")?.as_array()?;
    for inv in inverters {
        if let Some(mppts) = inv.get("mppts").and_then(Value::as_array) {
            for m in mppts {
                let idx = m.get("index").and_then(Value::as_u64)?;
                if idx == (n as u64).saturating_sub(1) || idx == n as u64 {
                    return m.get("power_w").and_then(Value::as_f64);
                }
            }
        }
    }
    None
}

fn metrics_json(data: &ToolData) -> Option<Value> {
    data.metrics_text.as_deref().and_then(json_of)
}

/// Build the spoken reply for an intent from the fetched tool data.
pub fn answer(intent: &Intent, data: &ToolData) -> String {
    match intent {
        Intent::Unknown => REFUSAL.to_string(),
        Intent::ShowView(view) => {
            let label = match *view {
                "overview" => "Power Flow",
                "energy" => "Energy",
                "devices" => "Devices",
                "controls" => "Controls",
                "alerts" => "Alerts",
                "settings" => "Settings",
                _ => "that view",
            };
            format!("Showing {label}.")
        }
        _ => answer_from_data(intent, data),
    }
}

fn answer_from_data(intent: &Intent, data: &ToolData) -> String {
    // Staleness gate (plan §2): never read a frozen number as live.
    if matches!(
        intent,
        Intent::SolarNow
            | Intent::ChargeRate
            | Intent::Battery
            | Intent::TotalLoad
            | Intent::Generator
            | Intent::StringPower(_)
            | Intent::StatusSummary
    ) {
        if let Some(mt) = &data.metrics_text {
            if is_stale(mt) {
                return match age_seconds(mt) {
                    Some(age) => format!(
                        "That reading is stale — the last successful poll was {age} seconds ago."
                    ),
                    None => "That reading is stale.".to_string(),
                };
            }
        }
    }

    let metrics = metrics_json(data);
    let totals = data.totals_text.as_deref().and_then(json_of);

    match intent {
        Intent::SolarNow => match metrics
            .as_ref()
            .and_then(|m| find_number(m, &["totals.pv_power_w", "pv_power_w"]))
        {
            Some(w) => format!("Solar is producing {}.", fmt_kw(w)),
            None => "I couldn't read the solar output.".to_string(),
        },
        Intent::ChargeRate => {
            match metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.battery_power_w", "battery_power_w"]))
            {
                Some(w) if w > 50.0 => format!("Solar array charging at {}.", fmt_kw(w)),
                Some(w) if w < -50.0 => {
                    format!("Battery is discharging at {}.", fmt_kw(-w))
                }
                Some(_) => "Battery is neither charging nor discharging.".to_string(),
                None => "I couldn't read the charge rate.".to_string(),
            }
        }
        Intent::Battery => {
            let soc = metrics.as_ref().and_then(|m| {
                find_number(
                    m,
                    &[
                        "totals.battery_soc_pct",
                        "battery_bank.soc_pct",
                        "battery_soc_pct",
                    ],
                )
            });
            let remaining = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["battery_bank.remaining_kwh", "remaining_kwh"]));
            match (soc, remaining) {
                (Some(s), Some(kwh)) => {
                    format!("Battery is at {}, {} remaining.", fmt_pct(s), fmt_kwh(kwh))
                }
                (Some(s), None) => format!("Battery is at {}.", fmt_pct(s)),
                _ => "I couldn't read the battery level.".to_string(),
            }
        }
        Intent::TotalLoad => match metrics
            .as_ref()
            .and_then(|m| find_number(m, &["totals.load_power_w", "load_power_w"]))
        {
            Some(w) => format!("Total load is {}.", fmt_kw(w)),
            None => "I couldn't read the total load.".to_string(),
        },
        Intent::Generator => {
            let gen_w = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.generator_power_w", "generator_power_w"]));
            match gen_w {
                Some(w) if w > 50.0 => {
                    format!("Generator is running, producing {}.", fmt_kw(w))
                }
                Some(_) => "Generator is on standby.".to_string(),
                None => "I couldn't read the generator status.".to_string(),
            }
        }
        Intent::StringPower(n) => match metrics.as_ref().and_then(|m| string_power_w(m, *n)) {
            Some(w) => format!("String {n} is producing {}.", fmt_kw(w)),
            None => format!("I couldn't read string {n}."),
        },
        Intent::SolarToday => match totals.as_ref().and_then(|t| {
            find_number(
                t,
                &[
                    "pv_kwh_today",
                    "pv_energy_today_kwh",
                    "today.pv_kwh",
                    "today.solar_kwh",
                    "totals.pv_energy_today_kwh",
                ],
            )
        }) {
            Some(kwh) => format!("Today's solar production is {}.", fmt_kwh(kwh)),
            None => "I couldn't read today's solar production.".to_string(),
        },
        Intent::LoadToday => match totals.as_ref().and_then(|t| {
            find_number(
                t,
                &[
                    "load_kwh_today",
                    "load_energy_today_kwh",
                    "today.load_kwh",
                    "today.consumption_kwh",
                    "totals.load_energy_today_kwh",
                ],
            )
        }) {
            Some(kwh) => format!("Today's home use is {}.", fmt_kwh(kwh)),
            None => "I couldn't read today's home use.".to_string(),
        },
        Intent::Alerts => {
            let events = data
                .alerts_text
                .as_deref()
                .and_then(json_of)
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            let active: Vec<&Value> = events
                .iter()
                .filter(|e| !e.get("resolved").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            match active.len() {
                0 => "No active alerts.".to_string(),
                1 => {
                    let title = active[0]
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("an alert");
                    format!("One alert: {title}.")
                }
                n => {
                    let title = active[0]
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("an alert");
                    format!("{n} active alerts, most recent: {title}.")
                }
            }
        }
        Intent::StatusSummary => {
            let pv = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.pv_power_w", "pv_power_w"]));
            let soc = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.battery_soc_pct", "battery_bank.soc_pct"]));
            let load = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.load_power_w", "load_power_w"]));
            let gen = metrics
                .as_ref()
                .and_then(|m| find_number(m, &["totals.generator_power_w", "generator_power_w"]));
            match (pv, soc, load) {
                (Some(p), Some(s), Some(l)) => {
                    let gen_txt = match gen {
                        Some(g) if g > 50.0 => "generator running",
                        _ => "generator standby",
                    };
                    format!(
                        "Solar {}, battery {}, load {}, {gen_txt}.",
                        fmt_kw(p),
                        fmt_pct(s),
                        fmt_kw(l)
                    )
                }
                _ => "I couldn't read the system status.".to_string(),
            }
        }
        Intent::Unknown | Intent::ShowView(_) => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent::Intent;

    /// Metrics payload shaped like the real daemon's (telemetry.rs).
    fn live_metrics() -> String {
        r#"Live data (age 1 s).
{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10400.0,"load_power_w":3200.0,"battery_power_w":8200.0,"battery_soc_pct":75.0,"generator_power_w":0.0,"pv_energy_today_kwh":42.0,"load_energy_today_kwh":28.0},"battery_bank":{"soc_pct":75.0,"remaining_kwh":38.4},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2700.0},{"index":2,"power_w":2500.0},{"index":3,"power_w":2600.0}],"gen_power_w":0.0}]}"#.to_string()
    }

    fn data_with_metrics() -> ToolData {
        ToolData {
            metrics_text: Some(live_metrics()),
            totals_text: Some(r#"{"pv_kwh_today":42.0,"load_kwh_today":28.0}"#.to_string()),
            alerts_text: Some("[]".to_string()),
        }
    }

    #[test]
    fn plan_example_answers() {
        let d = data_with_metrics();
        assert_eq!(
            answer(&Intent::SolarNow, &d),
            "Solar is producing 10.4 kilowatts."
        );
        assert_eq!(
            answer(&Intent::ChargeRate, &d),
            "Solar array charging at 8.2 kilowatts."
        );
        assert_eq!(
            answer(&Intent::Battery, &d),
            "Battery is at 75 percent, 38.4 kilowatt-hours remaining."
        );
        assert_eq!(
            answer(&Intent::TotalLoad, &d),
            "Total load is 3.2 kilowatts."
        );
        assert_eq!(answer(&Intent::Generator, &d), "Generator is on standby.");
        assert_eq!(
            answer(&Intent::StringPower(1), &d),
            "String 1 is producing 2.6 kilowatts."
        );
        assert_eq!(
            answer(&Intent::StringPower(2), &d),
            "String 2 is producing 2.7 kilowatts."
        );
        assert_eq!(
            answer(&Intent::SolarToday, &d),
            "Today's solar production is 42.0 kilowatt-hours."
        );
        assert_eq!(
            answer(&Intent::LoadToday, &d),
            "Today's home use is 28.0 kilowatt-hours."
        );
        assert_eq!(answer(&Intent::Alerts, &d), "No active alerts.");
        assert_eq!(
            answer(&Intent::StatusSummary, &d),
            "Solar 10.4 kilowatts, battery 75 percent, load 3.2 kilowatts, generator standby."
        );
        assert_eq!(answer(&Intent::ShowView("energy"), &d), "Showing Energy.");
        assert_eq!(
            answer(&Intent::ShowView("overview"), &d),
            "Showing Power Flow."
        );
        assert_eq!(answer(&Intent::Unknown, &d), "I can't do that.");
    }

    #[test]
    fn discharging_and_running_generator() {
        let mut d = data_with_metrics();
        d.metrics_text = Some(
            r#"{"stale":false,"age_seconds":1,"totals":{"pv_power_w":0.0,"load_power_w":1100.0,"battery_power_w":-1100.0,"battery_soc_pct":60.0,"generator_power_w":6000.0}}"#.to_string(),
        );
        assert_eq!(
            answer(&Intent::ChargeRate, &d),
            "Battery is discharging at 1.1 kilowatts."
        );
        assert_eq!(
            answer(&Intent::Generator, &d),
            "Generator is running, producing 6.0 kilowatts."
        );
    }

    #[test]
    fn stale_data_is_announced_never_read_as_live() {
        let mut d = data_with_metrics();
        d.metrics_text = Some(
            "STALE DATA — last successful poll was 42 seconds ago. The readings below are unknown, not live; say the data is stale, never read a number out loud as if it were current.\n{\"stale\":true,\"age_seconds\":42,\"totals\":{\"pv_power_w\":10400.0}}".to_string(),
        );
        let reply = answer(&Intent::SolarNow, &d);
        assert!(reply.contains("stale"), "{reply}");
        assert!(!reply.contains("10.4"), "frozen number leaked: {reply}");
        assert_eq!(
            answer(&Intent::Battery, &d),
            "That reading is stale — the last successful poll was 42 seconds ago."
        );
    }

    #[test]
    fn one_alert_names_it() {
        let mut d = data_with_metrics();
        d.alerts_text = Some(
            r#"[{"id":1,"severity":"warning","title":"Battery temperature high","message":"pack 3 at 41 C","resolved":false},{"id":2,"severity":"info","title":"Old resolved one","message":"x","resolved":true}]"#.to_string(),
        );
        assert_eq!(
            answer(&Intent::Alerts, &d),
            "One alert: Battery temperature high."
        );
    }

    #[test]
    fn missing_data_says_so() {
        let d = ToolData::default();
        assert_eq!(
            answer(&Intent::SolarNow, &d),
            "I couldn't read the solar output."
        );
    }
}
