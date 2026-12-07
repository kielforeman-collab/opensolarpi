//! End-to-end proof for Phase B1: the voice pipeline over the real
//! Phase A MCP server against a mock daemon speaking the real schema.
//! Every §10 command is handled and its spoken reply asserted; out-of
//! -list speech is refused with no tool call; stale data is announced
//! as stale; every daemon request is a GET.
//!
//! Requires the MCP server binary built first:
//!   cargo build -p opensolar-mcp-server

use opensolar_voice::brain::ClassifierBrain;
use opensolar_voice::config::VoiceConfig;
use opensolar_voice::intent::Intent;
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::VoiceService;
use opensolar_voice::stt::StubStt;
use opensolar_voice::tts::RecordingTts;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Canned daemon payload per path — shaped like the real daemon
/// (telemetry.rs SiteSnapshot / AlertEventRecord), with the Phase A
/// proof values (PV 10,421 W, load 5,256 W, SoC 74.2%).
fn canned(path: &str, stale: bool) -> (u16, String) {
    let body = match path.split('?').next().unwrap_or(path) {
        "/api/v1/metrics" => {
            if stale {
                r#"{"stale":true,"age_seconds":42,"totals":{"pv_power_w":10421.0,"load_power_w":5256.0,"battery_power_w":5165.0,"battery_soc_pct":74.2,"generator_power_w":0.0},"battery_bank":{"soc_pct":74.2,"remaining_kwh":38.0},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2600.0},{"index":2,"power_w":2600.0},{"index":3,"power_w":2621.0}],"gen_power_w":0.0}]}"#.to_string()
            } else {
                r#"{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10421.0,"load_power_w":5256.0,"battery_power_w":5165.0,"battery_soc_pct":74.2,"generator_power_w":0.0,"pv_energy_today_kwh":42.0,"load_energy_today_kwh":28.0},"battery_bank":{"soc_pct":74.2,"remaining_kwh":38.0},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2600.0},{"index":2,"power_w":2600.0},{"index":3,"power_w":2621.0}],"gen_power_w":0.0}]}"#.to_string()
            }
        }
        "/api/v1/totals" => r#"{"pv_kwh_today":42.0,"load_kwh_today":28.0}"#.to_string(),
        "/api/v1/history" => r#"{"points":[]}"#.to_string(),
        "/api/v1/forecast" => r#"{"pv_kwh_tomorrow":38.5}"#.to_string(),
        "/api/v1/settings" => r#"{"site_name":"Test Site"}"#.to_string(),
        "/api/v1/alerts/events" => r#"[{"id":1,"severity":"warning","title":"Battery temperature high","message":"pack 3 at 41 C","resolved":false}]"#.to_string(),
        "/api/v1/sys/status" => r#"{"uptime_seconds":3600,"cpu_usage_pct":4.2}"#.to_string(),
        _ => return (404, r#"{"error":"not found"}"#.to_string()),
    };
    (200, body)
}

async fn serve_mock(methods: Arc<Mutex<Vec<String>>>, stale: bool) -> std::net::SocketAddr {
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
                let mut buf = [0u8; 8192];
                let n = match sock.read(&mut buf).await {
                    Ok(n) => n,
                    Err(_) => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("/").to_string();
                methods.lock().unwrap().push(method);
                let (status, body) = canned(&path, stale);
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

async fn make_service(
    stale: bool,
    methods: Arc<Mutex<Vec<String>>>,
) -> (VoiceService<'static>, &'static RecordingTts) {
    let addr = serve_mock(methods, stale).await;
    let bin = mcp_server_bin();
    let mcp = McpClient::spawn(bin.to_str().unwrap(), &format!("http://{addr}"), None)
        .await
        .expect("spawn real MCP server");
    // Leaked on purpose: the service borrows these for its whole life,
    // and each test process exits right after.
    let config: &'static VoiceConfig = Box::leak(Box::new(VoiceConfig {
        audit_log: std::env::temp_dir()
            .join(format!("voice-audit-test-{}.jsonl", std::process::id())),
        ..VoiceConfig::default()
    }));
    let stt: &'static StubStt = Box::leak(Box::new(StubStt {
        transcript: String::new(),
    }));
    let tts: &'static RecordingTts = Box::leak(Box::new(RecordingTts::default()));
    // The §10 commands are all classifier-matched, so the classifier
    // brain is the deterministic path here; the Needle bench
    // (tests/needle_bench.rs) covers the hybrid + real model.
    let brain: &'static ClassifierBrain = Box::leak(Box::new(ClassifierBrain));
    (VoiceService::new(config, mcp, brain, stt, tts), tts)
}

#[tokio::test]
async fn all_eleven_commands_answer_live_values() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, tts) = make_service(false, Arc::clone(&methods)).await;
    let cases = [
        (
            "how much solar right now",
            "Solar is producing 10.4 kilowatts.",
        ),
        (
            "tell me the current solar charge rate",
            "Solar array charging at 5.2 kilowatts.",
        ),
        (
            "what's the battery at",
            "Battery is at 74 percent, 38.0 kilowatt-hours remaining.",
        ),
        ("what's the total load", "Total load is 5.3 kilowatts."),
        ("is the generator running", "Generator is on standby."),
        (
            "what's string one doing",
            "String 1 is producing 2.6 kilowatts.",
        ),
        (
            "how much solar today",
            "Today's solar production is 42.0 kilowatt-hours.",
        ),
        (
            "how much did we use today",
            "Today's home use is 28.0 kilowatt-hours.",
        ),
        ("any alerts", "One alert: Battery temperature high."),
        ("show energy", "Showing Energy."),
        (
            "how's the system",
            "Solar 10.4 kilowatts, battery 74 percent, load 5.3 kilowatts, generator standby.",
        ),
    ];
    for (phrase, want) in cases {
        let outcome = svc.handle_text(phrase).await.expect("handle");
        assert_eq!(outcome.reply, want, "phrase: {phrase:?}");
    }
    // Every daemon request was a GET — the pipeline cannot write.
    let seen = methods.lock().unwrap();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|m| m == "GET"), "non-GET seen: {seen:?}");
    // And every reply was "spoken" through TTS, one per command.
    assert_eq!(tts.spoken().len(), 11);
}

#[tokio::test]
async fn out_of_list_is_refused_with_no_tool_call() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, _tts) = make_service(false, Arc::clone(&methods)).await;
    for phrase in [
        "turn the generator on",
        "start the generator",
        "set the battery to 80 percent",
        "what's the weather",
    ] {
        let before = methods.lock().unwrap().len();
        let outcome = svc.handle_text(phrase).await.expect("handle");
        assert_eq!(outcome.intent, Intent::Unknown, "phrase: {phrase:?}");
        assert_eq!(outcome.reply, "I can't do that.", "phrase: {phrase:?}");
        assert_eq!(
            methods.lock().unwrap().len(),
            before,
            "refused command still called a tool: {phrase:?}"
        );
    }
}

#[tokio::test]
async fn stale_data_is_announced_not_read() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, _tts) = make_service(true, Arc::clone(&methods)).await;
    let outcome = svc
        .handle_text("how much solar right now")
        .await
        .expect("handle");
    assert!(outcome.reply.contains("stale"), "{}", outcome.reply);
    assert!(
        !outcome.reply.contains("10.4"),
        "frozen number leaked: {}",
        outcome.reply
    );
}
