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

/// An API key that never prints its value: `Debug` shows only
/// `[redacted]` (or `(unset)`), so `--print-config` and log lines can
/// never leak a key. The key is only ever handed to `curl` via a
/// 0600 config file (see `cloud.rs`), never on a command line.
#[derive(Clone, Default)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            write!(f, "(unset)")
        } else {
            write!(f, "[redacted]")
        }
    }
}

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

/// RAM boundary for the STT model pick (plan §6): below this the 4 GB
/// stack applies (Whisper tiny); at or above it, the 8 GB stack (Whisper
/// base). The brain stays the same in both tiers in this phase — the
/// hybrid (classifier + Needle) — so only the ears swap.
pub const STT_RAM_BOUNDARY_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// Whisper.cpp model file names (plan §3, V1/V2).
pub const STT_MODEL_TINY: &str = "ggml-tiny.en.bin";
pub const STT_MODEL_BASE: &str = "ggml-base.en.bin";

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
    /// STT engine: "whisper-cpp" (only engine in B1).
    pub stt_engine: String,
    /// whisper.cpp binary (default: `whisper-cli`).
    pub stt_binary: String,
    /// Explicit STT model file. If unset, picked from detected RAM.
    pub stt_model: Option<PathBuf>,
    /// Directory the RAM-picked model is looked for in.
    pub stt_model_dir: PathBuf,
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
    /// tools.json path for Needle. Default: inside `stt_model_dir`
    /// (`needle-tools.json`); the service writes it from the embedded
    /// constant at startup, so it is always (re)creatable.
    pub brain_tools_path: Option<PathBuf>,
    /// Persisted Needle tool-embedding index, if set. Default: next
    /// to the tools file (`needle-tools.idx`).
    pub brain_tool_index: Option<PathBuf>,
    /// Below this confidence a Needle call is a refusal, not a guess.
    pub brain_confidence_threshold: f64,
    /// Cloud brain (Phase B3, plan §11): off by default. When enabled,
    /// novel phrasing the classifier can't match goes to a cloud LLM
    /// (OpenAI-compatible chat API) instead of local Needle, and falls
    /// back to Needle automatically when offline or the call fails.
    /// Wake word and STT stay local in both modes; only the
    /// transcript + the read-only snapshot the local model would have
    /// seen leave the Pi. No audio leaves the Pi.
    pub cloud_enabled: bool,
    /// Cloud provider preset name (see `cloud::cloud_provider`):
    /// "openai", "grok", "gemini", "mistral", "deepseek",
    /// "openrouter" (Claude lives here — its native API is not
    /// OpenAI-compatible), or "ollama" (LAN, no key, no cloud).
    pub cloud_provider: String,
    /// Cloud model override. Unset → the preset's default model.
    pub cloud_model: Option<String>,
    /// Cloud base URL override. Unset → the preset's base URL.
    /// Points at a mock server in tests.
    pub cloud_base_url: Option<String>,
    /// Bring-your-own API key for the cloud provider. Env
    /// `OPENSOLAR_VOICE_CLOUD_API_KEY` wins over the file; the key is
    /// never logged or printed (see `SecretString`).
    pub cloud_api_key: Option<SecretString>,
    /// Seconds before a cloud LLM call times out (then one retry,
    /// then local fallback).
    pub cloud_llm_timeout_secs: u64,
    /// Seconds between connectivity re-checks (plan §11: DNS + HTTPS
    /// HEAD to the provider; two consecutive failures = offline).
    pub cloud_check_interval_secs: u64,
    /// Cloud TTS provider (plan §12): "elevenlabs", "openai",
    /// "google", "speechify", or "grok". Unset → local Piper only.
    /// When set and online, replies use the cloud voice; when offline
    /// or the call fails, Piper speaks instead. Only the reply *text*
    /// leaves the Pi — never audio of Kiel.
    pub cloud_tts_provider: Option<String>,
    /// Cloud TTS voice id/name (provider-specific; see README).
    pub cloud_tts_voice: Option<String>,
    /// Cloud TTS base URL override (tests point at a mock server).
    pub cloud_tts_base_url: Option<String>,
    /// Bring-your-own API key for the cloud TTS provider. Defaults
    /// to `cloud_api_key` when unset (same provider, same key).
    pub cloud_tts_api_key: Option<SecretString>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            wake_word: DEFAULT_WAKE_WORD.to_string(),
            wake_model: None,
            wake_command: "openwakeword".to_string(),
            wake_args: Vec::new(),
            stt_engine: "whisper-cpp".to_string(),
            stt_binary: "whisper-cli".to_string(),
            stt_model: None,
            stt_model_dir: PathBuf::from("/usr/share/opensolarpi/voice/models"),
            tts_engine: "piper".to_string(),
            tts_binary: "piper".to_string(),
            tts_voice_model: None,
            tts_player: "aplay".to_string(),
            mcp_server_binary: "opensolarpi-mcp-server".to_string(),
            daemon_url: "http://127.0.0.1:18081".to_string(),
            daemon_token: None,
            audio_source_command: "ffmpeg -v error -f alsa -i default -ac 1 -ar 16000 -f s16le -"
                .to_string(),
            audit_log: PathBuf::from("/var/log/opensolarpi/voice-audit.jsonl"),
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
            cloud_enabled: false,
            cloud_provider: "openai".to_string(),
            cloud_model: None,
            cloud_base_url: None,
            cloud_api_key: None,
            cloud_llm_timeout_secs: 10,
            cloud_check_interval_secs: 30,
            cloud_tts_provider: None,
            cloud_tts_voice: None,
            cloud_tts_base_url: None,
            cloud_tts_api_key: None,
        }
    }
}

