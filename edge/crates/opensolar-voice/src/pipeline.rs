//! The voice pipeline (plan §2, §8 Phase B2).
//!
//! ```text
//! mic → wake word → capture utterance → Whisper tiny → hybrid brain
//!     (classifier first, Needle for novel phrasing)
//!     → read-only MCP tools → one-sentence answer → Piper reply
//! ```
//!
//! Only the wake-word detector stays resident. STT, the brain and TTS
//! are subprocesses that run per utterance and exit. Every command is
//! logged locally (transcript + intent + brain + tool + reply +
//! timestamp, plan §7); no audio is stored by default.

use anyhow::{anyhow, Result};
use serde_json::json;
use std::io::Write;
use std::time::{Duration, Instant};

use crate::answer::{answer, ToolData, REFUSAL};
use crate::audio::{frame_rms, AudioSource, FRAME_SAMPLES};
use crate::brain::{ensure_needle_tools, Brain, BrainDecision, NeedleBrain};
use crate::config::VoiceConfig;
use crate::intent::Intent;
use crate::mcp::McpClient;
use crate::resources::read_rss_bytes;
use crate::stt::SttEngine;
use crate::tts::TtsEngine;
use crate::wake::WakeWordDetector;

/// Outcome of one handled command.
#[derive(Debug)]
pub struct Outcome {
    pub transcript: String,
    pub intent: Intent,
    pub reply: String,
    /// View the GUI should switch to, if the command was a "show".
    pub view: Option<String>,
    /// Which brain decided ("classifier" / "needle" / "needle-error" /
    /// "cloud-<provider>").
    pub brain: String,
    /// Needle's confidence when Needle decided, else `None`.
    pub confidence: Option<f64>,
    /// `true` when a cloud model decided (Phase B3) — drives the
    /// LOCAL/CLOUD chip on the on-screen transcript.
    pub cloud: bool,
}

/// The voice service: owns the config, the brain, the MCP client, and
/// the engines.
pub struct VoiceService<'a> {
    pub config: &'a VoiceConfig,
    pub mcp: McpClient,
    pub brain: &'a dyn Brain,
    pub stt: &'a dyn SttEngine,
    pub tts: &'a dyn TtsEngine,
    /// When the last command was handled (Phase D idle timeout).
    last_activity: Instant,
}

impl<'a> VoiceService<'a> {
    pub fn new(
        config: &'a VoiceConfig,
        mcp: McpClient,
        brain: &'a dyn Brain,
        stt: &'a dyn SttEngine,
        tts: &'a dyn TtsEngine,
    ) -> Self {
        Self {
            config,
            mcp,
            brain,
            stt,
            tts,
            last_activity: Instant::now(),
        }
    }

    /// Seconds since the last handled command (Phase D).
    pub fn idle_secs(&self) -> u64 {
        self.last_activity.elapsed().as_secs()
    }

    /// Recycle the MCP client (Phase D idle unload): spawn a fresh
    /// server and swap it in only on success. A failed respawn keeps
    /// the old client, so the next command still works — the recycle
    /// must never take the service down by itself.
    pub async fn refresh_mcp(&mut self) -> Result<()> {
        let fresh = McpClient::spawn(
            &self.config.mcp_server_binary,
            &self.config.daemon_url,
            self.config.daemon_token.as_deref(),
        )
        .await?;
        self.mcp = fresh;
        Ok(())
    }

