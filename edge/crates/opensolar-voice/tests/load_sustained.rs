//! Phase D proof: the sustained load test (plan §8, Phase D).
//!
//! Goal: voice never starves the daemon. 120 commands back to back
//! through the real pipeline (classifier brain, real Phase A MCP
//! server, mock daemon with real-schema payloads) while a sampler
//! thread watches the process tree's RSS. The test asserts:
//!
//! * every command answered (no errors, no refusals for in-list
//!   commands), and every daemon request was a GET;
//! * peak tree RSS under the 20% hard cap — measured against the
//!   4 GB board's cap (the strictest tier), not just this machine's;
//! * no unbounded growth: RSS after the run within 32 MiB of RSS
//!   before it (the audit log rotates; nothing accumulates per
//!   command);
//! * the daemon path stays responsive: p95 command latency under 1 s.
//!
//! What this does NOT prove (honest gaps, see README): the
//! per-utterance subprocess stages (whisper.cpp, Needle, Piper) are
//! not in this loop — they run per utterance and exit, and their
//! peaks are bounded by the systemd cgroup cap, not by this test.
//! On-Pi latency/RAM is still hardware-gated (Phase D, mic hardware).

use opensolar_voice::answer::REFUSAL;
use opensolar_voice::brain::ClassifierBrain;
use opensolar_voice::config::VoiceConfig;
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::VoiceService;
use opensolar_voice::resources::{memory_cap_bytes, process_tree_rss_bytes, read_rss_bytes};
use opensolar_voice::stt::StubStt;
use opensolar_voice::tts::RecordingTts;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The 11 §10 commands, canonical phrasing (plan §10).
const COMMANDS: [&str; 11] = [
    "how much solar right now",
    "tell me the current solar charge rate",
    "what's the battery at",
    "what's the total load",
    "is the generator running",
    "what's string one doing",
    "how much solar today",
    "how much did we use today",
    "any alerts",
    "show power flow",
    "how's the system",
];

/// Canned daemon payload per path — shaped like the real daemon,
/// same values as the Phase B1 proof (PV 10,421 W, load 5,256 W,
/// SoC 74.2%).
fn canned(path: &str) -> (u16, String) {
    let body = match path.split('?').next().unwrap_or(path) {
        "/api/v1/metrics" => r#"{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10421.0,"load_power_w":5256.0,"battery_power_w":5165.0,"battery_soc_pct":74.2,"generator_power_w":0.0,"pv_energy_today_kwh":42.0,"load_energy_today_kwh":28.0},"battery_bank":{"soc_pct":74.2,"remaining_kwh":38.0},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2600.0},{"index":2,"power_w":2600.0},{"index":3,"power_w":2621.0}],"gen_power_w":0.0}]}"#.to_string(),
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
    methods: Arc<Mutex<Vec<String>>>,
) -> (VoiceService<'static>, &'static RecordingTts) {
    let addr = serve_mock(methods).await;
    let daemon_url = format!("http://{addr}");
    let bin = mcp_server_bin();
    let mcp = McpClient::spawn(bin.to_str().unwrap(), &daemon_url, None)
        .await
        .expect("spawn real MCP server");
    // Leaked on purpose: the service borrows these for its whole life,
    // and each test process exits right after. The MCP binary and the
    // daemon URL are the built path / mock address (not the bare name
    // and default URL) so `refresh_mcp` respawns the same server the
    // service started with — exactly as production does.
    let config: &'static VoiceConfig = Box::leak(Box::new(VoiceConfig {
        mcp_server_binary: bin.to_str().unwrap().to_string(),
        daemon_url,
        audit_log: std::env::temp_dir().join(format!(
            "voice-audit-load-test-{}.jsonl",
            std::process::id()
        )),
        ..VoiceConfig::default()
    }));
    let stt: &'static StubStt = Box::leak(Box::new(StubStt {
        transcript: String::new(),
    }));
    let tts: &'static RecordingTts = Box::leak(Box::new(RecordingTts::default()));
    let brain: &'static ClassifierBrain = Box::leak(Box::new(ClassifierBrain));
    (VoiceService::new(config, mcp, brain, stt, tts), tts)
}

