//! `opensolarpi-mcp-server` — read-only MCP server for OpenSolarPi.
//!
//! A stdio sidecar: speaks MCP (JSON-RPC 2.0, newline-delimited, protocol
//! version `2024-11-05`) on stdin/stdout and wraps the daemon's existing
//! `GET /api/v1/*` routes as eight read-only tools (see `tools.rs`).
//!
//! Usage:
//!   OPENSOLAR_DAEMON_TOKEN=<token> opensolarpi-mcp-server [--daemon-url http://127.0.0.1:18081]
//!
//! The daemon URL can also come from `OPENSOLAR_DAEMON_URL`. The token
//! comes ONLY from `OPENSOLAR_DAEMON_TOKEN` env (audit 1.10: argv is
//! world-readable via `ps` / `/proc/<pid>/cmdline`; stdin is the
//! JSON-RPC channel, so env is the secret channel) (the Edge admin Bearer token — same one
//! the egui app and web UI use). Five tools work without a token; the
//! settings/alerts/sys-status tools need it. Nothing in this binary can
//! write to the daemon: the only HTTP verb used is GET, and `switch_view`
//! is a navigation instruction, not a call.

mod tools;

use anyhow::Result;
use clap::Parser;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use tools::{call_tool, tools as tool_defs, Daemon};

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "opensolarpi-mcp-server";

#[derive(Parser)]
#[command(about = "Read-only MCP server for OpenSolarPi (voice AI Phase A)")]
struct Args {
    /// Daemon base URL (also OPENSOLAR_DAEMON_URL).
    #[arg(
        long,
        env = "OPENSOLAR_DAEMON_URL",
        default_value = "http://127.0.0.1:18081"
    )]
    daemon_url: String,
}

fn daemon_token_from_env() -> Option<String> {
    std::env::var("OPENSOLAR_DAEMON_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_list_result() -> Value {
    let list: Vec<Value> = tool_defs()
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.input_schema,
            })
        })
        .collect();
    json!({ "tools": list })
}

/// Handle one JSON-RPC request. Returns `None` for notifications (no reply).
async fn handle(daemon: &Daemon, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = req.get("id").is_none();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => Some(rpc_result(
            &id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
            }),
        )),
        "ping" => Some(rpc_result(&id, json!({}))),
        "tools/list" => Some(rpc_result(&id, tool_list_result())),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call_tool(daemon, name, &args).await {
                Ok(text) => Some(rpc_result(
                    &id,
                    json!({ "content": [{ "type": "text", "text": text }] }),
                )),
                Err(e) => {
                    let msg = e.to_string();
                    if msg.starts_with("unknown tool") || msg.starts_with("unknown view") {
                        Some(rpc_error(&id, -32602, &msg))
                    } else {
                        // The tool ran but the daemon call failed: report
                        // it as a tool error, not a protocol error.
                        Some(rpc_result(
                            &id,
                            json!({
                                "content": [{ "type": "text", "text": format!("error: {msg}") }],
                                "isError": true,
                            }),
                        ))
                    }
                }
            }
        }
        "" => None, // empty line / no method: ignore
        _ => {
            if is_notification {
                None
            } else {
                Some(rpc_error(
                    &id,
                    -32601,
                    &format!("method not found: {method}"),
                ))
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let daemon = Daemon::new(&args.daemon_url, daemon_token_from_env());

    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                let err = rpc_error(&Value::Null, -32700, "parse error");
                stdout.write_all(format!("{err}\n").as_bytes()).await?;
                stdout.flush().await?;
                continue;
            }
        };
        if let Some(resp) = handle(&daemon, &req).await {
            stdout.write_all(format!("{resp}\n").as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn initialize_and_list_shape() {
        let d = Daemon::new("http://127.0.0.1:1", None);
        let init = handle(
            &d,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        )
        .await
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);

        let list = handle(
            &d,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 8);
    }

    #[tokio::test]
    async fn notifications_get_no_reply() {
        let d = Daemon::new("http://127.0.0.1:1", None);
        let resp = handle(
            &d,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert!(resp.is_none());
    }

    #[tokio::test]
    async fn unknown_method_is_a_protocol_error() {
        let d = Daemon::new("http://127.0.0.1:1", None);
        let resp = handle(
            &d,
            &json!({ "jsonrpc": "2.0", "id": 9, "method": "resources/list" }),
        )
        .await
        .unwrap();
        assert_eq!(resp["error"]["code"], -32601);
    }
}