    /// Handle one transcript end to end: brain → call the read-only
    /// tool(s) → format the answer → speak it → audit-log it.
    /// No audio is involved here, so this is the unit/integration-test
    /// path as well as what `listen` calls after STT.
    pub async fn handle_text(&mut self, transcript: &str) -> Result<Outcome> {
        let transcript = transcript.trim().to_string();
        self.last_activity = Instant::now();
        // A brain infrastructure failure (e.g. the Needle subprocess
        // crashed) is a refusal, not a crash of the service: the
        // classifier already said what it could, and the audit log
        // records brain="needle-error" so it is visible.
        let decided = match self.brain.decide(&transcript) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("voice: brain failed ({e}); refusing");
                let reply = REFUSAL.to_string();
                if let Err(e) = self.tts.speak(&reply) {
                    eprintln!("voice: TTS failed ({e}); reply kept as text");
                }
                self.audit(
                    &transcript,
                    &Intent::Unknown,
                    "needle-error",
                    None,
                    false,
                    &reply,
                )?;
                return Ok(Outcome {
                    transcript,
                    intent: Intent::Unknown,
                    reply,
                    view: None,
                    brain: "needle-error".to_string(),
                    confidence: None,
                    cloud: false,
                });
            }
        };
        let brain_name = decided.brain;
        let confidence = decided.confidence;
        let cloud = decided.cloud;
        let intent = match decided.decision {
            BrainDecision::Call(intent) => intent,
            BrainDecision::Refuse => Intent::Unknown,
        };
        let (reply, view) = match &intent {
            Intent::Unknown => (REFUSAL.to_string(), None),
            Intent::ShowView(view) => {
                let text = self
                    .mcp
                    .call_tool("switch_view", json!({"view": view}))
                    .await?;
                // The tool returns a deep link for the client to open; the
                // spoken reply is the confirmation, not the link.
                let _ = text;
                (
                    answer(&intent, &ToolData::default()),
                    Some(view.to_string()),
                )
            }
            _ => {
                let mut data = ToolData::default();
                for tool in intent.tools() {
                    let text = self.mcp.call_tool(tool, json!({})).await?;
                    match *tool {
                        "get_metrics" => data.metrics_text = Some(text),
                        "get_totals" => data.totals_text = Some(text),
                        "get_alerts" => data.alerts_text = Some(text),
                        _ => {}
                    }
                }
                (answer(&intent, &data), None)
            }
        };
        // Speak (best-effort: a TTS failure must not lose the answer —
        // the reply is still returned and logged).
        if let Err(e) = self.tts.speak(&reply) {
            eprintln!("voice: TTS failed ({e}); reply kept as text");
        }
        self.audit(&transcript, &intent, brain_name, confidence, cloud, &reply)?;
        Ok(Outcome {
            transcript,
            intent,
            reply,
            view,
            brain: brain_name.to_string(),
            confidence,
            cloud,
        })
    }

    /// One JSON line per command in the audit log (plan §7).
    fn audit(
        &self,
        transcript: &str,
        intent: &Intent,
        brain: &str,
        confidence: Option<f64>,
        cloud: bool,
        reply: &str,
    ) -> Result<()> {
        let entry = json!({
            "ts": chrono::Utc::now().to_rfc3339(),
            "transcript": transcript,
            "intent": format!("{intent:?}"),
            "brain": brain,
            "needle_confidence": confidence,
            "cloud": cloud,
            "tts": self.tts.spoke_via(),
            "reply": reply,
        });
        let path = &self.config.audit_log;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // Phase D: the log must never grow without bound on a Pi SD
        // card — rotate past the cap, keeping the newest lines.
        rotate_audit_log(
            path,
            self.config.audit_log_max_bytes,
            self.config.audit_log_keep_lines,
        );
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| anyhow!("open audit log {}: {e}", path.display()))?;
        writeln!(f, "{}", serde_json::to_string(&entry)?)?;
        Ok(())
    }

    /// Capture one utterance from the audio source after the wake word:
    /// frames until `silence_timeout_secs` of quiet, or
    /// `max_utterance_secs`, whichever comes first. Silence is an RMS
    /// energy threshold (quiet room; a proper VAD is a Phase D tune).
    pub fn capture_utterance(&self, audio: &mut dyn AudioSource) -> Result<Vec<i16>> {
        capture_utterance(self.config, audio)
    }

    /// The listen loop: wake → capture → STT → handle → repeat.
    /// Runs until the process is stopped.
    ///
    /// Phase D idle timeout (`service.idle_timeout_secs`, default
    /// 300 s, 0 = disabled): with no wake word for that long, the
    /// loop recycles the one long-lived subprocess — the MCP client
    /// — and logs the resident size, then keeps waiting. A failed
    /// recycle keeps the old client. The per-utterance stages (STT,
    /// brain, TTS) already exit after every command, and the wake
    /// detector is respawned every listen cycle, so the idle recycle
    /// is what bounds the last resident piece.
    pub async fn run_listen(
        &mut self,
        wake: &mut dyn WakeWordDetector,
        audio: &mut dyn AudioSource,
    ) -> Result<()> {
        loop {
            let timeout = self.config.idle_timeout_secs;
            let fired = if timeout == 0 {
                wake.wait_for_wake(audio)?;
                true
            } else {
                let deadline = self.last_activity + Duration::from_secs(timeout);
                wake.wait_for_wake_deadline(audio, deadline)?
            };
            if !fired {
                // Idle timeout, no wake word: recycle + measure.
                match self.refresh_mcp().await {
                    Ok(()) => eprintln!("voice: idle {timeout}s — MCP client recycled"),
                    Err(e) => {
                        eprintln!("voice: idle MCP recycle failed ({e}); keeping the old client")
                    }
                }
                if let Some(rss) = read_rss_bytes(std::process::id()) {
                    eprintln!("voice: idle RSS {} MiB", rss / 1024 / 1024);
                }
                self.last_activity = Instant::now();
                continue;
            }
            self.last_activity = Instant::now();
            eprintln!("voice: wake word heard — listening");
            let pcm = self.capture_utterance(audio)?;
            if pcm.len() < FRAME_SAMPLES * 10 {
                eprintln!("voice: utterance too short, ignoring");
                continue;
            }
            let transcript = self.stt.transcribe(&pcm)?;
            if transcript.trim().is_empty() {
                eprintln!("voice: no speech transcribed");
                continue;
            }
            let outcome = self.handle_text(&transcript).await?;
            eprintln!(
                "voice: [{}] {:?} → {}",
                if outcome.cloud { "CLOUD" } else { "LOCAL" },
                outcome.intent,
                outcome.reply
            );
        }
    }
}

