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
    /// Wait until the wake word fires or `deadline` passes (Phase D
    /// idle timeout). Returns `true` when the word fired, `false` on
    /// timeout — the detector process is stopped either way, so a
    /// timeout is a clean place for the caller to recycle idle state
    /// and wait again. The default waits forever, like `wait_for_wake`.
    fn wait_for_wake_deadline(
        &mut self,
        audio: &mut dyn AudioSource,
        _deadline: std::time::Instant,
    ) -> Result<bool> {
        self.wait_for_wake(audio)?;
        Ok(true)
    }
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
    /// wake event. `audio` is the mic source. With a deadline, stops
    /// at the deadline instead and reports `false` (no wake word) —
    /// the child is killed either way, so the detector never lingers.
    fn wait_for_wake_impl(
        &mut self,
        audio: &mut dyn AudioSource,
        deadline: Option<std::time::Instant>,
    ) -> Result<bool> {
        let mut cmd = Command::new(&self.command);
        cmd.args(&self.args);
        if let Some(m) = &self.model {
            cmd.arg("--model").arg(m);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                anyhow!(
                    "run wake-word detector `{}`: {e} (is openWakeWord installed? see --check)",
                    self.command
                )
            })?;
        let stdin: ChildStdin = child.stdin.take().unwrap();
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
        // Stdin writes run on their own thread: a detector that stops
        // reading must never wedge the wait loop (and its deadline) in
        // a blocking write. Frames go over an unbounded channel — the
        // real mic paces them at 100 frames/s — and the writer exits
        // when the channel closes or the child dies.
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let writer = thread::spawn(move || {
            let mut stdin = stdin;
            while let Ok(bytes) = rx.recv() {
                if stdin.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        let mut result = Ok(());
        let mut timed_out = false;
        loop {
            if fired.load(Ordering::SeqCst) {
                break;
            }
            if let Some(d) = deadline {
                if std::time::Instant::now() >= d {
                    timed_out = true;
                    break;
                }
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
                    if tx.send(bytes).is_err() {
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
        drop(tx);
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
        let _ = writer.join();
        if timed_out {
            // A detector error at the same moment still wins over the
            // timeout — a broken detector must not look like idle.
            result?;
            return Ok(false);
        }
        result.map(|()| true)
    }
}

impl WakeWordDetector for OpenWakeWordDetector {
    fn wait_for_wake(&mut self, audio: &mut dyn AudioSource) -> Result<()> {
        self.wait_for_wake_impl(audio, None)?;
        Ok(())
    }

    fn wait_for_wake_deadline(
        &mut self,
        audio: &mut dyn AudioSource,
        deadline: std::time::Instant,
    ) -> Result<bool> {
        self.wait_for_wake_impl(audio, Some(deadline))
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

    /// A silent mic, forever: 10 ms frames of zeros, paced like a
    /// real mic (100 frames/s) so the wait loop runs in real time.
    struct SilentForever;
    impl AudioSource for SilentForever {
        fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
            std::thread::sleep(std::time::Duration::from_millis(10));
            Ok(Some(vec![0i16; FRAME_SAMPLES]))
        }
    }

    #[test]
    fn deadline_times_out_without_a_wake_word() {
        // `sleep` never prints a detection line, so the wait must
        // end at the deadline — and quickly, not after 30 s.
        let mut detector = OpenWakeWordDetector {
            command: "sleep".to_string(),
            args: vec!["30".to_string()],
            model: None,
            wake_word: "hey jarvis".to_string(),
        };
        let start = std::time::Instant::now();
        let fired = detector
            .wait_for_wake_deadline(
                &mut SilentForever,
                start + std::time::Duration::from_millis(200),
            )
            .unwrap();
        assert!(!fired, "no wake word was spoken");
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "deadline wait took {:?} — it must stop at the deadline",
            start.elapsed()
        );
    }

    #[test]
    fn detection_line_fires_before_the_deadline() {
        // `echo detection` prints a detection line and exits 0: the
        // wait must report a wake event, not a timeout.
        let mut detector = OpenWakeWordDetector {
            command: "echo".to_string(),
            args: vec!["detection".to_string()],
            model: None,
            wake_word: "hey jarvis".to_string(),
        };
        let fired = detector
            .wait_for_wake_deadline(
                &mut SilentForever,
                std::time::Instant::now() + std::time::Duration::from_secs(10),
            )
            .unwrap();
        assert!(fired, "the detection line must count as a wake event");
    }
}
