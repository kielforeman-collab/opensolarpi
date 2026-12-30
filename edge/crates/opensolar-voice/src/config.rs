//! Voice service configuration (plan §4, §9).
//!
//! The wake word is a *setting*, not a hardcoded string: it lives in
//! `voice.toml` (or env / CLI flags) and changing it needs no rebuild.
//! Same for the STT model, TTS voice, and the MCP server location.
//!
//! Precedence: CLI flags > environment > config file > built-in defaults.
//!
//! Config file format is deliberately flat `key = "value"` lines in
//! `[section]` blocks — no new TOML dependency (the registry is not
//! reachable from the build VM, so this crate adds zero dependencies).

use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};

use crate::brain::DEFAULT_CONFIDENCE_THRESHOLD;

/// Default wake word (plan §9, decided Dec 7, 2026): "hey jarvis" —
/// openWakeWord's built-in hey_jarvis model, so no custom training is
/// needed. Still a setting, not hardcoded: change it in voice.toml /
/// env / CLI and the matching model is selected instead.
pub const DEFAULT_WAKE_WORD: &str = "hey jarvis";

/// Provisional default Piper voice (Phase D, plan §9 #5): the
/// `en_US-lessac-medium` voice is the one proven working on Dec 7,
/// 2026 (Piper v1.2.0 speaking). It is the default only until Kiel
/// picks after hearing samples — the voice stays a setting
/// (`tts.voice_model`), and the default applies only when its file
/// is actually installed (see `resolved_tts_voice_model`).
pub const DEFAULT_TTS_VOICE_NAME: &str = "en_US-lessac-medium";

/// Default idle timeout (Phase D, plan §1): seconds with no wake
/// word after which the listen loop recycles the one long-lived
/// subprocess (the MCP client) and logs the resident size. 0 =
/// disabled (wait forever). The per-utterance stages (STT, brain,
/// TTS) already exit after every command; the wake detector is
/// respawned every listen cycle by construction.
pub const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

/// Default audit-log cap (Phase D): the log is rotated once it
/// passes this size, keeping the newest lines — the log must never
/// grow without bound on a Pi SD card.
pub const DEFAULT_AUDIT_LOG_MAX_BYTES: u64 = 1024 * 1024;

/// Lines kept when the audit log rotates.
pub const DEFAULT_AUDIT_LOG_KEEP_LINES: usize = 500;

/// RAM boundary for the *Whisper fallback* model pick (plan §6):
/// below this Whisper tiny, at or above it Whisper base. TinyASR (the
/// default engine) uses one pack on every tier — no RAM pick.
pub const STT_RAM_BOUNDARY_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// Whisper.cpp model file names (fallback engine only).
pub const STT_MODEL_TINY: &str = "ggml-tiny.en.bin";
pub const STT_MODEL_BASE: &str = "ggml-base.en.bin";

/// TinyASR language pack (en/ru/uk, 31.9 MiB gzipped) and its Silero
/// VAD file, as installed by opensolar-voice-models. One pack serves
/// the 4 GB and 8 GB tiers alike (~63 MiB RSS measured, Dec 2026).
pub const STT_MODEL_TINYASR: &str = "en-ru-uk.tzf";
pub const STT_VAD_MODEL: &str = "silero_vad.onnx";