impl VoiceConfig {
    /// Resolved Needle tools file path: explicit path wins, otherwise
    /// `needle-tools.json` inside the STT model directory.
    pub fn resolved_brain_tools_path(&self) -> PathBuf {
        match &self.brain_tools_path {
            Some(p) => p.clone(),
            None => self.stt_model_dir.join("needle-tools.json"),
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
        match key {
            "wake.word" => self.wake_word = value.to_string(),
            "wake.model" => self.wake_model = Some(PathBuf::from(value)),
            "wake.command" => self.wake_command = value.to_string(),
            "wake.args" => self.wake_args = value.split_whitespace().map(str::to_string).collect(),
            "stt.engine" => self.stt_engine = value.to_string(),
            "stt.binary" => self.stt_binary = value.to_string(),
            "stt.model" => self.stt_model = Some(PathBuf::from(value)),
            "stt.model_dir" => self.stt_model_dir = PathBuf::from(value),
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
            "cloud.enabled" => {
                self.cloud_enabled = parse_bool(value)
                    .ok_or_else(|| anyhow!("cloud.enabled is not true/false: {value}"))?
            }
            "cloud.provider" => self.cloud_provider = value.to_string(),
            "cloud.model" => self.cloud_model = Some(value.to_string()),
            "cloud.base_url" => self.cloud_base_url = Some(value.to_string()),
            "cloud.api_key" => self.cloud_api_key = Some(SecretString::new(value.to_string())),
            "cloud.llm_timeout_secs" => {
                self.cloud_llm_timeout_secs = value
                    .parse()
                    .map_err(|_| anyhow!("cloud.llm_timeout_secs is not a number: {value}"))?
            }
            "cloud.check_interval_secs" => {
                self.cloud_check_interval_secs = value
                    .parse()
                    .map_err(|_| anyhow!("cloud.check_interval_secs is not a number: {value}"))?
            }
            "cloud.tts_provider" => self.cloud_tts_provider = Some(value.to_string()),
            "cloud.tts_voice" => self.cloud_tts_voice = Some(value.to_string()),
            "cloud.tts_base_url" => self.cloud_tts_base_url = Some(value.to_string()),
            "cloud.tts_api_key" => {
                self.cloud_tts_api_key = Some(SecretString::new(value.to_string()))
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
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_DAEMON_TOKEN") {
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
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_ENABLED") {
            if let Some(b) = parse_bool(&v) {
                self.cloud_enabled = b;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_PROVIDER") {
            if !v.is_empty() {
                self.cloud_provider = v;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_MODEL") {
            if !v.is_empty() {
                self.cloud_model = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_BASE_URL") {
            if !v.is_empty() {
                self.cloud_base_url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_API_KEY") {
            if !v.is_empty() {
                self.cloud_api_key = Some(SecretString::new(v));
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_TTS_PROVIDER") {
            if !v.is_empty() {
                self.cloud_tts_provider = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_TTS_VOICE") {
            if !v.is_empty() {
                self.cloud_tts_voice = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_TTS_BASE_URL") {
            if !v.is_empty() {
                self.cloud_tts_base_url = Some(v);
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CLOUD_TTS_API_KEY") {
            if !v.is_empty() {
                self.cloud_tts_api_key = Some(SecretString::new(v));
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_IDLE_TIMEOUT_SECS") {
            if let Ok(n) = v.parse::<u64>() {
                self.idle_timeout_secs = n;
            }
        }
        if let Ok(v) = std::env::var("OPENSOLAR_VOICE_CONFIG") {
            if !v.is_empty() {
                if let Ok(cfg) = Self::load(Some(Path::new(&v))) {
                    *self = cfg;
                }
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

    /// Resolved STT model path: explicit model wins, otherwise the
    /// RAM-picked model inside `stt_model_dir`.
    pub fn resolved_stt_model(&self) -> PathBuf {
        if let Some(m) = &self.stt_model {
            return m.clone();
        }
        let name = match Self::detect_total_ram_bytes() {
            Some(total) => Self::stt_model_for_ram(total),
            None => STT_MODEL_TINY, // unknown RAM: take the small model
        };
        self.stt_model_dir.join(name)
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

/// Parse "true"/"false" (also "1"/"0", "yes"/"no", "on"/"off").
/// `None` when the value is none of those.
fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl VoiceConfig {
    /// The API key the cloud TTS step uses: its own key when set,
    /// otherwise the cloud LLM key (same provider, same key).
    pub fn resolved_cloud_tts_api_key(&self) -> Option<&SecretString> {
        self.cloud_tts_api_key
            .as_ref()
            .or(self.cloud_api_key.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_plan() {
        let cfg = VoiceConfig::default();
        assert_eq!(cfg.wake_word, "hey jarvis");
        assert_eq!(cfg.stt_engine, "whisper-cpp");
        assert_eq!(cfg.tts_engine, "piper");
        assert_eq!(cfg.daemon_url, "http://127.0.0.1:18081");
        assert_eq!(cfg.brain_engine, "hybrid");
        assert_eq!(cfg.brain_binary, "needle");
        assert_eq!(cfg.brain_confidence_threshold, DEFAULT_CONFIDENCE_THRESHOLD);
        assert_eq!(
            cfg.resolved_brain_tools_path(),
            cfg.stt_model_dir.join("needle-tools.json")
        );
        assert_eq!(
            cfg.resolved_brain_tool_index(),
            cfg.stt_model_dir.join("needle-tools.idx")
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
    fn cloud_defaults_are_off_and_key_is_redacted() {
        let cfg = VoiceConfig::default();
        assert!(!cfg.cloud_enabled);
        assert_eq!(cfg.cloud_provider, "openai");
        assert_eq!(cfg.cloud_llm_timeout_secs, 10);
        assert_eq!(cfg.cloud_check_interval_secs, 30);
        assert!(cfg.cloud_tts_provider.is_none());
        // A key never prints, even via the derived Debug of the config.
        let keyed = VoiceConfig {
            cloud_api_key: Some(SecretString::new("sk-very-secret".to_string())),
            ..VoiceConfig::default()
        };
        let dbg = format!("{keyed:?}");
        assert!(!dbg.contains("sk-very-secret"), "{dbg}");
        assert!(dbg.contains("[redacted]"), "{dbg}");
    }

    #[test]
    fn cloud_file_parsing() {
        let mut cfg = VoiceConfig::default();
        cfg.apply_file(
            "[cloud]\nenabled = true\nprovider = \"grok\"\nmodel = \"grok-4\"\napi_key = \"xai-test\"\nllm_timeout_secs = 5\ntts_provider = \"elevenlabs\"\ntts_voice = \"rachel\"\n",
        )
        .unwrap();
        assert!(cfg.cloud_enabled);
        assert_eq!(cfg.cloud_provider, "grok");
        assert_eq!(cfg.cloud_model.as_deref(), Some("grok-4"));
        assert_eq!(
            cfg.cloud_api_key.as_ref().map(|k| k.as_str()),
            Some("xai-test")
        );
        assert_eq!(cfg.cloud_llm_timeout_secs, 5);
        assert_eq!(cfg.cloud_tts_provider.as_deref(), Some("elevenlabs"));
        assert_eq!(cfg.cloud_tts_voice.as_deref(), Some("rachel"));
        // TTS key falls back to the LLM key when unset.
        assert_eq!(
            cfg.resolved_cloud_tts_api_key().map(|k| k.as_str()),
            Some("xai-test")
        );
        // Bad booleans are an error, not a silent default.
        let mut cfg2 = VoiceConfig::default();
        assert!(cfg2.apply_file("[cloud]\nenabled = maybe\n").is_err());
    }

    #[test]
    fn ram_pick_uses_model_dir() {
        let cfg = VoiceConfig::default();
        let resolved = cfg.resolved_stt_model();
        assert!(resolved.starts_with(&cfg.stt_model_dir));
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
