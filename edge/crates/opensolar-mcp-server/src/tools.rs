//! Read-only MCP tools for OpenSolarPi (voice AI plan, Phase A).
//!
//! The server wraps the daemon's existing `GET /api/v1/*` routes as MCP
//! tools. Read-only by construction:
//!
//! * The only HTTP verb the daemon client can issue is GET — there is one
//!   request helper (`Daemon::get`) and no POST/PUT/DELETE/PATCH helper
//!   exists anywhere in this crate.
//! * `switch_view` performs no I/O at all: it validates the view name and
//!   returns a deep link for the *client* to open. It never touches the
//!   daemon, settings, or any system state.
//! * The tool list is fixed at exactly the eight tools returned by
//!   [`tools()`]; the integration test asserts the list never grows a
//!   write tool.
//!
//! Staleness (plan §2): the daemon's serving projection already replaces
//! live readings with unknown when a snapshot is stale
//! (`SiteSnapshot::serve_view`), and carries `stale` / `age_seconds` in the
//! payload. `get_metrics` surfaces those fields as a plain-language
//! header so a model never reads a frozen number out loud as if live.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// The six GUI views. Same set as the web app's `?view=` deep link
/// (`web/src/App.svelte`) and the six LCARS layout screens.
pub const VIEWS: [&str; 6] = [
    "overview", "energy", "devices", "controls", "alerts", "settings",
];

/// Layout file stem per view (egui/web layout consumers).
fn stem_for_view(view: &str) -> &'static str {
    match view {
        "overview" => "opensolarpi-power-flow",
        "energy" => "opensolarpi-energy",
        "devices" => "opensolarpi-devices",
        "controls" => "opensolarpi-controls",
        "alerts" => "opensolarpi-alerts",
        "settings" => "opensolarpi-settings",
        _ => unreachable!("view validated by caller"),
    }
}

/// One tool: name, human description, and its JSON input schema.
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
}

fn no_args_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

/// The complete tool set. Eight tools, all reads. Adding a ninth tool —
/// especially anything that writes — is a deliberate product decision,
/// not a drive-by: the integration test pins this exact list.
pub fn tools() -> [ToolDef; 8] {
    [
    ToolDef {
        name: "get_metrics",
        description: "Live system snapshot: solar, battery, load, generator, per-string power, CPU temp. Read-only. If the data is stale the result says so and the readings are unknown, never a frozen number.",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "get_totals",
        description: "Energy totals: today's solar / load / battery kWh and running totals. Read-only.",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "get_history",
        description: "Historical telemetry points over a time window. Read-only. Optional arguments: from, to (unix seconds), step (seconds between points). Defaults to the last 6 hours.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "from": { "type": "integer", "description": "Window start, unix seconds" },
                "to": { "type": "integer", "description": "Window end, unix seconds" },
                "step": { "type": "integer", "description": "Seconds between points" },
            },
            "additionalProperties": false,
        }),
    },
    ToolDef {
        name: "get_forecast",
        description: "Solar production forecast. Read-only.",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "get_settings",
        description: "Current settings as the GUI sees them (read-only copy). Read-only — this never writes a setting. Needs the Edge admin Bearer token (OPENSOLAR_DAEMON_TOKEN env).",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "get_alerts",
        description: "Recent alert events (up to 50, newest first). Read-only — resolving an alert is a separate, deliberate action and is not exposed here. Needs the Edge admin Bearer token (OPENSOLAR_DAEMON_TOKEN env).",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "get_sys_status",
        description: "Daemon / system status: uptime, CPU, disk, MQTT, remote mode. Read-only. Needs the Edge admin Bearer token (OPENSOLAR_DAEMON_TOKEN env).",
        input_schema: no_args_schema(),
    },
    ToolDef {
        name: "switch_view",
        description: "Switch the GUI to a view: overview, energy, devices, controls, alerts, settings. This is a UI navigation instruction only — it changes no system state and performs no daemon call; the client opens the returned deep link.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "view": { "type": "string", "enum": VIEWS, "description": "View to show" },
            },
            "required": ["view"],
            "additionalProperties": false,
        }),
    },
]
}

/// Minimal daemon client. Deliberately GET-only: this is the single place
/// HTTP is issued from, and it can only issue GETs.
///
/// Auth: five of the eight tools hit public GET routes (`/metrics`,
/// `/totals`, `/history`, `/forecast`, and the switch-view deep link
/// needs none). The other three — `get_settings`, `get_alerts`,
/// `get_sys_status` — are behind the daemon's Edge auth, so they need
/// the owner's Edge admin Bearer token (same token the egui app and web
/// UI send on every call). Pass it via the `OPENSOLAR_DAEMON_TOKEN`
/// env var only (never argv — audit 1.10); without it those three
/// tools answer with a
/// plain "sign in required" error instead of silently returning nothing.
#[derive(Clone)]
pub struct Daemon {
    client: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Daemon {
    pub fn new(base: &str, token: Option<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base: base.trim_end_matches('/').to_string(),
            token,
        }
    }