#[derive(Debug, Clone)]
pub struct VoiceConfig {
    /// Wake phrase, e.g. "hey jarvis".
    pub wake_word: String,
    /// openWakeWord model file for the wake word, if one is installed.
    pub wake_model: Option<PathBuf>,
    /// Command that runs the wake-word detector (default: `openwakeword`).
    pub wake_command: String,
    /// Extra args for the wake command.
    pub wake_args: Vec<String>,
    /// STT engine: "tinyasr" (default, embedded) or "whisper-cpp"
    /// (fallback subprocess, needs whisper-cli + a ggml model).
    pub stt_engine: String,
    /// whisper.cpp binary for the fallback engine (`whisper-cli`).
    pub stt_binary: String,
    /// Explicit STT model file. If unset: the TinyASR pack (or, for
    /// the Whisper fallback, the RAM-picked ggml model) in
    /// `stt_model_dir`.
    pub stt_model: Option<PathBuf>,
    /// Directory STT models are looked for in.
    pub stt_model_dir: PathBuf,
    /// TinyASR Silero VAD file. If unset, `silero_vad.onnx` in
    /// `stt_model_dir`.
    pub stt_vad_model: Option<PathBuf>,
    /// TinyASR recognition language code (default "en"; the pack
    /// also carries "ru" and "uk").
    pub stt_language: String,
    /// TinyASR worker threads (default 4, the Pi's core count).
    pub stt_threads: usize,
    /// TTS engine: "piper" (only engine in B1).
    pub tts_engine: String,
    /// Piper binary (default: `piper`).
    pub tts_binary: String,
    /// Piper voice model (.onnx). If unset, TTS falls back to logging.
    pub tts_voice_model: Option<PathBuf>,
    /// Command that plays a .wav file (default: `aplay`).
    pub tts_player: String,
    /// MCP server binary (default: `opensolarpi-mcp-server` on PATH).
    pub mcp_server_binary: String,
    /// Daemon base URL passed to the MCP server.
    pub daemon_url: String,
    /// Edge admin token passed to the MCP server, if set.
    pub daemon_token: Option<String>,
    /// Command producing raw s16le 16 kHz mono PCM on stdout (mic).
    /// Default captures the ALSA default device via ffmpeg.
    pub audio_source_command: String,
    /// Where voice audit entries go (plan §7): one JSON line per command.
    pub audit_log: PathBuf,
    /// Seconds of silence ending an utterance after the wake word.
    pub silence_timeout_secs: f64,
    /// Max seconds of speech captured per command.
    pub max_utterance_secs: f64,
    /// Idle timeout in seconds (Phase D, plan §1): no wake word for
    /// this long and the listen loop recycles the MCP client and logs
    /// the resident size. 0 = disabled.
    pub idle_timeout_secs: u64,
    /// Audit-log cap in bytes (Phase D): the log rotates past this.
    pub audit_log_max_bytes: u64,
    /// Lines kept when the audit log rotates.
    pub audit_log_keep_lines: usize,
    /// Brain engine: "hybrid" (default: classifier first, Needle for
    /// what it can't match), "classifier" (B1 behaviour, no model),
    /// or "needle" (pure Needle — benching only, not the default).
    pub brain_engine: String,
    /// Needle CLI binary (default: `needle` on PATH).
    pub brain_binary: String,
    /// tools.json path for Needle. Default:
    /// `/var/lib/opensolarpi/voice/needle-tools.json` (writable by the
    /// service user — the model dir is root-owned); the service
    /// writes it from the embedded constant at startup.
    pub brain_tools_path: Option<PathBuf>,
    /// Persisted Needle tool-embedding index, if set. Default: next
    /// to the tools file (`needle-tools.idx`).
    pub brain_tool_index: Option<PathBuf>,
    /// Below this confidence a Needle call is a refusal, not a guess.
    pub brain_confidence_threshold: f64,
    // NOTE: voice is offline-only (Dec 2026, Kiel's direction). There
    // used to be a `[cloud]` section here (Phase B3: cloud LLM brain +
    // cloud TTS, BYO keys) — it was removed entirely. Any `cloud.*`
    // key in a config file is now a load error (see `set`), so a stale
    // voice.toml fails loudly instead of silently doing nothing.
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            wake_word: DEFAULT_WAKE_WORD.to_string(),
            wake_model: None,
            wake_command: "opensolar-wake-detector".to_string(),
            wake_args: Vec::new(),
            stt_engine: "tinyasr".to_string(),
            stt_binary: "whisper-cli".to_string(),
            stt_model: None,
            stt_model_dir: PathBuf::from("/usr/share/opensolarpi/voice/models"),
            stt_vad_model: None,
            stt_language: "en".to_string(),
            stt_threads: 4,
            tts_engine: "piper".to_string(),
            tts_binary: "piper".to_string(),
            tts_voice_model: None,
            tts_player: "aplay".to_string(),
            mcp_server_binary: "opensolarpi-mcp-server".to_string(),
            daemon_url: "http://127.0.0.1:8080".to_string(),
            daemon_token: None,
            audio_source_command: "ffmpeg -v error -f alsa -i default -ac 1 -ar 16000 -f s16le -"
                .to_string(),
            audit_log: PathBuf::from("/var/lib/opensolarpi/voice-audit.jsonl"),
            silence_timeout_secs: 1.5,
            max_utterance_secs: 10.0,
            idle_timeout_secs: DEFAULT_IDLE_TIMEOUT_SECS,
            audit_log_max_bytes: DEFAULT_AUDIT_LOG_MAX_BYTES,
            audit_log_keep_lines: DEFAULT_AUDIT_LOG_KEEP_LINES,
            brain_engine: "hybrid".to_string(),
            brain_binary: "needle".to_string(),
            brain_tools_path: None,
            brain_tool_index: None,
            brain_confidence_threshold: DEFAULT_CONFIDENCE_THRESHOLD,
        }
    }
}

