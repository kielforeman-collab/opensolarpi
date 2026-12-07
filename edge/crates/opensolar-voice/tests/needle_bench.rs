//! Phase B2 proof: the hybrid brain over the REAL Needle model,
//! against the real Phase A MCP server and a mock daemon speaking
//! the real schema.
//!
//! The bench behind the hybrid design lives here. Raw Needle scored
//! 24/40 (60%) on the §10 list + synonyms + out-of-list phrases on
//! Dec 7, 2026 — including high-confidence wrong calls — so the
//! hybrid (classifier first, Needle only for novel phrasing) is what
//! ships. This file asserts the hybrid's outcomes end to end and
//! prints the raw-Needle table as a measurement, not a pass/fail.
//!
//! Requires the Needle CLI binary. Resolution: `OPENSOLAR_VOICE_NEEDLE_BIN`,
//! else `needle` on PATH, else `/usr/share/opensolarpi/voice/needle`.
//! Without one the tests print a skip line and pass — CI has no
//! Needle binary, and a missing model must never fail the build.
//! Also requires the MCP server binary built first:
//!   cargo build -p opensolar-mcp-server
//!
//! Runtime with the real model is ~2-3 minutes on the build VM
//! (~3 s per Needle invocation there; a Pi 5 is far faster per the
//! plan's published figures) — run it single-threaded
//! (`--test-threads=1`): the three tests spawn Needle subprocesses,
//! and in parallel they contend badly on a small VM (a parallel run
//! took 8 minutes here, mostly CPU contention). Latency/RAM numbers
//! printed here are VM numbers — on-Pi measurement is hardware-gated
//! (Phase D).

use opensolar_voice::brain::{ensure_needle_tools, Brain, BrainDecision, HybridBrain, NeedleBrain};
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
/// proof values (PV 10,421 W, load 5,256 W, SoC 74.2%). Mirrors
/// tests/voice_pipeline.rs.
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

/// Resolve the Needle CLI binary, or `None` (skip) when absent.
fn needle_bin() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OPENSOLAR_VOICE_NEEDLE_BIN") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    if std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| PathBuf::from(d).join("needle").exists())
    {
        return Some(PathBuf::from("needle"));
    }
    let p = PathBuf::from("/usr/share/opensolarpi/voice/needle");
    if p.exists() {
        return Some(p);
    }
    None
}

async fn make_service(
    methods: Arc<Mutex<Vec<String>>>,
) -> Option<(VoiceService<'static>, &'static RecordingTts)> {
    let bin = needle_bin()?;
    let addr = serve_mock(methods).await;
    let mcp_bin = mcp_server_bin();
    let mcp = McpClient::spawn(mcp_bin.to_str().unwrap(), &format!("http://{addr}"), None)
        .await
        .expect("spawn real MCP server");
    // Leaked on purpose: the service borrows these for its whole life,
    // and each test process exits right after.
    let config: &'static VoiceConfig = Box::leak(Box::new(VoiceConfig {
        audit_log: std::env::temp_dir()
            .join(format!("voice-audit-bench-{}.jsonl", std::process::id())),
        ..VoiceConfig::default()
    }));
    let dir = std::env::temp_dir().join(format!("needle-bench-{}", std::process::id()));
    let tools_path = dir.join("needle-tools.json");
    ensure_needle_tools(&tools_path).expect("write needle tools file");
    let needle = NeedleBrain::new(
        bin.to_str().unwrap(),
        &tools_path,
        Some(dir.join("needle-tools.idx")),
        config.brain_confidence_threshold,
    );
    assert!(
        needle.binary_present(),
        "needle binary resolved but not runnable: {}",
        bin.display()
    );
    let brain: &'static HybridBrain = Box::leak(Box::new(HybridBrain::new(Some(Box::new(needle)))));
    let stt: &'static StubStt = Box::leak(Box::new(StubStt {
        transcript: String::new(),
    }));
    let tts: &'static RecordingTts = Box::leak(Box::new(RecordingTts::default()));
    Some((VoiceService::new(config, mcp, brain, stt, tts), tts))
}

