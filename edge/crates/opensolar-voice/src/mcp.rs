//! Minimal MCP client (JSON-RPC 2.0 over stdio) for the Phase A server.
//!
//! The voice service does not talk to the daemon directly: it spawns
//! `opensolarpi-mcp-server` and calls its eight read-only tools. This
//! keeps the read-only guarantee in one place (Phase A) instead of
//! re-implementing it here.
//!
//! Safety gate: after `initialize`, the client lists the server's tools
//! and refuses to run unless the list is exactly the eight read-only
//! tools Phase A pins. If a future server ever grew a write tool, this
//! client would not call it — it would not even start.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// The exact read-only tool set Phase A pins (plan §8, Phase A).
/// Any tool outside this set is refused.
pub const ALLOWED_TOOLS: [&str; 8] = [
    "get_metrics",
    "get_totals",
    "get_history",
    "get_forecast",
    "get_settings",
    "get_alerts",
    "get_sys_status",
    "switch_view",
];

/// Check a `tools/list` result against the allowlist. Returns the tool
/// names on success, or an error naming the unexpected tool.
pub fn check_tool_list(result: &Value) -> Result<Vec<String>> {
    let tools = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("tools/list result has no tools array"))?;
    let mut names = Vec::new();
    for t in tools {
        let name = t
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("tool entry has no name"))?;
        if !ALLOWED_TOOLS.contains(&name) {
            return Err(anyhow!(
                "MCP server advertises tool outside the read-only set: {name} — refusing to run"
            ));
        }
        names.push(name.to_string());
    }
    for want in ALLOWED_TOOLS {
        if !names.iter().any(|n| n == want) {
            return Err(anyhow!(
                "MCP server is missing expected read-only tool: {want}"
            ));
        }
    }
    Ok(names)
}

pub struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    /// Spawn the server and complete the MCP handshake, including the
    /// read-only tool-list gate.
    pub async fn spawn(
        server_binary: &str,
        daemon_url: &str,
        daemon_token: Option<&str>,
    ) -> Result<Self> {
        let mut cmd = Command::new(server_binary);
        cmd.arg("--daemon-url").arg(daemon_url);
        if let Some(t) = daemon_token {
            // Env, never argv (audit 1.10: ps / /proc cmdline leak).
            cmd.env("OPENSOLAR_DAEMON_TOKEN", t);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("spawn MCP server {server_binary}: {e}"))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        };
        // initialize
        let init = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "opensolarpi-voice", "version": env!("CARGO_PKG_VERSION")},
                }),
            )
            .await?;
        let version = init
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or("");
        if version != "2024-11-05" {
            return Err(anyhow!("unexpected MCP protocol version: {version}"));
        }
        // notification: initialized (no reply expected)
        client
            .notify("notifications/initialized", json!({}))
            .await?;
        // tools/list + the read-only gate
        let list = client.request("tools/list", json!({})).await?;
        check_tool_list(&list)?;
        Ok(client)
    }

    async fn send(&mut self, line: &str) -> Result<()> {
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.write_all(b"\n").await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn read_reply(&mut self) -> Result<Value> {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).await?;
        if n == 0 {
            return Err(anyhow!("MCP server closed stdout"));
        }
        serde_json::from_str(&line).map_err(|e| anyhow!("bad MCP reply: {e}"))
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&serde_json::to_string(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        }))?)
        .await?;
        let reply = self.read_reply().await?;
        if let Some(err) = reply.get("error") {
            return Err(anyhow!("MCP {method} failed: {err}"));
        }
        reply
            .get("result")
            .cloned()
            .ok_or_else(|| anyhow!("MCP {method} reply has no result"))
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send(&serde_json::to_string(&json!({
            "jsonrpc": "2.0", "method": method, "params": params,
        }))?)
        .await
    }

    /// Call one tool; returns the concatenated text content.
    pub async fn call_tool(&mut self, name: &str, args: Value) -> Result<String> {
        if !ALLOWED_TOOLS.contains(&name) {
            return Err(anyhow!(
                "refusing to call tool outside the read-only set: {name}"
            ));
        }
        let result = self
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await?;
        let mut out = String::new();
        if let Some(content) = result.get("content").and_then(Value::as_array) {
            for part in content {
                if part.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        out.push_str(text);
                    }
                }
            }
        }
        if result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(anyhow!("tool {name} error: {out}"));
        }
        Ok(out)
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_eight_tools_pass() {
        let list = json!({"tools": [
            {"name": "get_metrics"}, {"name": "get_totals"},
            {"name": "get_history"}, {"name": "get_forecast"},
            {"name": "get_settings"}, {"name": "get_alerts"},
            {"name": "get_sys_status"}, {"name": "switch_view"},
        ]});
        assert_eq!(check_tool_list(&list).unwrap().len(), 8);
    }

    #[test]
    fn a_write_tool_is_refused() {
        let list = json!({"tools": [
            {"name": "get_metrics"}, {"name": "get_totals"},
            {"name": "get_history"}, {"name": "get_forecast"},
            {"name": "get_settings"}, {"name": "get_alerts"},
            {"name": "get_sys_status"}, {"name": "switch_view"},
            {"name": "set_generator"},
        ]});
        let err = check_tool_list(&list).unwrap_err();
        assert!(err.to_string().contains("set_generator"), "{err}");
    }

    #[test]
    fn a_missing_tool_is_refused() {
        let list = json!({"tools": [{"name": "get_metrics"}]});
        assert!(check_tool_list(&list).is_err());
    }
}
