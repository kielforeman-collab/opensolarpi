//! `opensolar-voice` — on-device voice service for OpenSolarPi.
//!
//! Voice AI plan (`docs/voice-ai-plan.md`), Phase B3: wake word
//! ("hey jarvis", configurable — openWakeWord's built-in hey_jarvis
//! model) → Whisper Tiny STT → the hybrid brain (B1's deterministic
//! classifier first, cloud LLM when online or Needle when offline for
//! what the classifier can't match) → a spoken reply (cloud TTS when
//! online, Piper when offline). The bench in `tests/needle_bench.rs` is
//! why the brain is a hybrid: raw Needle scores 25/41 (61%) on our
//! exact tool set, with high-confidence wrong calls, so the classifier
//! keeps the §10 list exact and Needle handles novel phrasings.
//!
//! Read-only by construction, same rule as Phase A: the service's only
//! data source is the Phase A read-only MCP server (`opensolarpi-mcp-server`
//! over stdio). There is no write path anywhere in this crate — no
//! POST/PUT/DELETE to the daemon, no settings or inverter writes. The
//! MCP client also refuses to start if the server ever advertises a
//! tool outside the eight read-only tools Phase A pins. The opt-in
//! cloud path (off by default, `cloud.enabled`) POSTs only to the
//! configured provider: the transcript for the brain, the reply text
//! for TTS — never audio, never anything else — and the cloud model
//! only ever sees the same 11 read-only intent tools.
//!
//! Resource rule (plan §1): only the wake-word detector stays resident.
//! STT and TTS run as short-lived subprocesses per utterance and exit
//! afterwards, so idle cost is just the listener (~52 MB per the plan).
//! Phase D hardens it: the systemd unit caps the whole voice cgroup
//! at 20% of RAM (`MemoryMax=20%`), the service is niced down so the
//! daemon keeps CPU priority, the MCP client is recycled after
//! `service.idle_timeout_secs` of no wake word, and the audit log
//! rotates past `service.audit_log_max_bytes`. See `resources` for the
//! budget math the load test measures against.

pub mod answer;
pub mod audio;
pub mod brain;
pub mod cloud;
pub mod config;
pub mod intent;
pub mod mcp;
pub mod pipeline;
pub mod resources;
pub mod stt;
pub mod tts;
pub mod wake;
pub mod wyoming;

/// Unique temp dir per STT/TTS call (F1 race fix). The old code shared
/// one dir per process (`opensolar-voice-{pid}`) with fixed wav/mp3
/// names and deleted the whole dir when each call finished — the same
/// shape as the cloud race fixed in PR #56. Parallel callers would
/// overwrite each other's audio and delete the dir mid-flight. One
/// shared counter serves STT and TTS so the two can never collide.
static VOICE_TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn voice_tmp_dir() -> std::path::PathBuf {
    let n = VOICE_TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("opensolar-voice-{}-{}", std::process::id(), n))
}