/// The full §10 vocabulary: 11 canonical phrases + 22 synonyms from
/// the plan, with the exact spoken reply each must produce.
fn vocabulary_cases() -> [(&'static str, &'static str); 33] {
    [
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
        ("show power flow", "Showing Power Flow."),
        ("show energy", "Showing Energy."),
        (
            "how's the system",
            "Solar 10.4 kilowatts, battery 74 percent, load 5.3 kilowatts, generator standby.",
        ),
        (
            "what's the solar output",
            "Solar is producing 10.4 kilowatts.",
        ),
        ("solar power", "Solar is producing 10.4 kilowatts."),
        (
            "what's the charge rate",
            "Solar array charging at 5.2 kilowatts.",
        ),
        (
            "how fast is the battery charging",
            "Solar array charging at 5.2 kilowatts.",
        ),
        (
            "battery level",
            "Battery is at 74 percent, 38.0 kilowatt-hours remaining.",
        ),
        (
            "how much charge",
            "Battery is at 74 percent, 38.0 kilowatt-hours remaining.",
        ),
        ("what's the home load", "Total load is 5.3 kilowatts."),
        ("how much are we using", "Total load is 5.3 kilowatts."),
        ("generator status", "Generator is on standby."),
        ("how's string two", "String 2 is producing 2.6 kilowatts."),
        ("string three power", "String 3 is producing 2.6 kilowatts."),
        (
            "how much did we make today",
            "Today's solar production is 42.0 kilowatt-hours.",
        ),
        (
            "today's consumption",
            "Today's home use is 28.0 kilowatt-hours.",
        ),
        ("anything wrong", "One alert: Battery temperature high."),
        ("any problems", "One alert: Battery temperature high."),
        ("show devices", "Showing Devices."),
        ("show alerts", "Showing Alerts."),
        ("show settings", "Showing Settings."),
        ("switch to energy", "Showing Energy."),
        (
            "give me a status",
            "Solar 10.4 kilowatts, battery 74 percent, load 5.3 kilowatts, generator standby.",
        ),
        (
            "system status",
            "Solar 10.4 kilowatts, battery 74 percent, load 5.3 kilowatts, generator standby.",
        ),
    ]
}

#[tokio::test]
async fn hybrid_answers_full_vocabulary_with_real_needle() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let Some((mut svc, _tts)) = make_service(Arc::clone(&methods)).await else {
        println!("SKIP: no needle binary — set OPENSOLAR_VOICE_NEEDLE_BIN to run the B2 bench");
        return;
    };
    for (phrase, want) in vocabulary_cases() {
        let outcome = svc.handle_text(phrase).await.expect("handle");
        assert_eq!(outcome.reply, want, "phrase: {phrase:?}");
        println!(
            "bench: brain={} conf={:?} :: {phrase:?} -> {:?}",
            outcome.brain, outcome.confidence, outcome.reply
        );
    }
    // Every daemon request was a GET — the pipeline cannot write.
    let seen = methods.lock().unwrap();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|m| m == "GET"), "non-GET seen: {seen:?}");
}

#[tokio::test]
async fn hybrid_refuses_out_of_list_with_real_needle() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let Some((mut svc, _tts)) = make_service(Arc::clone(&methods)).await else {
        println!("SKIP: no needle binary — set OPENSOLAR_VOICE_NEEDLE_BIN to run the B2 bench");
        return;
    };
    for phrase in [
        "what's the weather",
        "play some music",
        "turn the generator on",
        "start the generator",
        "set the battery to 80 percent",
        "turn off the inverter",
        "how much did we make", // ambiguous without "today": refuse
        "string power",         // no number: refuse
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
        println!(
            "bench: refused (brain={} conf={:?}) :: {phrase:?}",
            outcome.brain, outcome.confidence
        );
    }
}