    /// The one and only HTTP call in this crate. GET, nothing else.
    async fn get(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.base, path);
        let mut req = self
            .client
            .get(&url)
            .timeout(std::time::Duration::from_secs(10));
        if let Some(t) = &self.token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        let resp = req.send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            let hint = if status == reqwest::StatusCode::UNAUTHORIZED {
                " (this route needs the Edge admin Bearer token — set OPENSOLAR_DAEMON_TOKEN env)"
            } else {
                ""
            };
            return Err(anyhow!(
                "daemon GET {} failed: HTTP {} — {}{}",
                path,
                status,
                text.chars().take(300).collect::<String>(),
                hint
            ));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text })))
    }
}

/// Format a float `age_seconds` (audit 1.10: it is f64 on the wire;
/// reading it as u64 always yielded 0). Whole seconds print bare.
pub fn fmt_age_seconds(age: f64) -> String {
    if age.fract() == 0.0 {
        format!("{}", age as i64)
    } else {
        format!("{age:.1}")
    }
}

/// Outcome of a tool call: the text content for the MCP response.
pub async fn call_tool(daemon: &Daemon, name: &str, args: &Value) -> Result<String> {
    match name {
        "get_metrics" => {
            let v = daemon.get("/api/v1/metrics").await?;
            let stale = v.get("stale").and_then(Value::as_bool).unwrap_or(false);
            let age = v.get("age_seconds").and_then(Value::as_f64).unwrap_or(0.0);
            let body = serde_json::to_string_pretty(&v)?;
            if stale {
                Ok(format!(
                    "STALE DATA — last successful poll was {} seconds ago. \
                     The readings below are unknown, not live; say the data is stale, \
                     never read a number out loud as if it were current.\n{body}",
                    fmt_age_seconds(age)
                ))
            } else {
                Ok(format!(
                    "Live data (age {} s).\n{body}",
                    fmt_age_seconds(age)
                ))
            }
        }
        "get_totals" => Ok(serde_json::to_string_pretty(
            &daemon.get("/api/v1/totals").await?,
        )?),
        "get_history" => {
            let mut q = String::new();
            let mut push = |key: &str| {
                if let Some(n) = args.get(key).and_then(Value::as_i64) {
                    if !q.is_empty() {
                        q.push('&');
                    }
                    q.push_str(&format!("{key}={n}"));
                }
            };
            push("from");
            push("to");
            push("step");
            let path = if q.is_empty() {
                "/api/v1/history".to_string()
            } else {
                format!("/api/v1/history?{q}")
            };
            Ok(serde_json::to_string_pretty(&daemon.get(&path).await?)?)
        }
        "get_forecast" => Ok(serde_json::to_string_pretty(
            &daemon.get("/api/v1/forecast").await?,
        )?),
        "get_settings" => Ok(serde_json::to_string_pretty(
            &daemon.get("/api/v1/settings").await?,
        )?),
        "get_alerts" => Ok(serde_json::to_string_pretty(
            &daemon.get("/api/v1/alerts/events").await?,
        )?),
        "get_sys_status" => Ok(serde_json::to_string_pretty(
            &daemon.get("/api/v1/sys/status").await?,
        )?),
        "switch_view" => {
            let view = args
                .get("view")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("switch_view requires a \"view\" argument"))?;
            if !VIEWS.contains(&view) {
                return Err(anyhow!(
                    "unknown view \"{view}\" — expected one of: {}",
                    VIEWS.join(", ")
                ));
            }
            // No daemon call, no state change: a navigation instruction
            // for the client. The web UI honours ?view= (App.svelte).
            Ok(serde_json::to_string_pretty(&json!({
                "view": view,
                "layout": stem_for_view(view),
                "deep_link": format!("/?view={view}"),
                "message": format!("Showing {view}."),
            }))?)
        }
        other => Err(anyhow!("unknown tool \"{other}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_list_is_exactly_the_eight_read_tools() {
        let names: Vec<&str> = tools().iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "get_metrics",
                "get_totals",
                "get_history",
                "get_forecast",
                "get_settings",
                "get_alerts",
                "get_sys_status",
                "switch_view",
            ]
        );
    }

    #[test]
    fn views_match_the_six_gui_screens() {
        assert_eq!(
            VIEWS,
            ["overview", "energy", "devices", "controls", "alerts", "settings"]
        );
        for v in VIEWS {
            assert!(!stem_for_view(v).is_empty());
        }
    }

    #[tokio::test]
    async fn switch_view_rejects_unknown_views() {
        let d = Daemon::new("http://127.0.0.1:1", None);
        let err = call_tool(&d, "switch_view", &json!({ "view": "generator" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("unknown view"));
        // And it never touched the network: the bad-view error comes
        // before any daemon call, and the good path needs no daemon at all.
        let ok = call_tool(&d, "switch_view", &json!({ "view": "energy" }))
            .await
            .unwrap();
        assert!(ok.contains("opensolarpi-energy"));
        assert!(ok.contains("/?view=energy"));
    }

    #[tokio::test]
    async fn unknown_tool_is_an_error_not_a_call() {
        let d = Daemon::new("http://127.0.0.1:1", None);
        assert!(call_tool(&d, "set_setting", &json!({})).await.is_err());
        assert!(call_tool(&d, "start_generator", &json!({})).await.is_err());
    }
}
