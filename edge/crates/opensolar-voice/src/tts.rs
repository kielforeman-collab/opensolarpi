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
    /// Which voice actually spoke last ("local" — voice is
    /// offline-only, so every reply is local Piper).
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
        let dir = crate::voice_tmp_dir();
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
        let out = crate::wait_with_timeout(child, std::time::Duration::from_secs(30), "piper")?;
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
        let dir = crate::voice_tmp_dir();
        std::fs::create_dir_all(&dir)?;
        let wav_path = dir.join("reply.wav");
        std::fs::write(&wav_path, &bytes)?;
        let play = Command::new(&self.player)
            .arg(&wav_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|child| {
                crate::wait_with_timeout(child, std::time::Duration::from_secs(30), "audio player")
                    .map(|out| out.status)
                    .map_err(|e| std::io::Error::other(e.to_string()))
            });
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
}