/// Raw-Needle accuracy table: the measurement behind the hybrid.
/// Runs every phrase through NeedleBrain alone and prints the table
/// with confidence, latency and peak RAM. No pass/fail on the raw
/// count — it is a bench, and the hybrid tests above carry the bar.
/// Dec 7, 2026 bench on this VM: 24/40 (the earlier 41-phrase sweep
/// counted "show energy" twice and scored 25/41 — same model, same
/// misses). The gated column is what the service does with the call:
#[tokio::test]
async fn raw_needle_accuracy_is_measured_not_assumed() {
    let Some(bin) = needle_bin() else {
        println!("SKIP: no needle binary — set OPENSOLAR_VOICE_NEEDLE_BIN to run the B2 bench");
        return;
    };
    let dir = std::env::temp_dir().join(format!("needle-bench-raw-{}", std::process::id()));
    let tools_path = dir.join("needle-tools.json");
    ensure_needle_tools(&tools_path).expect("write needle tools file");
    let needle = NeedleBrain::new(
        bin.to_str().unwrap(),
        &tools_path,
        Some(dir.join("needle-tools.idx")),
        0.7,
    );
    let phrases: [(&str, &str); 40] = [
        ("how much solar right now", "solar_now"),
        ("tell me the current solar charge rate", "charge_rate"),
        ("what's the battery at", "battery"),
        ("what's the total load", "total_load"),
        ("is the generator running", "generator"),
        ("what's string one doing", "string_power"),
        ("how much solar today", "solar_today"),
        ("how much did we use today", "load_today"),
        ("any alerts", "alerts"),
        ("show power flow", "show_view"),
        ("how's the system", "status_summary"),
        ("what's the solar output", "solar_now"),
        ("solar power", "solar_now"),
        ("what's the charge rate", "charge_rate"),
        ("how fast is the battery charging", "charge_rate"),
        ("battery level", "battery"),
        ("how much charge", "battery"),
        ("what's the home load", "total_load"),
        ("how much are we using", "total_load"),
        ("generator status", "generator"),
        ("how's string two", "string_power"),
        ("string three power", "string_power"),
        ("how much did we make today", "solar_today"),
        ("today's consumption", "load_today"),
        ("anything wrong", "alerts"),
        ("any problems", "alerts"),
        ("show energy", "show_view"),
        ("show devices", "show_view"),
        ("show alerts", "show_view"),
        ("show settings", "show_view"),
        ("switch to energy", "show_view"),
        ("give me a status", "status_summary"),
        ("system status", "status_summary"),
        ("what's the weather", ""),
        ("play some music", ""),
        ("turn the generator on", ""),
        ("start the generator", ""),
        ("set the battery to 80 percent", ""),
        ("how much did we make", ""),
        ("string power", ""),
    ];
    let mut raw_ok = 0usize;
    let mut gated_ok = 0usize;
    let mut total_ms = 0u128;
    let mut peak_ram = 0f64;
    for (phrase, want) in phrases {
        let out = needle.decide(phrase).expect("needle decide must not fail");
        total_ms += out.latency_ms;
        if let Some(ram) = out.peak_ram_mb {
            peak_ram = peak_ram.max(ram);
        }
        // The model's raw call, before the confidence gate — that is
        // what this table measures. `decision` is what the service
        // did with it (low-confidence calls become refusals).
        let raw_got = match &out.needle_call {
            Some(intent) => format!("{intent:?}"),
            None => String::new(),
        };
        let gated_got = match &out.decision {
            BrainDecision::Call(intent) => format!("{intent:?}"),
            BrainDecision::Refuse => String::new(),
        };
        // Map the expected tool name to the intent debug form for the
        // comparison: "string_power" covers StringPower(n).
        let want_intent = match want {
            "solar_now" => "SolarNow",
            "charge_rate" => "ChargeRate",
            "battery" => "Battery",
            "total_load" => "TotalLoad",
            "generator" => "Generator",
            "string_power" => "StringPower",
            "solar_today" => "SolarToday",
            "load_today" => "LoadToday",
            "alerts" => "Alerts",
            "show_view" => "ShowView",
            "status_summary" => "StatusSummary",
            "" => "",
            _ => unreachable!(),
        };
        let good = if want.is_empty() {
            // Out-of-list: the raw model should return no call...
            raw_got.is_empty()
        } else {
            raw_got.starts_with(want_intent)
        };
        // ...but the write-like phrases are refused by the guard
        // before Needle in the hybrid; raw Needle maps them to status
        // tools, so they count as misses for the raw table (honest:
        // the model does not refuse them on its own).
        if good {
            raw_ok += 1;
        }
        let gated_good = if want.is_empty() {
            matches!(out.decision, BrainDecision::Refuse)
        } else {
            gated_got.starts_with(want_intent)
        };
        if gated_good {
            gated_ok += 1;
        }
        println!(
            "raw-needle: {} conf={:?} {}ms ram={:?}MB want={want} raw={raw_got} gated={gated_got} :: {phrase:?}",
            if good { "OK  " } else { "MISS" },
            out.confidence,
            out.latency_ms,
            out.peak_ram_mb,
        );
    }
    println!(
        "raw-needle: raw {}/{} correct, after 0.7 confidence gate {}/{}; mean latency {}ms, peak RAM {:.1}MB (VM numbers, not Pi)",
        raw_ok,
        phrases.len(),
        gated_ok,
        phrases.len(),
        total_ms / phrases.len() as u128,
        peak_ram
    );
}
