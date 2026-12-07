//! End-to-end proof for Phase B3: the cloud brain + cloud TTS with
//! local fallback, against a mock OpenAI-compatible server and the
//! real Phase A MCP server.
//!
//! The plan's proof (§8 B3): online → cloud answers; pull the network
//! → the same commands are answered locally, no restart. The mock
//! server stands in for a cloud provider (no real API key exists in
//! the VM); the fallback paths are the same code the real provider
//! would hit.
//!
//! Requires the MCP server binary built first:
//!   cargo build -p opensolar-mcp-server

use opensolar_voice::brain::{Brain, BrainDecision, BrainOutcome, HybridBrain};
use opensolar_voice::cloud::{cloud_tts_provider, CloudBrain, ConnectivityMonitor};
use opensolar_voice::config::{SecretString, VoiceConfig};
use opensolar_voice::intent::Intent;
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::VoiceService;
use opensolar_voice::stt::StubStt;
use opensolar_voice::tts::{CloudTts, RecordingTts, TtsEngine};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

// ---------------------------------------------------------------- mock cloud
// A tiny OpenAI-compatible server: HEAD / (connectivity), POST
// /v1/chat/completions (tool call for the battery), POST
// /v1/audio/speech (raw MP3 bytes). Records every request line +
// body so tests can assert on what the client sent (and that the
// API key never appears in a body).

struct MockCloud {
    addr: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<(String, String)>>>,
    task: JoinHandle<()>,
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    // Read until the header terminator, then exactly Content-Length.
    loop {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 65536 {
            return None;
        }
    }
    let head_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut content_length = 0usize;
    let mut expect_continue = false;
    for line in head.lines().skip(1) {
        let l = line.to_lowercase();
        if let Some(v) = l.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
        if l.contains("expect: 100-continue") {
            expect_continue = true;
        }
    }
    if expect_continue {
        let _ = sock.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await;
    }
    while buf.len() < head_end + content_length {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let body = buf[head_end..head_end + content_length.min(buf.len() - head_end)].to_vec();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("").to_string();
    Some((request_line, head, body))
}

async fn serve_mock_cloud() -> MockCloud {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let rec = Arc::clone(&requests);
    let task = tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            let rec = Arc::clone(&rec);
            tokio::spawn(async move {
                let Some((request_line, _head, body)) = read_http_request(&mut sock).await else {
                    return;
                };
                rec.lock().unwrap().push((
                    request_line.clone(),
                    String::from_utf8_lossy(&body).to_string(),
                ));
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let (status, content_type, resp_body): (u16, &str, Vec<u8>) = match (method, path) {
                    ("HEAD", _) | ("GET", _) => (200, "text/plain", Vec::new()),
                    ("POST", "/v1/chat/completions") => {
                        let json = serde_json::json!({
                            "choices": [{"message": {"role": "assistant", "content": null,
                                "tool_calls": [{"id": "call_1", "type": "function",
                                    "function": {"name": "battery", "arguments": "{}"}}]}}]
                        });
                        (200, "application/json", json.to_string().into_bytes())
                    }
                    ("POST", "/v1/audio/speech") => (200, "audio/mpeg", b"FAKE-MP3-BYTES".to_vec()),
                    _ => (
                        404,
                        "application/json",
                        br#"{"error":"not found"}"#.to_vec(),
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    resp_body.len()
                );
                let mut out = resp.into_bytes();
                out.extend_from_slice(&resp_body);
                let _ = sock.write_all(&out).await;
            });
        }
    });
    MockCloud {
        addr,
        requests,
        task,
    }
}

// ------------------------------------------------------------- mock daemon
// Same canned daemon as tests/voice_pipeline.rs (real schema, Phase A
// proof values: PV 10,421 W, load 5,256 W, SoC 74.2%).

