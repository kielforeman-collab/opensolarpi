//! End-to-end proof for Phase A: the MCP server over stdio against a mock
//! daemon. Lists the tools, calls each one, asserts live values come back
//! — and asserts the server never issues anything but GET requests.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};

/// Canned daemon payload per path.
fn canned(path: &str) -> (u16, String) {
    let body = match path.split('?').next().unwrap_or(path) {
        "/api/v1/metrics" => r#"{"stale":false,"age_seconds":1,"site_id":"test-site","totals":{"pv_power_w":10400.0,"load_power_w":3200.0,"battery_soc_pct":75.0}}"#.to_string(),
        "/api/v1/totals" => r#"{"pv_kwh_today":42.0,"load_kwh_today":28.0,"battery_soc_pct":75.0}"#.to_string(),
        "/api/v1/history" => r#"{"from":1700000000,"to":1700003600,"step":10,"points":[{"ts":1700000000,"pv_w":10400.0}]}"#.to_string(),
        "/api/v1/forecast" => r#"{"pv_kwh_tomorrow":38.5}"#.to_string(),
        "/api/v1/settings" => r#"{"site_name":"Test Site"}"#.to_string(),
        "/api/v1/alerts/events" => r#"[{"id":1,"severity":"info","title":"Test alert"}]"#.to_string(),
        "/api/v1/sys/status" => r#"{"uptime_seconds":3600,"cpu_usage_pct":4.2}"#.to_string(),
        _ => return (404, r#"{"error":"not found"}"#.to_string()),
    };
    (200, body)
}

/// Tiny mock daemon: records every request method, answers canned JSON.
async fn serve_mock(methods: Arc<Mutex<Vec<String>>>) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            let methods = methods.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut buf = [0u8; 4096];
                let n = match sock.read(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("/").to_string();
                methods.lock().unwrap().push(method);
                let (status, body) = canned(&path);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    addr
}

struct McpClient {
    child: Child,
    stdin: tokio::process::ChildStdin,
    stdout: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
}

impl McpClient {
    async fn spawn(daemon_url: &str) -> Self {
        let bin = env!("CARGO_BIN_EXE_opensolarpi-mcp-server");
        let mut child = Command::new(bin)
            .arg("--daemon-url")
            .arg(daemon_url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mcp server");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    async fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next_id;
        self.next_id += 1;
        let line = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        })
        .to_string();
        self.stdin
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        self.stdin.flush().await.unwrap();
        let mut out = String::new();
        self.stdout.read_line(&mut out).await.unwrap();
        serde_json::from_str(&out).expect("valid JSON-RPC reply")
    }

    async fn call_tool(&mut self, name: &str, args: serde_json::Value) -> serde_json::Value {
        self.request(
            "tools/call",
            serde_json::json!({ "name": name, "arguments": args }),
        )
        .await
    }

    async fn kill(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

fn tool_text(resp: &serde_json::Value) -> String {
    assert!(
        resp.get("error").is_none(),
        "unexpected protocol error: {resp}"
    );
    assert!(
        resp["result"]["isError"].is_null(),
        "tool reported an error: {resp}"
    );
    resp["result"]["content"][0]["text"]
        .as_str()
        .expect("text content")
        .to_string()
}

#[tokio::test]
async fn mcp_lists_eight_tools_and_calls_each() {
    let methods: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let addr = serve_mock(methods.clone()).await;
    let mut client = McpClient::spawn(&format!("http://{addr}")).await;

    // initialize handshake
    let init = client.request("initialize", serde_json::json!({})).await;
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(
        init["result"]["serverInfo"]["name"],
        "opensolarpi-mcp-server"
    );

    // tools/list pins the exact eight read tools
    let list = client.request("tools/list", serde_json::json!({})).await;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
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

    // every tool returns live values from the (mock) daemon
    let metrics = tool_text(&client.call_tool("get_metrics", serde_json::json!({})).await);
    assert!(metrics.contains("Live data"), "{metrics}");
    assert!(metrics.contains("10400"), "{metrics}");

    let totals = tool_text(&client.call_tool("get_totals", serde_json::json!({})).await);
    assert!(totals.contains("42.0"), "{totals}");

    let history = tool_text(
        &client
            .call_tool("get_history", serde_json::json!({ "step": 10 }))
            .await,
    );
    assert!(history.contains("1700000000"), "{history}");

    let forecast = tool_text(
        &client
            .call_tool("get_forecast", serde_json::json!({}))
            .await,
    );
    assert!(forecast.contains("38.5"), "{forecast}");

    let settings = tool_text(
        &client
            .call_tool("get_settings", serde_json::json!({}))
            .await,
    );
    assert!(settings.contains("Test Site"), "{settings}");

    let alerts = tool_text(&client.call_tool("get_alerts", serde_json::json!({})).await);
    assert!(alerts.contains("Test alert"), "{alerts}");

    let sys = tool_text(
        &client
            .call_tool("get_sys_status", serde_json::json!({}))
            .await,
    );
    assert!(sys.contains("3600"), "{sys}");

    // switch_view: no daemon call, just a validated navigation instruction
    let view = tool_text(
        &client
            .call_tool("switch_view", serde_json::json!({ "view": "devices" }))
            .await,
    );
    assert!(view.contains("opensolarpi-devices"), "{view}");
    assert!(view.contains("/?layout=1&view=devices"), "{view}");

    // unknown tool / unknown view are protocol errors, not calls
    let bad_tool = client
        .call_tool("start_generator", serde_json::json!({}))
        .await;
    assert_eq!(bad_tool["error"]["code"], -32602);
    let bad_view = client
        .call_tool("switch_view", serde_json::json!({ "view": "generator" }))
        .await;
    assert_eq!(bad_view["error"]["code"], -32602);

    client.kill().await;

    // Read-only proof: every HTTP request the server made was a GET,
    // one per daemon-backed tool (7 — switch_view makes none).
    let seen = methods.lock().unwrap().clone();
    assert_eq!(seen.len(), 7, "expected 7 daemon GETs, saw: {seen:?}");
    assert!(
        seen.iter().all(|m| m == "GET"),
        "non-GET request seen: {seen:?}"
    );
}

#[tokio::test]
async fn daemon_token_is_sent_as_bearer() {
    // One-shot mock that records the Authorization header it sees.
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen2 = seen.clone();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        use tokio::io::AsyncReadExt;
        let mut buf = [0u8; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let auth = req
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
            .unwrap_or("")
            .to_string();
        seen2.lock().unwrap().push(auth);
        let body = r#"{"stale":false,"age_seconds":1}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });

    let bin = env!("CARGO_BIN_EXE_opensolarpi-mcp-server");
    let mut child = Command::new(bin)
        .arg("--daemon-url")
        .arg(format!("http://{addr}"))
        .arg("--daemon-token")
        .arg("test-token-123")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"get_metrics\",\"arguments\":{}}}\n")
        .await
        .unwrap();
    stdin.flush().await.unwrap();
    let mut out = String::new();
    stdout.read_line(&mut out).await.unwrap();
    let resp: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(resp["result"]["isError"].is_null(), "{resp}");
    let _ = child.kill().await;
    let _ = child.wait().await;
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        ["authorization: Bearer test-token-123"]
    );
}

#[tokio::test]
async fn stale_metrics_are_flagged_not_read_as_live() {
    let methods: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    // Reuse the mock but override metrics to a stale payload: spin a
    // second listener on the same helper by serving a stale variant.
    // Simpler: point the server at a one-shot mock built inline.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            let methods = methods.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut buf = [0u8; 4096];
                let n = match sock.read(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let method = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                methods.lock().unwrap().push(method);
                let body = r#"{"stale":true,"age_seconds":120,"site_id":"test-site","totals":{"pv_power_w":0.0}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let mut client = McpClient::spawn(&format!("http://{addr}")).await;
    let _ = client.request("initialize", serde_json::json!({})).await;
    let metrics = tool_text(&client.call_tool("get_metrics", serde_json::json!({})).await);
    assert!(metrics.contains("STALE DATA"), "{metrics}");
    assert!(metrics.contains("120 seconds"), "{metrics}");
    client.kill().await;
}