/// Rotate the audit log when it passes `max_bytes` (Phase D): keep
/// the newest `keep_lines` lines, drop the rest. Best-effort — any
/// failure just leaves the file as it is, and the next append still
/// works. A file with fewer lines than `keep_lines` is left alone
/// even when oversized (one giant line can't be split safely).
fn rotate_audit_log(path: &std::path::Path, max_bytes: u64, keep_lines: usize) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() <= max_bytes {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= keep_lines {
        return;
    }
    let kept = &lines[lines.len() - keep_lines..];
    let _ = std::fs::write(path, format!("{}\n", kept.join("\n")));
}

/// Capture one utterance from an audio source: frames until
/// `silence_timeout_secs` of quiet after speech, or `max_utterance_secs`.
/// Free function so it is testable without a full service.
pub fn capture_utterance(config: &VoiceConfig, audio: &mut dyn AudioSource) -> Result<Vec<i16>> {
    let mut pcm: Vec<i16> = Vec::new();
    let mut silent_frames = 0usize;
    let silence_frames_needed = (config.silence_timeout_secs * 100.0) as usize; // 10 ms frames
    let max_frames = (config.max_utterance_secs * 100.0) as usize;
    let mut heard_speech = false;
    while pcm.len() / FRAME_SAMPLES < max_frames {
        let frame = match audio.next_frame()? {
            Some(f) => f,
            None => break,
        };
        let rms = frame_rms(&frame);
        if rms > 0.02 {
            heard_speech = true;
            silent_frames = 0;
        } else if heard_speech {
            silent_frames += 1;
            if silent_frames >= silence_frames_needed {
                break;
            }
        }
        pcm.extend_from_slice(&frame);
    }
    Ok(pcm)
}

/// Preflight check (for `--check`): report what is present and what is
/// missing — wake binary, STT binary + model, TTS binary + voice, MCP
/// server spawn + tool list. Never claims a missing piece works.
pub struct CheckReport {
    pub lines: Vec<(String, bool, String)>,
}

