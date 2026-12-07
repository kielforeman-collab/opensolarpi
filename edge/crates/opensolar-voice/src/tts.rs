//! Text-to-speech engines (plan §4).
//!
//! B1 uses Piper locally (the default voice and the offline fallback).
//! Like STT, Piper runs as a short-lived subprocess per reply and exits
//! afterwards. The voice is a setting (config `tts.voice_model`); Kiel
//! picks a voice after hearing samples (Phase D). Until a voice model
//! is installed, the service logs the reply instead of speaking it —
//! the command still works, it just stays silent.

use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::process::Command;

/// A text-to-speech engine: text in, speech out.
pub trait TtsEngine: Send + Sync {
    fn speak(&self, text: &str) -> Result<()>;
    fn describe(&self) -> String;
    /// Which voice actually spoke last ("local" by default). The
    /// cloud engine overrides this so the audit log can record
    /// cloud vs local per reply (the LOCAL/CLOUD chip, plan §8 B3).
    fn spoke_via(&self) -> String {
        "local".to_string()
    }
}

/// Synthesize text to audio bytes without playing them. Piper
/// implements this; the Wyoming server (§8 B3) streams the bytes
/// back to the client instead of playing them on the Pi.
pub trait WavSynth: Send + Sync {
    fn synthesize(&self, text: &str) -> Result<Vec<u8>>;
}

/// Piper: `echo <text> | piper --model <voice.onnx> --output_file out.wav`,
/// then play the wav with the configured player.
pub struct PiperEngine {
    pub binary: String,
    pub voice_model: PathBuf,
    pub player: String,
}