/// Sample the process tree's RSS every 20 ms on a plain thread until
/// `stop` is set; returns the peak in bytes.
fn start_rss_sampler(stop: Arc<AtomicBool>) -> (std::thread::JoinHandle<u64>, Arc<AtomicU64>) {
    let peak = Arc::new(AtomicU64::new(0));
    let peak_clone = peak.clone();
    let pid = std::process::id();
    let handle = std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let rss = process_tree_rss_bytes(pid);
            peak_clone.fetch_max(rss, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(20));
        }
        peak_clone.load(Ordering::SeqCst)
    });
    (handle, peak)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sustained_commands_do_not_starve_daemon() {
    const N: usize = 120;
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, _tts) = make_service(methods.clone()).await;

    let start_rss = read_rss_bytes(std::process::id()).unwrap_or(0);
    let stop = Arc::new(AtomicBool::new(false));
    let (sampler, _peak) = start_rss_sampler(stop.clone());

    let mut latencies = Vec::with_capacity(N);
    let mut answered = 0usize;
    for i in 0..N {
        let cmd = COMMANDS[i % COMMANDS.len()];
        let t0 = Instant::now();
        let outcome = svc
            .handle_text(cmd)
            .await
            .unwrap_or_else(|e| panic!("command {i} ({cmd}) failed: {e}"));
        latencies.push(t0.elapsed());
        assert!(
            !outcome.reply.is_empty() && outcome.reply != REFUSAL,
            "command {i} ({cmd}) was refused or empty: {:?}",
            outcome.reply
        );
        answered += 1;
    }
    stop.store(true, Ordering::SeqCst);
    let peak_rss = sampler.join().unwrap();
    let end_rss = read_rss_bytes(std::process::id()).unwrap_or(0);

    assert_eq!(answered, N);
    // The daemon path stayed read-only: every request a GET.
    let seen = methods.lock().unwrap();
    assert!(
        !seen.is_empty() && seen.iter().all(|m| m == "GET"),
        "all daemon requests must be GETs, saw {seen:?}"
    );
    // Peak tree RSS under the 20% hard cap — against the 4 GB board's
    // cap (the strictest tier), not this machine's.
    let cap_4gb = memory_cap_bytes(4 * 1024 * 1024 * 1024);
    assert!(
        peak_rss < cap_4gb,
        "peak tree RSS {} MiB exceeds the 4 GB hard cap {} MiB",
        peak_rss / 1024 / 1024,
        cap_4gb / 1024 / 1024
    );
    // No unbounded growth across the run.
    let growth = end_rss.saturating_sub(start_rss);
    assert!(
        growth <= 32 * 1024 * 1024,
        "RSS grew by {} MiB over {N} commands (start {} MiB, end {} MiB) — something accumulates per command",
        growth / 1024 / 1024,
        start_rss / 1024 / 1024,
        end_rss / 1024 / 1024
    );
    // The daemon path stays responsive under load.
    latencies.sort();
    let p95 = latencies[(latencies.len() as f64 * 0.95) as usize];
    assert!(
        p95 < Duration::from_secs(1),
        "p95 command latency {p95:?} exceeds 1 s — the daemon path is starving"
    );
    eprintln!(
        "load: {N} commands, peak tree RSS {} MiB (4 GB cap {} MiB), RSS growth {} MiB, p95 latency {p95:?}",
        peak_rss / 1024 / 1024,
        cap_4gb / 1024 / 1024,
        growth / 1024 / 1024,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_recycle_keeps_answering() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, _tts) = make_service(methods).await;
    svc.refresh_mcp().await.expect("recycle must succeed");
    let outcome = svc.handle_text("what's the battery at").await.unwrap();
    assert!(
        outcome.reply.contains("74"),
        "recycled client must still answer: {:?}",
        outcome.reply
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mcp_recycle_failure_keeps_old_client() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let (mut svc, _tts) = make_service(methods).await;
    // Point the config at a binary that does not exist: the recycle
    // must fail, and the old client must keep working afterwards.
    let bad: &'static VoiceConfig = Box::leak(Box::new(VoiceConfig {
        mcp_server_binary: "/nonexistent/opensolarpi-mcp-server".to_string(),
        ..VoiceConfig::default()
    }));
    let good = svc.config;
    svc.config = bad;
    assert!(svc.refresh_mcp().await.is_err(), "bad binary must fail");
    svc.config = good;
    let outcome = svc.handle_text("what's the battery at").await.unwrap();
    assert!(
        outcome.reply.contains("74"),
        "old client must still answer after a failed recycle: {:?}",
        outcome.reply
    );
}
