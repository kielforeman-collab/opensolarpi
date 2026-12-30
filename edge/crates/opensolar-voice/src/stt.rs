//! Speech-to-text engines.
//!
//! Default: Telegram's TinyASR (vendored `tinyasr` crate, Apache-2.0),
//! embedded in-process — no subprocess, no whisper-cli to install.
//! One INT4 pack (`en-ru-uk.tzf`, 31.9 MiB gzipped) serves every RAM
//! tier; measured Dec 2026 on x86: model load ~0.75 s, 30-150 ms per
//! command utterance, ~63 MiB RSS (Whisper tiny/base via whisper.cpp
//! were 2.0-2.5 s / 242 MiB and 4.0-4.7 s / 372 MiB on the same
//! phrases, load included). The model loads lazily on first use and
//! stays resident in the listen process (~63 MiB, inside the plan's
//! budget); one-shot modes pay the load per turn and exit.
//!
//! Fallback: Whisper via whisper.cpp subprocess (`stt.engine =
//! "whisper-cpp"`), kept for boards where TinyASR misbehaves. Its
//! model is still RAM-picked (tiny below 6 GiB, base above).
//!
//! No model file is bundled in this repo: opensolar-voice-models
//! installs them. A missing file fails with a plain error naming
//! what is missing — the engine never pretends to have heard
//! something.

use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use crate::config::VoiceConfig;

/// A speech-to-text engine: PCM in, transcript out.
pub trait SttEngine: Send + Sync {
    fn transcribe(&self, pcm_16k_mono: &[i16]) -> Result<String>;
    /// Human-readable engine description for logs / `--check`.
    fn describe(&self) -> String;
}

/// Command phrases TinyASR's beam search is biased toward (its
/// context-phrase hotwords). The fixed command list is exactly the
/// vocabulary that matters; biasing is what keeps "panels" from
/// becoming "powers" on short utterances.
pub const COMMAND_PHRASES: &[&str] = &[
    "how much solar right now",
    "how much solar am I making",
    "tell me the current solar charge rate",
    "what's the battery at",
    "how full is the battery",
    "what is the state of charge",
    "what's the total load",
    "what is the load right now",
    "is the generator running",
    "how much solar today",
    "how much did we use today",
    "any alerts",
    "show power flow",
    "show the battery page",
    "how's the system",
    "how much power are the panels producing",
];

/// TinyASR embedded: lazy model load, then full-context decode of
/// each utterance with command-phrase biasing.
pub struct TinyAsrEngine {
    pub model: PathBuf,
    pub vad_model: PathBuf,
    pub language: String,
    pub threads: usize,
    loaded: Mutex<Option<tinyasr::Models>>,
}

impl TinyAsrEngine {
    pub fn new(model: &Path, vad_model: &Path, language: &str, threads: usize) -> Self {
        Self {
            model: model.to_path_buf(),
            vad_model: vad_model.to_path_buf(),
            language: language.to_string(),
            threads: threads.max(1),
            loaded: Mutex::new(None),
        }
    }

    fn ensure_loaded(&self) -> Result<std::sync::MutexGuard<'_, Option<tinyasr::Models>>> {
        let mut guard = self.loaded.lock().unwrap();
        if guard.is_none() {
            for f in [&self.model, &self.vad_model] {
                if !f.exists() {
                    return Err(anyhow!(
                        "TinyASR model file not found: {} (run opensolar-voice-models, or point stt.model/stt.vad_model at one)",
                        f.display()
                    ));
                }
            }
            let mut models = tinyasr::Models::load_file(&self.model, &self.vad_model)
                .map_err(|e| anyhow!("load TinyASR model {}: {e}", self.model.display()))?;
            models.set_threads(self.threads);
            *guard = Some(models);
        }
        Ok(guard)
    }
}

impl SttEngine for TinyAsrEngine {
    fn transcribe(&self, pcm: &[i16]) -> Result<String> {
        let guard = self.ensure_loaded()?;
        let models = guard.as_ref().unwrap();
        let audio: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
        let mut tr = tinyasr::Transcription::new(models, &self.language, tinyasr::DEFAULT_BEAM)
            .map_err(|e| anyhow!("TinyASR: {e}"))?;
        tr.set_context_phrases(COMMAND_PHRASES, 0.0);
        tr.push(&audio);
        tr.finish();
        let words: Vec<String> = tr
            .flat_map(|piece| piece.into_iter().map(|w| w.text))
            .collect();
        Ok(words.join(" ").trim().to_string())
    }

    fn describe(&self) -> String {
        format!(
            "tinyasr {} lang {} (vad {})",
            self.model.display(),
            self.language,
            self.vad_model.display()
        )
    }
}

/// Build the configured STT engine. Unknown engine names fail plainly
/// instead of silently picking one.
pub fn make_stt(config: &VoiceConfig) -> Result<Box<dyn SttEngine>> {
    match config.stt_engine.as_str() {
        "tinyasr" => Ok(Box::new(TinyAsrEngine::new(
            &config.resolved_stt_model(),
            &config.resolved_stt_vad_model(),
            &config.stt_language,
            config.stt_threads,
        ))),
        "whisper-cpp" => Ok(Box::new(WhisperCppEngine::new(
            &config.stt_binary,
            &config.resolved_stt_model(),
        ))),
        other => Err(anyhow!(
            "unknown stt engine {other:?} (want tinyasr or whisper-cpp)"
        )),
    }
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
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| {
                anyhow!(
                    "run whisper.cpp `{}`: {e} (is whisper.cpp installed?)",
                    self.binary
                )
            })?;
        let out =
            crate::wait_with_timeout(out, std::time::Duration::from_secs(120), "whisper.cpp")?;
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
    fn tinyasr_missing_model_fails_plainly() {
        let engine = TinyAsrEngine::new(
            Path::new("/nonexistent/en-ru-uk.tzf"),
            Path::new("/nonexistent/silero_vad.onnx"),
            "en",
            4,
        );
        let err = engine.transcribe(&[0i16; 160]).unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
    }

    #[test]
    fn make_stt_rejects_unknown_engine() {
        let mut cfg = VoiceConfig {
            stt_engine: "bogus".to_string(),
            ..VoiceConfig::default()
        };
        assert!(make_stt(&cfg).is_err());
        cfg.stt_engine = "tinyasr".to_string();
        assert!(make_stt(&cfg).unwrap().describe().contains("tinyasr"));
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
