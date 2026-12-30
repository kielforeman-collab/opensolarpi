//! Voice listener endpoints — offline-only.
//!
//! The browser title-bar listener and the egui listener talk to the
//! local voice pipeline through these routes. There is no network
//! egress anywhere in this path: a turn shells out to the local
//! `opensolarpi-voice` binary, which itself only reads the local MCP
//! server and the daemon's own GET endpoints (local Needle, local
//! TinyASR, local Piper — see `edge/crates/opensolar-voice`).
//!
//! Routes — all admin-gated by the auth middleware, like every other
//! `/api/v1/*` route (none of these is in `is_public_route`):
//! - `POST /api/v1/voice/turn` — raw WAV bytes in (16 kHz mono PCM,
//!   as captured by the browser's `getUserMedia` + WAV encoder),
//!   JSON `{transcript, reply, audio_base64?}` out. The reply audio
//!   is the local Piper synthesis of the reply; when no Piper voice
//!   model is installed the turn still succeeds as text only.
//! - `POST /api/v1/voice/text` — JSON `{text}` in (typed questions
//!   from the title-bar listener), same JSON out. Runs the binary's
//!   `--text` mode: no audio in, local classifier + Needle answer.
//! - `GET /api/v1/voice/status` — whether a `opensolarpi-voice
//!   listen` process is currently running on the Pi (the always-on
//!   wake-word listener) plus the last voice audit-log entry, so the
//!   title-bar listener can show the Pi listener state.
//!
//! Turns are serialized through `SharedState::voice_turn_lock`: the
//! voice binary, the MCP server and the microphone are single-user
//! resources, and two concurrent turns would interleave audio.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::state::SharedState;

/// Max voice-turn upload: 30 s of 16 kHz mono 16-bit PCM WAV is
/// ~960 KiB plus the header; 5 MiB leaves headroom and bounds the
/// memory a single turn can hold.
const MAX_TURN_BYTES: usize = 5 * 1024 * 1024;
/// Max typed question: the classifier + Needle answer one question,
/// not an essay.
const MAX_TEXT_CHARS: usize = 1_000;
/// A turn runs local TinyASR plus Needle and Piper; 120 s fails
/// closed rather than hanging the browser's fetch.
const TURN_TIMEOUT: Duration = Duration::from_secs(120);

/// Voice binary: env override for installs that keep it outside
/// PATH, else the binary name (resolved via PATH — the Pi image
/// installs it alongside the daemon).
fn voice_binary() -> String {
    if let Ok(b) = std::env::var("OPENSOLAR_VOICE_BINARY") {
        if !b.is_empty() {
            return b;
        }
    }
    // Installed layout first (the version dir is not on PATH), then
    // the bare name for dev installs.
    let installed = "/opt/opensolar/versions/current/opensolarpi-voice";
    if std::path::Path::new(installed).exists() {
        return installed.to_string();
    }
    "opensolarpi-voice".to_string()
}

/// Args every daemon-spawned turn gets: the same voice.toml the
/// systemd listener reads, when one exists — otherwise web turns
/// silently ran built-in defaults while the listener used the file.
fn config_args() -> Vec<String> {
    let path = std::env::var("OPENSOLAR_VOICE_CONFIG")
        .unwrap_or_else(|_| "/etc/opensolarpi/voice.toml".to_string());
    if std::path::Path::new(&path).exists() {
        vec!["--config".to_string(), path]
    } else {
        Vec::new()
    }
}

/// Audit-log path for `GET /api/v1/voice/status`: env override for
/// tests/dev, else the production path the voice service writes.
fn audit_log_path() -> PathBuf {
    std::env::var("OPENSOLAR_VOICE_AUDIT_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/var/lib/opensolarpi/voice-audit.jsonl"))
}