fn canned_daemon(path: &str) -> (u16, String) {
    let body = match path.split('?').next().unwrap_or(path) {
        "/api/v1/metrics" => r#"{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10421.0,"load_power_w":5256.0,"battery_power_w":5165.0,"battery_soc_pct":74.2,"generator_power_w":0.0,"pv_energy_today_kwh":42.0,"load_energy_today_kwh":28.0},"battery_bank":{"soc_pct":74.2,"remaining_kwh":38.0},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2600.0},{"index":2,"power_w":2600.0},{"index":3,"power_w":2621.0}],"gen_power_w":0.0}]}"#.to_string(),
        "/api/v1/totals" => r#"{"pv_kwh_today":42.0,"load_kwh_today":28.0}"#.to_string(),
        "/api/v1/history" => r#"{"points":[]}"#.to_string(),
        "/api/v1/forecast" => r#"{"pv_kwh_tomorrow":38.5}"#.to_string(),
        "/api/v1/settings" => r#"{"site_name":"Test Site"}"#.to_string(),
        "/api/v1/alerts/events" => r#"[]"#.to_string(),
        "/api/v1/sys/status" => r#"{"uptime_seconds":3600,"cpu_usage_pct":4.2}"#.to_string(),
        _ => return (404, r#"{"error":"not found"}"#.to_string()),
    };
    (200, body)
}

async fn serve_mock_daemon() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => return,
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = match sock.read(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                let _method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/").to_string();
                let (status, body) = canned_daemon(&path);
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

fn mcp_server_bin() -> PathBuf {
    if let Ok(dir) = std::env::var("CARGO_TARGET_DIR") {
        let p = PathBuf::from(dir).join("debug/opensolarpi-mcp-server");
        if p.exists() {
            return p;
        }
    }
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/debug/opensolarpi-mcp-server");
    assert!(
        p.exists(),
        "MCP server binary not built — run `cargo build -p opensolar-mcp-server` first"
    );
    p
}

/// Local brain stub used as the fallback: answers Battery instantly,
/// so the only difference between the online and offline runs is
/// which brain decided (the LOCAL/CLOUD chip), not the reply.
struct LocalStub;
impl Brain for LocalStub {
    fn decide(&self, _t: &str) -> anyhow::Result<BrainOutcome> {
        Ok(BrainOutcome::call(Intent::Battery, "needle", 1))
    }
    fn describe(&self) -> String {
        "local stub".to_string()
    }
}

fn cloud_brain_for(mock: &MockCloud) -> CloudBrain {
    CloudBrain::new(
        "openai",
        &format!("http://{}/v1", mock.addr),
        "gpt-4o-mini",
        Some(SecretString::new("sk-test-key".to_string())),
        5,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cloud_brain_answers_novel_phrasing() {
    let mock = serve_mock_cloud().await;
    let monitor = ConnectivityMonitor::new(format!("http://{}/", mock.addr), 3600);
    monitor.set_for_test(true);
    let brain = HybridBrain::with_cloud(None, Box::new(cloud_brain_for(&mock)), monitor);
    // "how full is the power wall" is novel phrasing: the classifier
    // cannot match it, so it reaches the cloud model. `decide` blocks
    // on the curl subprocess, so it runs on a blocking thread — the
    // mock server needs a runtime worker while it waits.
    let out = tokio::task::spawn_blocking(move || brain.decide("how full is the power wall"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out.decision, BrainDecision::Call(Intent::Battery));
    assert!(out.cloud, "cloud flag must be set");
    assert_eq!(out.brain, "cloud-openai");
    // The cloud request carried the transcript and all 11 tools, and
    // the key never appeared in a request body.
    let seen = mock.requests.lock().unwrap();
    let chat = seen
        .iter()
        .find(|(line, _)| line.contains("POST /v1/chat/completions"))
        .expect("no chat request recorded");
    assert!(chat.1.contains("how full is the power wall"), "{}", chat.1);
    assert!(chat.1.contains("solar_now"), "{}", chat.1);
    assert!(!chat.1.contains("sk-test-key"), "key leaked into body");
    mock.task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cloud_failure_falls_back_to_local_without_restart() {
    // No server on this port: the cloud call fails, the local brain
    // answers the same phrase instead.
    let monitor = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
    monitor.set_for_test(true);
    let brain = HybridBrain::with_cloud(
        Some(Box::new(LocalStub)),
        Box::new(CloudBrain::new(
            "openai",
            "http://127.0.0.1:1/v1",
            "gpt-4o-mini",
            Some(SecretString::new("sk-test-key".to_string())),
            1,
        )),
        monitor,
    );
    let out = tokio::task::spawn_blocking(move || brain.decide("how full is the power wall"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out.decision, BrainDecision::Call(Intent::Battery));
    assert!(!out.cloud);
    assert_eq!(out.brain, "needle");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pipeline_online_cloud_then_offline_local_same_reply() {
    let mock = serve_mock_cloud().await;
    let daemon_addr = serve_mock_daemon().await;
    let bin = mcp_server_bin();
    let mcp = McpClient::spawn(
        bin.to_str().unwrap(),
        &format!("http://{daemon_addr}"),
        None,
    )
    .await
    .expect("spawn real MCP server");
    let monitor = ConnectivityMonitor::new(format!("http://{}/", mock.addr), 3600);
    monitor.set_for_test(true);
    let brain = HybridBrain::with_cloud(
        Some(Box::new(LocalStub)),
        Box::new(cloud_brain_for(&mock)),
        monitor.clone(),
    );
    // Cloud TTS against the same mock server (player `true` exits 0,
    // so the audio path is exercised without a sound card).
    let recording = RecordingTts::default();
    let tts = CloudTts::new(
        cloud_tts_provider("openai").unwrap(),
        format!("http://{}/v1", mock.addr),
        "alloy".to_string(),
        Some(SecretString::new("sk-test-key".to_string())),
        5,
        monitor.clone(),
        Box::new(recording),
        "true".to_string(),
    );
    let config: &'static VoiceConfig = Box::leak(Box::new(VoiceConfig {
        audit_log: std::env::temp_dir()
            .join(format!("voice-cloud-audit-{}.jsonl", std::process::id())),
        ..VoiceConfig::default()
    }));
    let stt: &'static StubStt = Box::leak(Box::new(StubStt {
        transcript: String::new(),
    }));
    let brain: &'static HybridBrain = Box::leak(Box::new(brain));
    let tts: &'static CloudTts = Box::leak(Box::new(tts));
    let mut svc = VoiceService::new(config, mcp, brain, stt, tts);

    // Phase 1 — online: the cloud model decides, the cloud voice
    // speaks, the chip says CLOUD.
    let out = svc
        .handle_text("how full is the power wall")
        .await
        .expect("handle");
    assert_eq!(
        out.reply,
        "Battery is at 74 percent, 38.0 kilowatt-hours remaining."
    );
    assert!(out.cloud, "expected cloud brain while online");
    assert_eq!(tts.spoke_via(), "cloud-openai");

    // Pull the network: kill the mock provider, force the monitor to
    // re-check (it now sees the provider gone).
    mock.task.abort();
    monitor.invalidate();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Phase 2 — offline, same service, no restart: the local brain
    // answers the same phrase with the same reply, chip says LOCAL,
    // and the local voice speaks.
    let out = svc
        .handle_text("how full is the power wall")
        .await
        .expect("handle");
    assert_eq!(
        out.reply,
        "Battery is at 74 percent, 38.0 kilowatt-hours remaining."
    );
    assert!(!out.cloud, "expected local brain while offline");
    assert_eq!(tts.spoke_via(), "local");

    // The audit log recorded both runs with their chips.
    let audit = std::fs::read_to_string(&config.audit_log).unwrap();
    assert!(audit.contains("\"cloud\":true"), "{audit}");
    assert!(audit.contains("\"cloud\":false"), "{audit}");
    assert!(audit.contains("\"tts\":\"cloud-openai\""), "{audit}");
    assert!(audit.contains("\"tts\":\"local\""), "{audit}");
}