impl CheckReport {
    pub fn run(config: &VoiceConfig) -> Self {
        let mut lines = Vec::new();
        // A bare name is looked up on PATH; a path (contains '/') is
        // checked as a file, so `--mcp-server target/debug/...` works.
        let on_path = |bin: &str| {
            if bin.contains('/') {
                return std::path::Path::new(bin).exists();
            }
            std::env::var("PATH")
                .unwrap_or_default()
                .split(':')
                .any(|d| std::path::Path::new(d).join(bin).exists())
        };
        lines.push((
            "wake-word detector".to_string(),
            on_path(&config.wake_command),
            if on_path(&config.wake_command) {
                format!("`{}` found on PATH", config.wake_command)
            } else {
                format!(
                    "`{}` not on PATH — install openWakeWord (Phase D, mic hardware)",
                    config.wake_command
                )
            },
        ));
        lines.push((
            "wake-word model".to_string(),
            config.wake_model.as_ref().is_some_and(|m| m.exists()),
            match &config.wake_model {
                Some(m) if m.exists() => format!("model {}", m.display()),
                Some(m) => format!("model {} not found", m.display()),
                None => "no wake model configured — set wake.model".to_string(),
            },
        ));
        lines.push((
            "STT binary".to_string(),
            on_path(&config.stt_binary),
            if on_path(&config.stt_binary) {
                format!("`{}` found on PATH", config.stt_binary)
            } else {
                format!("`{}` not on PATH — install whisper.cpp", config.stt_binary)
            },
        ));
        let model = config.resolved_stt_model();
        lines.push((
            "STT model".to_string(),
            model.exists(),
            if model.exists() {
                format!("model {}", model.display())
            } else {
                format!("model {} not found", model.display())
            },
        ));
        lines.push((
            "TTS binary".to_string(),
            on_path(&config.tts_binary),
            if on_path(&config.tts_binary) {
                format!("`{}` found on PATH", config.tts_binary)
            } else {
                format!(
                    "`{}` not on PATH — install Piper (replies stay text-only)",
                    config.tts_binary
                )
            },
        ));
        // TTS voice (Phase D): the explicit model wins, otherwise the
        // installed default voice (en_US-lessac-medium, provisional
        // until Kiel picks after hearing samples). No file installed
        // yet is not a failure — replies stay text-only, as before.
        let resolved_voice = config.resolved_tts_voice_model();
        lines.push((
            "TTS voice".to_string(),
            true,
            match &resolved_voice {
                Some(m) => format!("voice {}", m.display()),
                None => format!(
                    "no voice model installed — replies stay text-only (install {} to {})",
                    crate::config::DEFAULT_TTS_VOICE_NAME,
                    config.default_tts_voice_path().display()
                ),
            },
        ));
        // Resource budget (Phase D, plan §1): the systemd unit caps
        // the whole voice cgroup at 20% of RAM; the active stack
        // should sit under the 10% target. The check fails only when
        // the plan's stack would exceed the hard cap — the target is
        // a design goal, not an enforcement threshold.
        match VoiceConfig::detect_total_ram_bytes() {
            Some(total) => {
                let cap = crate::resources::memory_cap_bytes(total);
                let target = crate::resources::memory_target_bytes(total);
                let est = crate::resources::active_stack_estimate_bytes(total);
                let fits = crate::resources::stack_fits_target(total);
                lines.push((
                    "resource budget".to_string(),
                    est <= cap,
                    format!(
                        "RAM {} MiB — hard cap {} MiB (20%), target {} MiB (10%), active stack ~{} MiB ({})",
                        total / 1024 / 1024,
                        cap / 1024 / 1024,
                        target / 1024 / 1024,
                        est / 1024 / 1024,
                        if fits { "fits the target" } else { "over the target — see README" }
                    ),
                ));
            }
            None => lines.push((
                "resource budget".to_string(),
                true,
                "total RAM unknown (non-Linux?) — on the Pi the cap is 20% of RAM".to_string(),
            )),
        }
        lines.push((
            "MCP server".to_string(),
            on_path(&config.mcp_server_binary),
            if on_path(&config.mcp_server_binary) {
                format!("`{}` found on PATH", config.mcp_server_binary)
            } else {
                format!(
                    "`{}` not on PATH — build it (`cargo build -p opensolar-mcp-server`)",
                    config.mcp_server_binary
                )
            },
        ));
        // Brain (Phase B2): the hybrid falls back to the classifier
        // when Needle is absent, so a missing binary is a warning
        // here, not a failure — except in pure-needle mode.
        let needle = NeedleBrain::new(
            &config.brain_binary,
            &config.resolved_brain_tools_path(),
            Some(config.resolved_brain_tool_index()),
            config.brain_confidence_threshold,
        );
        let needle_needed = config.brain_engine == "needle";
        lines.push((
            "brain engine".to_string(),
            true,
            format!(
                "`{}` ({}; confidence threshold {})",
                config.brain_engine,
                needle.describe(),
                config.brain_confidence_threshold
            ),
        ));
        lines.push((
            "needle binary".to_string(),
            needle.binary_present() || !needle_needed,
            if needle.binary_present() {
                format!("`{}` found", config.brain_binary)
            } else if needle_needed {
                format!(
                    "`{}` not found — pure-needle mode cannot run (install the `needle` CLI binary)",
                    config.brain_binary
                )
            } else {
                format!(
                    "`{}` not found — hybrid runs classifier-only until it is installed (see README)",
                    config.brain_binary
                )
            },
        ));
        // The tools file is (re)written at startup from the embedded
        // constant; --check just confirms it landed.
        let tools_path = config.resolved_brain_tools_path();
        let tools_ok = ensure_needle_tools(&tools_path).is_ok() && tools_path.exists();
        lines.push((
            "needle tools file".to_string(),
            tools_ok,
            if tools_ok {
                format!("tools {}", tools_path.display())
            } else {
                format!("could not write tools file {}", tools_path.display())
            },
        ));
        // Cloud (Phase B3): off by default. When enabled, the report
        // shows the provider, whether a key is present (never its
        // value), and a fresh online/offline answer — offline is a
        // warning, not a failure, because the local brain still works.
        // An enabled cloud with a missing key *is* a failure: the
        // user asked for cloud and gave it nothing to authenticate
        // with (Ollama needs no key).
        if config.cloud_enabled {
            match crate::cloud::cloud_provider(&config.cloud_provider) {
                Some(preset) => {
                    let model = config
                        .cloud_model
                        .clone()
                        .unwrap_or_else(|| preset.default_model.to_string());
                    let base = config
                        .cloud_base_url
                        .clone()
                        .unwrap_or_else(|| preset.base_url.to_string());
                    let needs_key = !preset.key_env.is_empty();
                    let key_ok = !needs_key
                        || config.cloud_api_key.as_ref().is_some_and(|k| !k.is_empty())
                        || std::env::var(preset.key_env).is_ok_and(|v| !v.is_empty());
                    lines.push((
                        "cloud brain".to_string(),
                        key_ok,
                        if key_ok {
                            format!(
                                "`{}` model {model} at {base} (key present)",
                                preset.name
                            )
                        } else {
                            format!(
                                "`{}` needs an API key — set OPENSOLAR_VOICE_CLOUD_API_KEY or cloud.api_key",
                                preset.name
                            )
                        },
                    ));
                    let monitor = crate::cloud::ConnectivityMonitor::new(
                        base,
                        config.cloud_check_interval_secs,
                    );
                    monitor.invalidate();
                    lines.push((
                        "cloud reachable".to_string(),
                        true,
                        if monitor.is_online() {
                            "provider reachable — novel phrasing goes to the cloud".to_string()
                        } else {
                            "provider unreachable — local brain will answer (no restart needed)"
                                .to_string()
                        },
                    ));
                }
                None => {
                    lines.push((
                        "cloud brain".to_string(),
                        false,
                        format!(
                            "unknown cloud provider {:?} (want openai, grok, gemini, mistral, deepseek, openrouter, or ollama)",
                            config.cloud_provider
                        ),
                    ));
                }
            }
            if let Some(tts_name) = &config.cloud_tts_provider {
                match crate::cloud::cloud_tts_provider(tts_name) {
                    Some(p) => {
                        let key_ok = config
                            .resolved_cloud_tts_api_key()
                            .is_some_and(|k| !k.is_empty())
                            || std::env::var(p.key_env).is_ok_and(|v| !v.is_empty());
                        lines.push((
                            "cloud TTS".to_string(),
                            key_ok,
                            if key_ok {
                                format!(
                                    "`{}` voice {} (fallback: Piper)",
                                    p.name,
                                    config
                                        .cloud_tts_voice
                                        .clone()
                                        .or_else(|| p.default_voice.map(str::to_string))
                                        .unwrap_or_else(|| "(unset)".to_string())
                                )
                            } else {
                                format!(
                                    "`{}` needs an API key — set OPENSOLAR_VOICE_CLOUD_TTS_API_KEY (or the cloud LLM key)",
                                    p.name
                                )
                            },
                        ));
                    }
                    None => {
                        lines.push((
                            "cloud TTS".to_string(),
                            false,
                            format!(
                                "unknown cloud TTS provider {tts_name:?} (want elevenlabs, openai, google, speechify, or grok)"
                            ),
                        ));
                    }
                }
            }
        } else {
            lines.push((
                "cloud brain".to_string(),
                true,
                "off (default) — local brain only; enable with cloud.enabled".to_string(),
            ));
        }
        Self { lines }
    }