/// Run the voice binary once with the given args. Returns
/// `(stdout, stderr)`. A non-zero exit fails with the tail of
/// stderr; a spawn failure (binary missing) is a distinct error
/// string so the handler can answer 503.
async fn run_voice_once(binary: &str, args: &[String]) -> Result<(String, String), String> {
    // kill_on_drop (§3.7#3): on TURN_TIMEOUT the future is dropped;
    // without it the voice child keeps running (holding the mic /
    // MCP server) behind the next turn.
    let output = tokio::time::timeout(
        TURN_TIMEOUT,
        tokio::process::Command::new(binary)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "voice turn timed out".to_string())?
    .map_err(|e| format!("failed to run voice binary: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let tail: String = stderr
            .chars()
            .rev()
            .take(500)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(format!("voice binary exited {}: {}", output.status, tail));
    }
    Ok((stdout, stderr))
}

/// Run the voice binary with `--audio-out`. The binary prints the
/// text reply and treats reply audio as best-effort, so a Piper
/// failure still returns the answer (audio_base64 = None) and the
/// turn never runs twice. Returns `(stdout, stderr, audio_base64)`.
async fn run_voice_with_audio(
    binary: &str,
    base_args: Vec<String>,
    out_wav: &PathBuf,
) -> Result<(String, String, Option<String>), String> {
    let mut with_audio = base_args.clone();
    with_audio.push("--audio-out".to_string());
    with_audio.push(out_wav.to_string_lossy().into_owned());
    let (stdout, stderr) = run_voice_once(binary, &with_audio).await?;
    let audio = tokio::fs::read(out_wav).await.ok().map(|b| B64.encode(b));
    Ok((stdout, stderr, audio))
}

/// Whether an `opensolarpi-voice` listen process is running now
/// (listen is the no-args default; one-shot modes carry flags)
/// (the always-on wake-word listener). Linux-only: scans
/// `/proc/*/cmdline`; anywhere else, or when `/proc` is unreadable,
/// reports not listening rather than failing the status call.
fn listen_process_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    entries.flatten().any(|entry| {
        let Ok(cmdline) = std::fs::read(format!("{}/cmdline", entry.path().display())) else {
            return false;
        };
        let args: Vec<&str> = cmdline
            .split(|b| *b == 0)
            .filter_map(|p| std::str::from_utf8(p).ok())
            .filter(|p| !p.is_empty())
            .collect();
        let is_voice = args
            .first()
            .is_some_and(|a| a.rsplit('/').next() == Some("opensolarpi-voice"));
        let one_shot = args.iter().any(|a| {
            matches!(
                *a,
                "--text" | "--wav" | "--check" | "--wyoming-serve" | "--print-config"
            )
        });
        is_voice && !one_shot
    })
}

