//! Wake-word detection (plan §4).
//!
//! The detector is the only piece that stays resident (plan §1 — idle
//! ≤ ~60 MB, the openWakeWord figure). Default is openWakeWord with its
//! built-in hey_jarvis model ("hey jarvis", decided Dec 7, 2026 — no
//! custom training needed); the word is a setting, and changing it
//! selects the matching model and restarts just the listener.
//!
//! The adapter shells out to the configured wake-word command, streams
//! it 16 kHz mono PCM on stdin, and treats a detection line on stdout
//! as a wake event. The exact openWakeWord invocation is a config value
//! (`wake.command` / `wake.args`) because it depends on how the Pi image
//! installs it — this adapter is honest about that: until it is proven
//! against a real openWakeWord install on a Pi (Phase D, mic hardware),
//! `--check` reports the detector as unproven when the binary is absent.

use anyhow::{anyhow, Result};
use std::io::Write;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use crate::audio::{AudioSource, FRAME_SAMPLES};

/// A wake-word detector: blocks until the wake word is heard.
pub trait WakeWordDetector: Send {
    /// Block until the wake word fires, or an error occurs. The detector
    /// reads PCM from `audio` while listening.
    fn wait_for_wake(&mut self, audio: &mut dyn AudioSource) -> Result<()>;
    fn describe(&self) -> String;
}

/// openWakeWord adapter: pipe PCM to the detector process, watch stdout
/// for a detection line. The detector is expected to print a line
/// containing `detection` (or exit 0) when the wake word fires.
pub struct OpenWakeWordDetector {
    pub command: String,
    pub args: Vec<String>,
    pub model: Option<std::path::PathBuf>,
    pub wake_word: String,
}

impl OpenWakeWordDetector {
    /// Feed audio frames to the detector process until it reports a
    /// wake event. `audio` is the mic source.
    fn wait_for_wake_impl(&mut self, audio: &mut dyn AudioSource) -> Result<()> {
        let mut cmd = Command::new(&self.command);
        cmd.args(&self.args);
        if let Some(m) = &self.model {
            cmd.arg("--model").arg(m);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                anyhow!(
                    "run wake-word detector `{}`: {e} (is openWakeWord installed? see --check)",
                    self.command
                )
            })?;
        let mut stdin: ChildStdin = child.stdin.take().unwrap();
        let stdout: ChildStdout = child.stdout.take().unwrap();
        let fired = Arc::new(AtomicBool::new(false));
        let fired_reader = Arc::clone(&fired);
        let reader = thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(l) if l.to_lowercase().contains("detection") => {
                        fired_reader.store(true, Ordering::SeqCst);
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });
        let mut result = Ok(());
        loop {
            if fired.load(Ordering::SeqCst) {
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        break; // detector exited 0: treat as a wake event
                    }
                    result = Err(anyhow!(
                        "wake-word detector `{}` exited with {status}",
                        self.command
                    ));
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    result = Err(anyhow!("wake-word detector wait: {e}"));
                    break;
                }
            }
            match audio.next_frame()? {
                Some(frame) => {
                    let mut bytes = Vec::with_capacity(FRAME_SAMPLES * 2);
                    for s in &frame {
                        bytes.extend_from_slice(&s.to_le_bytes());
                    }
                    if stdin.write_all(&bytes).is_err() {
                        result = Err(anyhow!("wake-word detector closed stdin"));
                        break;
                    }
                }
                None => {
                    result = Err(anyhow!("audio source ended before wake word"));
                    break;
                }
            }
        }
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
        result
    }
}

impl WakeWordDetector for OpenWakeWordDetector {
    fn wait_for_wake(&mut self, audio: &mut dyn AudioSource) -> Result<()> {
        self.wait_for_wake_impl(audio)
    }

    fn describe(&self) -> String {
        format!(
            "openWakeWord ({}) wake word {:?}",
            self.command, self.wake_word
        )
    }
}

/// Detector that fires immediately. Used by `--text` / `--wav` modes
/// and tests, where there is no mic to listen to.
pub struct ImmediateDetector;

impl WakeWordDetector for ImmediateDetector {
    fn wait_for_wake(&mut self, _audio: &mut dyn AudioSource) -> Result<()> {
        Ok(())
    }

    fn describe(&self) -> String {
        "immediate (no wake word — text/wav mode)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_detector_fires_at_once() {
        struct NoAudio;
        impl AudioSource for NoAudio {
            fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
                Ok(None)
            }
        }
        assert!(ImmediateDetector.wait_for_wake(&mut NoAudio).is_ok());
    }
}