    pub fn all_ok(&self) -> bool {
        self.lines.iter().all(|(_, ok, _)| *ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_timeout_ends_utterance() {
        let cfg = VoiceConfig {
            silence_timeout_secs: 0.05, // 5 frames
            max_utterance_secs: 10.0,
            ..VoiceConfig::default()
        };
        // 20 loud frames then silence: capture should stop ~5 frames in.
        let mut frames: Vec<Vec<i16>> = Vec::new();
        for _ in 0..20 {
            frames.push(vec![8000i16; FRAME_SAMPLES]);
        }
        for _ in 0..50 {
            frames.push(vec![0i16; FRAME_SAMPLES]);
        }
        struct VecSource {
            frames: std::vec::IntoIter<Vec<i16>>,
        }
        impl AudioSource for VecSource {
            fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
                Ok(self.frames.next())
            }
        }
        let mut src = VecSource {
            frames: frames.into_iter(),
        };
        let pcm = capture_utterance(&cfg, &mut src).unwrap();
        let got_frames = pcm.len() / FRAME_SAMPLES;
        assert!(
            (20..=26).contains(&got_frames),
            "expected ~20-25 frames, got {got_frames}"
        );
    }

    #[test]
    fn max_utterance_caps_capture() {
        let cfg = VoiceConfig {
            silence_timeout_secs: 1.5,
            max_utterance_secs: 0.3, // 30 frames
            ..VoiceConfig::default()
        };
        struct LoudForever;
        impl AudioSource for LoudForever {
            fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
                Ok(Some(vec![8000i16; FRAME_SAMPLES]))
            }
        }
        let pcm = capture_utterance(&cfg, &mut LoudForever).unwrap();
        assert_eq!(pcm.len() / FRAME_SAMPLES, 30);
    }

    #[test]
    fn audit_log_rotates_past_the_cap() {
        let dir = std::env::temp_dir().join(format!("voice-d-audit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("voice-audit.jsonl");
        // 20 short lines, ~200 bytes total.
        let mut content = String::new();
        for i in 0..20 {
            content.push_str(&format!("{{\"line\":{i}}}\n"));
        }
        std::fs::write(&path, &content).unwrap();
        // Under the cap: untouched.
        rotate_audit_log(&path, 1024, 10);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        // Over the cap: only the newest 10 lines survive, in order.
        rotate_audit_log(&path, 100, 10);
        let kept = std::fs::read_to_string(&path).unwrap();
        let kept_lines: Vec<&str> = kept.lines().collect();
        assert_eq!(kept_lines.len(), 10);
        assert!(kept_lines[0].contains("\"line\":10"));
        assert!(kept_lines[9].contains("\"line\":19"));
        // Missing file: no panic, no file created.
        rotate_audit_log(&dir.join("nope.jsonl"), 0, 10);
        assert!(!dir.join("nope.jsonl").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
