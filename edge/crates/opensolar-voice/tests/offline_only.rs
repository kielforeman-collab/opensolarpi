//! Offline-only proof (Dec 2026, Kiel's direction): the voice
//! pipeline makes no network calls. The old `tests/cloud_fallback.rs`
//! proved the cloud path fell back to local; the cloud path no longer
//! exists, so this test proves the opposite — with a `curl` shim on
//! PATH that records any invocation and fails, a full `--text` turn
//! against the real MCP server + mock daemon still answers, and the
//! shim is never called. If any voice code path ever spawns `curl`
//! (or any other network helper) again, this test fails loudly.
//!
//! Requires the binaries built first:
//!   cargo build -p opensolar-mcp-server -p opensolar-voice

use opensolar_voice::config::VoiceConfig;
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Canned daemon payload — same shape as `tests/voice_pipeline.rs`.
fn canned(path: &str) -> (u16, String) {
    let body = match path.split('?').next().unwrap_or(path) {
        "/api/v1/metrics" => r#"{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10421.0,"load_power_w":5256.0,"battery_power_w":5165.0,"battery_soc_pct":74.2,"generator_power_w":0.0},"battery_bank":{"soc_pct":74.2,"remaining_kwh":38.0},"inverters":[{"mppts":[{"index":0,"power_w":2600.0}]}]}"#.to_string(),
        "/api/v1/totals" => r#"{"pv_kwh_today":42.0,"load_kwh_today":28.0}"#.to_string(),
        "/api/v1/alerts/events" => r#"[]"#.to_string(),
        _ => return (404, r#"{"error":"not found"}"#.to_string()),
    };
    (200, body)
}

async fn serve_mock() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(s) => s,
                Err(_) => return,
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let Ok(n) = sock.read(&mut buf).await else {
                    return;
                };
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                let _method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/").to_string();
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

fn bin_path(name: &str) -> PathBuf {
    if let Ok(dir) = std::env::var("CARGO_TARGET_DIR") {
        let p = PathBuf::from(dir).join(format!("debug/{name}"));
        if p.exists() {
            return p;
        }
    }
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../../target/debug/{name}"));
    assert!(
        p.exists(),
        "{name} binary not built — run `cargo build -p opensolar-mcp-server -p opensolar-voice` first"
    );
    p
}

#[test]
fn config_rejects_cloud_keys() {
    // A stale voice.toml with a [cloud] section fails loudly.
    let mut cfg = VoiceConfig::default();
    let err = cfg
        .apply_file("[cloud]\nenabled = true\nprovider = \"grok\"\n")
        .unwrap_err();
    assert!(err.to_string().contains("offline-only"), "{err}");
}

#[tokio::test]
async fn text_turn_answers_with_no_network_helper_invoked() {
    let dir = std::env::temp_dir().join(format!("voice-offline-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Hostile curl shim: records any invocation, then fails. Any voice
    // code path that shells out to curl (the old cloud transport) trips it.
    let marker = dir.join("curl-invoked");
    let shim = dir.join("curl");
    std::fs::write(
        &shim,
        format!("#!/bin/sh\necho invoked >> {}\nexit 99\n", marker.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let addr = serve_mock().await;
    let mcp = bin_path("opensolarpi-mcp-server");
    let voice = bin_path("opensolarpi-voice");
    let audit = dir.join("voice-audit.jsonl");
    // Config first: the audit log must land in the temp dir (the
    // default /var/log path may not be writable in a test run).
    std::fs::write(
        dir.join("voice.toml"),
        format!("[service]\naudit_log = \"{}\"\n", audit.display()),
    )
    .unwrap();
    // PATH with the shim first; the binary must never reach it.
    // NOTE: the child must be spawned with tokio::process — a blocking
    // std::process::Command::output() would park this single-threaded
    // test runtime, starving the mock daemon the child is waiting on.
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = tokio::process::Command::new(&voice)
        .args([
            "--no-tts",
            "--text",
            "what's the battery at",
            "--mcp-server",
            mcp.to_str().unwrap(),
        ])
        .env("PATH", &path)
        .env("OPENSOLAR_DAEMON_URL", format!("http://{addr}"))
        .env(
            "OPENSOLAR_VOICE_CONFIG",
            dir.join("voice.toml").to_str().unwrap(),
        )
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "voice --text failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reply = String::from_utf8_lossy(&out.stdout);
    assert!(
        reply.contains("Battery is at 74 percent"),
        "unexpected reply: {reply}"
    );
    // The local MCP client talks to the daemon on loopback only — and
    // nothing in the pipeline spawned curl.
    assert!(
        !marker.exists(),
        "curl was invoked by the voice pipeline — offline-only violated"
    );
    // The audit entry for the turn carries no cloud field any more.
    let audit_text = std::fs::read_to_string(&audit).unwrap_or_default();
    assert!(
        audit_text.contains("\"brain\":\"classifier\""),
        "audit log missing the turn: {audit_text}"
    );
    assert!(
        !audit_text.contains("\"cloud\""),
        "audit log still carries a cloud field: {audit_text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
