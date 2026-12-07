//! Speech-to-text engines (plan §3).
//!
//! B1 uses Whisper `tiny.en` via whisper.cpp (option V1, the 4 GB pick).
//! The engine runs as a short-lived subprocess per utterance and exits
//! afterwards — nothing sits in RAM "just in case" (plan §1). The model
//! file is picked by detected RAM (config): tiny below 6 GiB, base above
//! (the 8 GB pick; Phase C wires the installer to the same rule).
//!
//! No whisper.cpp binary or model file is bundled in this repo: the
//! installer / Pi image provides them. If either is missing, `transcribe`
//! fails with a plain error naming what is missing — it never pretends
//! to have heard something.

use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A speech-to-text engine: PCM in, transcript out.
pub trait SttEngine: Send + Sync {
    fn transcribe(&self, pcm_16k_mono: &[i16]) -> Result<String>;
    /// Human-readable engine description for logs / `--check`.
    fn describe(&self) -> String;
}

/// Whisper.cpp via its CLI (`whisper-cli -m <model> -f <wav> --output-txt`).
pub struct WhisperCppEngine {
    pub binary: String,
    pub model: PathBuf,
}

impl WhisperCppEngine {
    pub fn new(binary: &str, model: &Path) -> Self {
        Self {
            binary: binary.to_string(),
            model: model.to_path_buf(),
        }
    }
}

impl SttEngine for WhisperCppEngine {
    fn transcribe(&self, pcm: &[i16]) -> Result<String> {
        if !self.model.exists() {
            return Err(anyhow!(
                "Whisper model file not found: {} (install it, or point stt.model at one)",
                self.model.display()
            ));
        }
        let dir = crate::voice_tmp_dir();
        std::fs::create_dir_all(&dir)?;
        let wav_path = dir.join("utterance.wav");
        std::fs::write(&wav_path, crate::audio::write_wav_16k(pcm))?;
        let out = Command::new(&self.binary)
            .arg("-m")
            .arg(&self.model)
            .arg("-f")
            .arg(&wav_path)
            .arg("--output-txt")
            .arg("-np") // no progress chatter on stdout
            .output()
            .map_err(|e| {
                anyhow!(
                    "run whisper.cpp `{}`: {e} (is whisper.cpp installed?)",
                    self.binary
                )
            })?;
        // --output-txt writes utterance.wav.txt next to the wav; -np
        // suppresses the transcript on stdout, so the .txt file is the
        // only copy — read it BEFORE the temp dir is removed.
        let txt_path = dir.join("utterance.wav.txt");
        let txt = std::fs::read_to_string(&txt_path).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        if !out.status.success() {
            return Err(anyhow!(
                "whisper.cpp failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            ));
        }
        // Prefer the .txt file (always written with --output-txt);
        // fall back to stdout lines (e.g. older whisper.cpp builds).
        if !txt.trim().is_empty() {
            return Ok(txt.trim().to_string());
        }
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let text = stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('['))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(text.trim().to_string())
    }

    fn describe(&self) -> String {
        format!("whisper.cpp {} model {}", self.binary, self.model.display())
    }
}

/// Test / proof engine: always returns a fixed transcript. Used by the
/// pipeline tests and by `--text` mode's unit path — never in `listen`.
pub struct StubStt {
    pub transcript: String,
}

impl SttEngine for StubStt {
    fn transcribe(&self, _pcm: &[i16]) -> Result<String> {
        Ok(self.transcript.clone())
    }

    fn describe(&self) -> String {
        "stub STT (fixed transcript)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_fails_plainly() {
        let engine =
            WhisperCppEngine::new("whisper-cli", Path::new("/nonexistent/ggml-tiny.en.bin"));
        let err = engine.transcribe(&[0i16; 160]).unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
    }

    #[test]
    fn stub_returns_its_transcript() {
        let engine = StubStt {
            transcript: "what's the battery at".to_string(),
        };
        assert_eq!(engine.transcribe(&[]).unwrap(), "what's the battery at");
    }

    #[test]
    fn tmp_dirs_are_unique_across_threads() {
        // F1: the old shared `opensolar-voice-{pid}` dir let parallel
        // calls overwrite each other's audio and delete the dir
        // mid-flight; every call must get its own dir.
        let handles: Vec<_> = (0..16)
            .map(|_| std::thread::spawn(crate::voice_tmp_dir))
            .collect();
        let mut dirs = std::collections::HashSet::new();
        for h in handles {
            assert!(dirs.insert(h.join().unwrap()));
        }
        assert_eq!(dirs.len(), 16);
    }
}