/// The last voice audit-log entry, if the log exists and its last
/// non-empty line parses as JSON. A missing or unparseable log is
/// `null`, not an error — a fresh install has no voice history yet.
fn last_audit_entry() -> serde_json::Value {
    // Phase 1.2: read only the tail — the audit log grows unbounded
    // and the status endpoint must not load it whole.
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(audit_log_path()) else {
        return serde_json::Value::Null;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(64 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return serde_json::Value::Null;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return serde_json::Value::Null;
    }
    let text = String::from_utf8_lossy(&buf);
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// Map a voice-binary failure to its HTTP status: spawn failure
/// (binary missing) is a 503; a turn that started but failed is
/// a 502.
fn voice_error_status(e: &str) -> StatusCode {
    if e.starts_with("failed to run voice binary") {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::BAD_GATEWAY
    }
}

pub async fn post_voice_turn(State(state): State<Arc<SharedState>>, body: Bytes) -> Response {
    if body.len() > MAX_TURN_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "voice turn audio exceeds 5 MiB" })),
        )
            .into_response();
    }
    if body.len() < 12 || &body[0..4] != b"RIFF" || &body[8..12] != b"WAVE" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "expected a WAV file (RIFF/WAVE)" })),
        )
            .into_response();
    }
    // One turn at a time: the voice binary + MCP server + mic are
    // single-user resources.
    let _guard = state.voice_turn_lock.lock().await;
    let dir = std::env::temp_dir().join(format!("osp_voice_turn_{}", Uuid::new_v4()));
    let in_wav = dir.join("in.wav");
    let out_wav = dir.join("out.wav");
    let staged = async {
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::write(&in_wav, &body).await
    }
    .await;
    if let Err(e) = staged {
        let _ = tokio::fs::remove_dir_all(&dir).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to stage voice turn audio: {e}") })),
        )
            .into_response();
    }
    let binary = voice_binary();
    let mut base_args = config_args();
    base_args.extend([
        "--no-tts".to_string(),
        "--wav".to_string(),
        in_wav.to_string_lossy().into_owned(),
    ]);
    let result = run_voice_with_audio(&binary, base_args, &out_wav).await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    match result {
        Ok((stdout, stderr, audio_base64)) => {
            let transcript = stderr
                .lines()
                .find_map(|l| l.strip_prefix("voice: transcribed: "))
                .unwrap_or("")
                .to_string();
            let reply = stdout.trim().to_string();
            Json(json!({
                "transcript": transcript,
                "reply": reply,
                "audio_base64": audio_base64,
            }))
            .into_response()
        }
        Err(e) => {
            let status = voice_error_status(&e);
            (status, Json(json!({ "error": e }))).into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct VoiceTextBody {
    pub text: String,
}

pub async fn post_voice_text(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<VoiceTextBody>,
) -> Response {
    let text = body.text.trim().to_string();
    if text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "text must not be empty" })),
        )
            .into_response();
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "text exceeds 1000 characters" })),
        )
            .into_response();
    }
    // Same serialization as audio turns: one voice turn at a time.
    let _guard = state.voice_turn_lock.lock().await;
    let dir = std::env::temp_dir().join(format!("osp_voice_text_{}", Uuid::new_v4()));
    let out_wav = dir.join("out.wav");
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to stage voice text turn: {e}") })),
        )
            .into_response();
    }
    let binary = voice_binary();
    let mut base_args = config_args();
    base_args.extend(["--no-tts".to_string(), "--text".to_string(), text.clone()]);
    let result = run_voice_with_audio(&binary, base_args, &out_wav).await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    match result {
        Ok((stdout, _stderr, audio_base64)) => {
            let reply = stdout.trim().to_string();
            Json(json!({
                "transcript": text,
                "reply": reply,
                "audio_base64": audio_base64,
            }))
            .into_response()
        }
        Err(e) => {
            let status = voice_error_status(&e);
            (status, Json(json!({ "error": e }))).into_response()
        }
    }
}

/// Wake word from voice.toml (`[wake] word = "..."`), else default.
fn configured_wake_word() -> String {
    let path = std::env::var("OPENSOLAR_VOICE_CONFIG")
        .unwrap_or_else(|_| "/etc/opensolarpi/voice.toml".to_string());
    if let Ok(text) = std::fs::read_to_string(path) {
        let mut in_wake = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_wake = line == "[wake]";
                continue;
            }
            if in_wake {
                if let Some(v) = line.strip_prefix("word") {
                    if let Some(v) = v.trim().strip_prefix('=') {
                        let v = v.trim().trim_matches('"');
                        if !v.is_empty() {
                            return v.to_string();
                        }
                    }
                }
            }
        }
    }
    "hey jarvis".to_string()
}

pub async fn get_voice_status() -> Response {
    // Phase 1.2: /proc scan + audit tail off the async worker.
    let (listening, last) =
        tokio::task::spawn_blocking(|| (listen_process_running(), last_audit_entry()))
            .await
            .unwrap_or((false, serde_json::Value::Null));
    Json(json!({
        "listening": listening,
        "wake_word": configured_wake_word(),
        "offline_only": true,
        "last": last,
    }))
    .into_response()
}
