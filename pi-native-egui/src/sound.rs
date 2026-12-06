//! LCARS sound effects — 100% synthesised, original.
//!
//! Same approach as the Slint app (`pi-native/src/sound.rs`): every sound
//! is a few sine notes rendered to a 16-bit PCM WAV in memory and played
//! with the system's `aplay` (ALSA, standard on Raspberry Pi OS), reading
//! the WAV from stdin. No audio files, no samples, no extra crates.
//!
//! Rules (LCARdS §1.9, spec §8):
//! - OFF by default; the master switch in Settings → Appearance is the
//!   only way to turn sounds on.
//! - Best-effort: if `aplay` is missing (e.g. Windows, or a desktop
//!   without ALSA), playback fails silently and the app keeps working.
//!   Playback runs on a detached thread so the UI never blocks on audio.

use crate::lcars::SoundEvent;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::OnceLock;

const SAMPLE_RATE: u32 = 22_050;

/// One note: (frequency Hz, glide target Hz or 0 for none, duration ms).
type Note = (f32, f32, u32);

fn notes_for(ev: SoundEvent) -> &'static [Note] {
    match ev {
        SoundEvent::CardTap => &[(740.0, 1180.0, 90)],
        SoundEvent::CardHold => &[(520.0, 780.0, 140)],
        SoundEvent::CardDoubleTap => &[(740.0, 0.0, 60), (990.0, 0.0, 70)],
        SoundEvent::CardHover => &[(1180.0, 0.0, 30)],
        SoundEvent::ToggleOn => &[(520.0, 0.0, 70), (780.0, 0.0, 90)],
        SoundEvent::ToggleOff => &[(780.0, 0.0, 70), (520.0, 0.0, 90)],
        SoundEvent::ViewSwitch => &[(660.0, 0.0, 70), (990.0, 0.0, 90)],
        SoundEvent::AlertRed => &[(520.0, 0.0, 120), (392.0, 0.0, 180)],
        SoundEvent::AlertYellow => &[(440.0, 0.0, 120), (587.0, 0.0, 120)],
        SoundEvent::AlertClear => &[(392.0, 0.0, 90), (523.0, 0.0, 90), (659.0, 0.0, 120)],
    }
}

fn render_wav(notes: &[Note]) -> Vec<u8> {
    let gap_samples = (SAMPLE_RATE as f32 * 0.02) as usize; // 20 ms between notes
    let mut samples: Vec<i16> = Vec::new();
    for &(freq, end_freq, dur_ms) in notes {
        let n = (SAMPLE_RATE as f32 * dur_ms as f32 / 1000.0) as usize;
        for i in 0..n {
            let t = i as f32 / SAMPLE_RATE as f32;
            let f = if end_freq > 0.0 {
                freq + (end_freq - freq) * (i as f32 / n as f32)
            } else {
                freq
            };
            // Sine with a fast attack and exponential decay — a soft blip.
            let env = (-4.0 * i as f32 / n as f32).exp();
            let v = (2.0 * std::f32::consts::PI * f * t).sin() * env * 0.25;
            samples.push((v * i16::MAX as f32) as i16);
        }
        samples.extend(std::iter::repeat(0).take(gap_samples));
    }
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

fn sound_queue() -> &'static SyncSender<SoundEvent> {
    static TX: OnceLock<SyncSender<SoundEvent>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<SoundEvent>(4);
        std::thread::spawn(move || {
            for ev in rx {
                let wav = render_wav(notes_for(ev));
                let mut child = match Command::new("aplay")
                    .arg("-q")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(c) => c,
                    Err(_) => continue, // no aplay: silent, keep going
                };
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(&wav);
                }
                let _ = child.wait();
            }
        });
        tx
    })
}

/// Master switch, off by default. Set from Settings → Appearance.
static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Queue a sound event. No-op when sounds are off.
pub fn play(ev: SoundEvent) {
    if !enabled() {
        return;
    }
    let _ = sound_queue().try_send(ev);
}