impl VoiceConfig {
    /// Resolved Needle tools file path: explicit path wins, otherwise
    /// `needle-tools.json` inside the STT model directory.
    pub fn resolved_brain_tools_path(&self) -> PathBuf {
        match &self.brain_tools_path {
            Some(p) => p.clone(),
            None => PathBuf::from("/var/lib/opensolarpi/voice/needle-tools.json"),
        }
    }

    /// Resolved Needle tool-index path: explicit path wins, otherwise
    /// `needle-tools.idx` next to the tools file.
    pub fn resolved_brain_tool_index(&self) -> PathBuf {
        match &self.brain_tool_index {
            Some(p) => p.clone(),
            None => self
                .resolved_brain_tools_path()
                .with_file_name("needle-tools.idx"),
        }
    }
}

impl VoiceConfig {
    /// Load from a file, then apply environment overrides.
    /// A missing file is not an error — defaults apply.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = Self::default();
        if let Some(p) = path {
            if p.exists() {
                let text = std::fs::read_to_string(p)
                    .map_err(|e| anyhow!("read voice config {}: {e}", p.display()))?;
                cfg.apply_file(&text)?;
            }
        }
        cfg.apply_env();
        Ok(cfg)
    }

    /// Flat `key = "value"` parser. Sections in `[brackets]` prefix keys.
    /// Unknown keys are ignored (forward-compatible).
    pub fn apply_file(&mut self, text: &str) -> Result<()> {
        let mut section = String::new();
        for (lineno, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_string();
                continue;
            }
            let (key, value) = raw
                .split_once('=')
                .ok_or_else(|| anyhow!("voice config line {}: no '='", lineno + 1))?;
            let key = format!("{}.{}", section, key.trim());
            let value = unquote(value.trim());
            self.set(&key, &value)?;
        }
        Ok(())
    }

    fn set(&mut self, key: &str, value: &str) -> Result<()> {
        // Cloud voice was removed (offline-only, Dec 2026): a stale
        // voice.toml that still has a [cloud] section fails loudly
        // here instead of silently doing nothing.
        if key.starts_with("cloud.") {
            return Err(anyhow!(
                "voice config key {key:?} was removed: voice is offline-only now (cloud brain/TTS deleted Dec 2026)"
            ));
        }
        match key {
            "wake.word" => self.wake_word = value.to_string(),
            "wake.model" => self.wake_model = Some(PathBuf::from(value)),
            "wake.command" => self.wake_command = value.to_string(),
            "wake.args" => self.wake_args = value.split_whitespace().map(str::to_string).collect(),
            "stt.engine" => self.stt_engine = value.to_string(),
            "stt.binary" => self.stt_binary = value.to_string(),
            "stt.model" => self.stt_model = Some(PathBuf::from(value)),
            "stt.model_dir" => self.stt_model_dir = PathBuf::from(value),
            "stt.vad_model" => self.stt_vad_model = Some(PathBuf::from(value)),
            "stt.language" => self.stt_language = value.to_string(),
            "stt.threads" => {
                self.stt_threads = value
                    .parse()
                    .map_err(|_| anyhow!("stt.threads is not a number: {value}"))?
            }
            "tts.engine" => self.tts_engine = value.to_string(),
            "tts.binary" => self.tts_binary = value.to_string(),
            "tts.voice_model" => self.tts_voice_model = Some(PathBuf::from(value)),
            "tts.player" => self.tts_player = value.to_string(),
            "mcp.server_binary" => self.mcp_server_binary = value.to_string(),
            "mcp.daemon_url" => self.daemon_url = value.to_string(),
            "mcp.daemon_token" => self.daemon_token = Some(value.to_string()),
            "brain.engine" => self.brain_engine = value.to_string(),
            "brain.binary" => self.brain_binary = value.to_string(),
            "brain.tools_path" => self.brain_tools_path = Some(PathBuf::from(value)),
            "brain.tool_index" => self.brain_tool_index = Some(PathBuf::from(value)),
            "brain.confidence_threshold" => {
                self.brain_confidence_threshold = value
                    .parse()
                    .map_err(|_| anyhow!("brain.confidence_threshold is not a number: {value}"))?
            }
            "audio.source_command" => self.audio_source_command = value.to_string(),
            "service.audit_log" => self.audit_log = PathBuf::from(value),
            "service.silence_timeout_secs" => {
                self.silence_timeout_secs = value
                    .parse()
                    .map_err(|_| anyhow!("service.silence_timeout_secs is not a number: {value}"))?
            }
            "service.max_utterance_secs" => {
                self.max_utterance_secs = value
                    .parse()
                    .map_err(|_| anyhow!("service.max_utterance_secs is not a number: {value}"))?
            }
            "service.idle_timeout_secs" => {
                self.idle_timeout_secs = value
                    .parse()
                    .map_err(|_| anyhow!("service.idle_timeout_secs is not a number: {value}"))?
            }
            "service.audit_log_max_bytes" => {
                self.audit_log_max_bytes = value
                    .parse()
                    .map_err(|_| anyhow!("service.audit_log_max_bytes is not a number: {value}"))?
            }
            "service.audit_log_keep_lines" => {
                self.audit_log_keep_lines = value
                    .parse()
                    .map_err(|_| anyhow!("service.audit_log_keep_lines is not a number: {value}"))?
            }
            _ => {} // unknown keys ignored
        }
        Ok(())
    }

    fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_WAKE_WORD") {
            if !v.is_empty() {
                self.wake_word = v;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_STT_MODEL") {
            if !v.is_empty() {
                self.stt_model = Some(PathBuf::from(v));
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_DAEMON_URL") {
            if !v.is_empty() {
                self.daemon_url = v;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_DAEMON_TOKEN")
            .or_else(|_| std::env::var("OPENSOLAR_DAEMON_TOKEN"))
        {
            if !v.is_empty() {
                self.daemon_token = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_BRAIN_ENGINE") {
            if !v.is_empty() {
                self.brain_engine = v;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_NEEDLE_BIN") {
            if !v.is_empty() {
                self.brain_binary = v;
            }
        }
        // Removed cloud settings (offline-only, Dec 2026): a stale
        // environment that still exports OPENSOLAR_VOICE_CLOUD_* gets a
        // loud warning instead of silently doing nothing.
        for var in [
            "OPENSOLAR_VOICE_CLOUD_ENABLED",
            "OPENSOLAR_VOICE_CLOUD_PROVIDER",
            "OPENSOLAR_VOICE_CLOUD_MODEL",
            "OPENSOLAR_VOICE_CLOUD_BASE_URL",
            "OPENSOLAR_VOICE_CLOUD_API_KEY",
            "OPENSOLAR_VOICE_CLOUD_TTS_PROVIDER",
            "OPENSOLAR_VOICE_CLOUD_TTS_VOICE",
            "OPENSOLAR_VOICE_CLOUD_TTS_BASE_URL",
            "OPENSOLAR_VOICE_CLOUD_TTS_API_KEY",
        ] {
            if std::env::var(var).is_ok_and(|v| !v.is_empty()) {
                eprintln!(
                    "voice: {var} is set but cloud voice was removed (offline-only) — ignoring it"
                );
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_IDLE_TIMEOUT_SECS") {
            if let Ok(n) = v.parse::<u64>() {
                self.idle_timeout_secs = n;
            }
        }
    }

    /// STT model file name for a given total RAM (plan §6).
    pub fn stt_model_for_ram(total_ram_bytes: u64) -> &'static str {
        if total_ram_bytes >= STT_RAM_BOUNDARY_BYTES {
            STT_MODEL_BASE
        } else {
            STT_MODEL_TINY
        }
    }

    /// Total RAM in bytes from /proc/meminfo (Linux). `None` off-Linux.
    pub fn detect_total_ram_bytes() -> Option<u64> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb * 1024);
            }
        }
        None
    }

    /// Resolved STT model path: explicit model wins; TinyASR takes
    /// its one pack on every tier; the Whisper fallback keeps the
    /// RAM pick.
    pub fn resolved_stt_model(&self) -> PathBuf {
        if let Some(m) = &self.stt_model {
            return m.clone();
        }
        if self.stt_engine != "whisper-cpp" {
            return self.stt_model_dir.join(STT_MODEL_TINYASR);
        }
        let name = match Self::detect_total_ram_bytes() {
            Some(total) => Self::stt_model_for_ram(total),
            None => STT_MODEL_TINY, // unknown RAM: take the small model
        };
        self.stt_model_dir.join(name)
    }

    /// Resolved TinyASR VAD path.
    pub fn resolved_stt_vad_model(&self) -> PathBuf {
        match &self.stt_vad_model {
            Some(m) => m.clone(),
            None => self.stt_model_dir.join(STT_VAD_MODEL),
        }
    }

    /// Default Piper voice file (Phase D): `<model_dir>/../voices/`
    /// — i.e. `/usr/share/opensolarpi/voice/voices/` on the Pi —
    /// with the provisional default voice name. Voices are installed
    /// by hand for now (see README); there is no voice-install step
    /// in `opensolar-voice-models` yet.
    pub fn default_tts_voice_path(&self) -> PathBuf {
        let dir = self
            .stt_model_dir
            .parent()
            .map(|p| p.join("voices"))
            .unwrap_or_else(|| PathBuf::from("voices"));
        dir.join(format!("{DEFAULT_TTS_VOICE_NAME}.onnx"))
    }

    /// Resolved Piper voice model: an explicit `tts.voice_model`
    /// wins; otherwise the default voice file when it is actually
    /// installed; otherwise `None` and replies stay text-only
    /// (today's behaviour — a missing file never switches the
    /// service to a broken Piper).
    pub fn resolved_tts_voice_model(&self) -> Option<PathBuf> {
        if let Some(m) = &self.tts_voice_model {
            return Some(m.clone());
        }
        let p = self.default_tts_voice_path();
        if p.exists() {
            Some(p)
        } else {
            None
        }
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_plan() {
        let cfg = VoiceConfig::default();
        assert_eq!(cfg.wake_word, "hey jarvis");
        assert_eq!(cfg.stt_engine, "tinyasr");
        assert_eq!(cfg.tts_engine, "piper");
        assert_eq!(cfg.daemon_url, "http://127.0.0.1:8080");
        assert_eq!(cfg.brain_engine, "hybrid");
        assert_eq!(cfg.brain_binary, "needle");
        assert_eq!(cfg.brain_confidence_threshold, DEFAULT_CONFIDENCE_THRESHOLD);
        assert_eq!(
            cfg.resolved_brain_tools_path(),
            PathBuf::from("/var/lib/opensolarpi/voice/needle-tools.json")
        );
        assert_eq!(
            cfg.resolved_brain_tool_index(),
            PathBuf::from("/var/lib/opensolarpi/voice/needle-tools.idx")
        );
        // TinyASR: one pack on every tier, no RAM pick.
        assert_eq!(
            cfg.resolved_stt_model(),
            cfg.stt_model_dir.join(STT_MODEL_TINYASR)
        );
    }

    #[test]
    fn stt_model_swaps_by_ram() {
        // 4 GB Pi -> tiny, 8 GB Pi -> base (plan §6).
        assert_eq!(
            VoiceConfig::stt_model_for_ram(4 * 1024 * 1024 * 1024),
            "ggml-tiny.en.bin"
        );
        assert_eq!(
            VoiceConfig::stt_model_for_ram(8 * 1024 * 1024 * 1024),
            "ggml-base.en.bin"
        );
        // Just under the boundary stays tiny.
        assert_eq!(
            VoiceConfig::stt_model_for_ram(STT_RAM_BOUNDARY_BYTES - 1),
            "ggml-tiny.en.bin"
        );
    }

    #[test]
    fn file_parsing_sets_wake_word_and_models() {
        let mut cfg = VoiceConfig::default();
        cfg.apply_file(
            "# voice.toml\n[wake]\nword = \"Hey Solar\"\nmodel = \"/models/hey_solar.onnx\"\n[stt]\nmodel = \"/models/ggml-tiny.en.bin\"\n[service]\nsilence_timeout_secs = 2.0\nunknown_key = \"ignored\"\n",
        )
        .unwrap();
        assert_eq!(cfg.wake_word, "Hey Solar");
        assert_eq!(
            cfg.wake_model,
            Some(PathBuf::from("/models/hey_solar.onnx"))
        );
        assert_eq!(
            cfg.stt_model,
            Some(PathBuf::from("/models/ggml-tiny.en.bin"))
        );
        assert_eq!(cfg.silence_timeout_secs, 2.0);
    }

    #[test]
    fn explicit_model_beats_ram_pick() {
        let cfg = VoiceConfig {
            stt_model: Some(PathBuf::from("/custom/model.bin")),
            ..VoiceConfig::default()
        };
        assert_eq!(cfg.resolved_stt_model(), PathBuf::from("/custom/model.bin"));
    }

    #[test]
    fn cloud_keys_are_rejected_not_ignored() {
        // A stale voice.toml that still has a [cloud] section must
        // fail loudly: voice is offline-only, so "enabled = true"
        // can never do anything any more.
        let mut cfg = VoiceConfig::default();
        let err = cfg
            .apply_file("[cloud]\nenabled = true\nprovider = \"grok\"\n")
            .unwrap_err();
        assert!(err.to_string().contains("offline-only"), "{err}");
        // Unknown non-cloud keys are still ignored (forward-compat).
        let mut cfg2 = VoiceConfig::default();
        cfg2.apply_file("[service]\nunknown_key = \"ignored\"\n")
            .unwrap();
    }

    #[test]
    fn ram_pick_uses_model_dir() {
        // TinyASR default: the one pack in the model dir.
        let cfg = VoiceConfig::default();
        let resolved = cfg.resolved_stt_model();
        assert!(resolved.starts_with(&cfg.stt_model_dir));
        assert_eq!(resolved.file_name().unwrap(), STT_MODEL_TINYASR);
        // Whisper fallback keeps the RAM pick.
        let cfg = VoiceConfig {
            stt_engine: "whisper-cpp".to_string(),
            ..VoiceConfig::default()
        };
        let resolved = cfg.resolved_stt_model();
        assert!(matches!(
            resolved.file_name().unwrap().to_str().unwrap(),
            "ggml-tiny.en.bin" | "ggml-base.en.bin"
        ));
    }

    #[test]
    fn phase_d_defaults() {
        let cfg = VoiceConfig::default();
        assert_eq!(cfg.idle_timeout_secs, DEFAULT_IDLE_TIMEOUT_SECS);
        assert_eq!(cfg.idle_timeout_secs, 300);
        assert_eq!(cfg.audit_log_max_bytes, DEFAULT_AUDIT_LOG_MAX_BYTES);
        assert_eq!(cfg.audit_log_keep_lines, DEFAULT_AUDIT_LOG_KEEP_LINES);
        // No voice installed in the test env: text-only, as today.
        assert_eq!(cfg.resolved_tts_voice_model(), None);
        assert_eq!(
            cfg.default_tts_voice_path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            "en_US-lessac-medium.onnx"
        );
    }

    #[test]
    fn phase_d_file_parsing() {
        let mut cfg = VoiceConfig::default();
        cfg.apply_file(
            "[service]\nidle_timeout_secs = 60\naudit_log_max_bytes = 2048\naudit_log_keep_lines = 10\n",
        )
        .unwrap();
        assert_eq!(cfg.idle_timeout_secs, 60);
        assert_eq!(cfg.audit_log_max_bytes, 2048);
        assert_eq!(cfg.audit_log_keep_lines, 10);
        assert!(cfg
            .apply_file("[service]\nidle_timeout_secs = soon\n")
            .is_err());
    }

    #[test]
    fn resolved_voice_prefers_explicit_then_installed_default() {
        let dir = std::env::temp_dir().join(format!("voice-d-test-{}", std::process::id()));
        let models = dir.join("models");
        let voices = dir.join("voices");
        std::fs::create_dir_all(&voices).unwrap();
        let default_voice = voices.join("en_US-lessac-medium.onnx");
        std::fs::write(&default_voice, b"fake onnx").unwrap();
        let cfg = VoiceConfig {
            stt_model_dir: models.clone(),
            ..VoiceConfig::default()
        };
        // Installed default voice is picked up with no explicit path.
        assert_eq!(cfg.resolved_tts_voice_model(), Some(default_voice));
        // An explicit path wins over the installed default.
        let explicit = dir.join("other.onnx");
        let cfg2 = VoiceConfig {
            stt_model_dir: models,
            tts_voice_model: Some(explicit.clone()),
            ..VoiceConfig::default()
        };
        assert_eq!(cfg2.resolved_tts_voice_model(), Some(explicit));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