impl WavSynth for PiperEngine {
    fn synthesize(&self, text: &str) -> Result<Vec<u8>> {
        if !self.voice_model.exists() {
            return Err(anyhow!(
                "Piper voice model not found: {} (pick a voice in Settings → Voice, or leave TTS off)",
                self.voice_model.display()
            ));
        }
        let dir = std::env::temp_dir().join(format!("opensolar-voice-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let wav_path = dir.join("reply.wav");
        let out = Command::new(&self.binary)
            .arg("--model")
            .arg(&self.voice_model)
            .arg("--output_file")
            .arg(&wav_path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| anyhow!("run piper `{}`: {e} (is Piper installed?)", self.binary))?;
        let mut child = out;
        use std::io::Write;
        child.stdin.as_mut().unwrap().write_all(text.as_bytes())?;
        // Close stdin so Piper sees end-of-input.
        drop(child.stdin.take());
        let out = child.wait_with_output()?;
        if !out.status.success() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(anyhow!(
                "piper failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            ));
        }
        let bytes = std::fs::read(&wav_path)?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(bytes)
    }
}

impl TtsEngine for PiperEngine {
    fn speak(&self, text: &str) -> Result<()> {
        let bytes = self.synthesize(text)?;
        // Play the wav: write it back to a temp file for the player.
        let dir = std::env::temp_dir().join(format!("opensolar-voice-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let wav_path = dir.join("reply.wav");
        std::fs::write(&wav_path, &bytes)?;
        let play = Command::new(&self.player)
            .arg(&wav_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = std::fs::remove_dir_all(&dir);
        match play {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(anyhow!("audio player {} exited {s}", self.player)),
            Err(e) => Err(anyhow!(
                "run audio player `{}`: {e} (is a player installed?)",
                self.player
            )),
        }
    }

    fn describe(&self) -> String {
        format!("piper {} voice {}", self.binary, self.voice_model.display())
    }
}

/// Cloud TTS with Piper fallback (plan §12). When the cloud provider
/// is configured and the monitor says online, the reply text is sent
/// to the provider and the returned audio is played; any failure —
/// offline, auth, timeout — falls back to the inner engine (Piper)
/// for the same reply, no restart. Only the reply *text* leaves the
/// Pi; the provider's key travels the same 0600 `-K` file as the
/// cloud brain's (see `cloud.rs`).
pub struct CloudTts {
    /// Provider preset (see `cloud::cloud_tts_provider`).
    pub provider: &'static crate::cloud::CloudTtsProvider,
    /// Base URL override (tests point at a mock server).
    pub base_url: String,
    /// Voice id/name (preset default or `cloud.tts_voice`).
    pub voice: String,
    /// BYO API key (falls back to the cloud LLM key when unset).
    pub api_key: Option<crate::config::SecretString>,
    /// Seconds before a cloud TTS call times out.
    pub timeout_secs: u64,
    /// Shared with the brain: one connectivity check serves both.
    pub monitor: crate::cloud::ConnectivityMonitor,
    /// Local fallback engine (Piper, or LogTts when no voice).
    pub inner: Box<dyn TtsEngine>,
    /// Command that plays an audio file (config `tts.player`,
    /// default `aplay`) — used for the cloud audio bytes.
    pub player: String,
    /// Which voice spoke last, for the audit log.
    last_via: std::sync::Mutex<String>,
}

impl CloudTts {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        provider: &'static crate::cloud::CloudTtsProvider,
        base_url: String,
        voice: String,
        api_key: Option<crate::config::SecretString>,
        timeout_secs: u64,
        monitor: crate::cloud::ConnectivityMonitor,
        inner: Box<dyn TtsEngine>,
        player: String,
    ) -> Self {
        Self {
            provider,
            base_url,
            voice,
            api_key,
            timeout_secs,
            monitor,
            inner,
            player,
            last_via: Default::default(),
        }
    }

    fn set_via(&self, via: &str) {
        *self.last_via.lock().unwrap() = via.to_string();
    }
}

impl TtsEngine for CloudTts {
    fn speak(&self, text: &str) -> Result<()> {
        if self.monitor.is_online() {
            let key = self.api_key.as_ref().map(|k| k.as_str());
            match self.provider.synthesize(
                &self.base_url,
                &self.voice,
                key,
                text,
                self.timeout_secs,
            ) {
                Ok(bytes) => {
                    // Play the cloud audio with the configured player.
                    let dir = std::env::temp_dir()
                        .join(format!("opensolar-voice-{}", std::process::id()));
                    std::fs::create_dir_all(&dir)?;
                    let path = dir.join("cloud-reply.mp3");
                    std::fs::write(&path, &bytes)?;
                    // Play the cloud audio with the configured
                    // player (same one Piper uses).
                    let player = self.player.as_str();
                    let play = Command::new(player)
                        .arg(&path)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                    let _ = std::fs::remove_dir_all(&dir);
                    match play {
                        Ok(s) if s.success() => {
                            self.set_via(&format!("cloud-{}", self.provider.name));
                            return Ok(());
                        }
                        Ok(s) => eprintln!(
                            "voice: cloud audio player {player} exited {s}; falling back to local TTS"
                        ),
                        Err(e) => eprintln!(
                            "voice: cloud audio player {player} failed ({e}); falling back to local TTS"
                        ),
                    }
                }
                Err(e) => {
                    eprintln!("voice: cloud TTS failed ({e}); falling back to local TTS");
                }
            }
        }
        let r = self.inner.speak(text);
        if r.is_ok() {
            self.set_via("local");
        }
        r
    }

    fn describe(&self) -> String {
        format!(
            "cloud {} voice {} (fallback: {})",
            self.provider.name,
            self.voice,
            self.inner.describe()
        )
    }

    fn spoke_via(&self) -> String {
        self.last_via.lock().unwrap().clone()
    }
}

/// Fallback / proof engine: prints the reply instead of speaking it.
/// Used when no Piper voice model is configured, and by `--text` mode.
/// Writes to stderr so the reply itself stays the command's stdout.
pub struct LogTts;

impl TtsEngine for LogTts {
    fn speak(&self, text: &str) -> Result<()> {
        eprintln!("SPEAK: {text}");
        Ok(())
    }

    fn describe(&self) -> String {
        "log TTS (prints replies, no audio)".to_string()
    }
}

/// A TTS that records replies instead of speaking — for tests and for
/// the `--text` proof path when no audio output is wanted.
#[derive(Default)]
pub struct RecordingTts {
    pub replies: std::sync::Mutex<Vec<String>>,
}

impl RecordingTts {
    pub fn spoken(&self) -> Vec<String> {
        self.replies.lock().unwrap().clone()
    }
}

impl TtsEngine for RecordingTts {
    fn speak(&self, text: &str) -> Result<()> {
        self.replies.lock().unwrap().push(text.to_string());
        Ok(())
    }

    fn describe(&self) -> String {
        "recording TTS (test)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_voice_model_fails_plainly() {
        let engine = PiperEngine {
            binary: "piper".to_string(),
            voice_model: PathBuf::from("/nonexistent/voice.onnx"),
            player: "aplay".to_string(),
        };
        let err = engine.speak("hello").unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
    }

    #[test]
    fn log_tts_prints_and_succeeds() {
        assert!(LogTts.speak("Battery is at 75 percent.").is_ok());
    }

    #[test]
    fn cloud_tts_falls_back_when_offline() {
        use crate::cloud::{cloud_tts_provider, ConnectivityMonitor};
        let monitor = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
        monitor.set_for_test(false); // offline: cloud never attempted
        let inner = RecordingTts::default();
        let engine = CloudTts {
            provider: cloud_tts_provider("openai").unwrap(),
            base_url: "http://127.0.0.1:1/v1".to_string(),
            voice: "alloy".to_string(),
            api_key: None,
            timeout_secs: 1,
            monitor,
            inner: Box::new(inner),
            player: "true".to_string(),
            last_via: Default::default(),
        };
        assert!(engine.speak("Battery is at 75 percent.").is_ok());
        assert_eq!(engine.spoke_via(), "local");
    }

    #[test]
    fn cloud_tts_fails_over_when_provider_down() {
        use crate::cloud::{cloud_tts_provider, ConnectivityMonitor};
        let monitor = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
        monitor.set_for_test(true); // online, but nothing listens
        let inner = RecordingTts::default();
        let engine = CloudTts {
            provider: cloud_tts_provider("openai").unwrap(),
            base_url: "http://127.0.0.1:1/v1".to_string(),
            voice: "alloy".to_string(),
            api_key: None,
            timeout_secs: 1,
            monitor,
            inner: Box::new(inner),
            player: "true".to_string(),
            last_via: Default::default(),
        };
        // Provider unreachable: the local voice still speaks the reply.
        assert!(engine.speak("Battery is at 75 percent.").is_ok());
        assert_eq!(engine.spoke_via(), "local");
    }
}
