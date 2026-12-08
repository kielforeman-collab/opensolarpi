//! TNG-style button-tap chirp synthesizer (zero audio files — PLAN.md §6).
//!
//! Exact two-tone specification from `reference/gui-preview.html:964-972`:
//!   - Tone 1: 1568 Hz (G6), t = 0..70 ms, 12 ms attack + exponential decay
//!   - Tone 2: 2093 Hz (C7), t = 80..180 ms, 12 ms attack + exponential decay
//!
//! Hardware note (PLAN.md §2, §10 Q7): whether a speaker is populated on the Waveshare
//! ESP32-P4 dev board is unverified. On ESP-IDF, playback goes through the board's I2S/codec
//! channel once Q7 is confirmed; when disabled or unpopulated, `play_chirp` is a clean no-op.

use std::f32::consts::TAU;

pub const CHIRP_SAMPLE_RATE_HZ: u32 = 16_000;
/// 180 ms at 16 kHz = 2,880 mono i16 samples (5.76 KB — generated on demand or cached once).
pub const CHIRP_SAMPLES: usize = (CHIRP_SAMPLE_RATE_HZ as usize * 180) / 1000;

/// Synthesize the two-tone TNG button chirp into a fixed 16-bit mono PCM buffer.
pub fn synthesize_tng_chirp(out: &mut [i16; CHIRP_SAMPLES]) {
    let sr = CHIRP_SAMPLE_RATE_HZ as f32;
    const TONES: [(f32, f32, f32); 2] = [
        (1568.0, 0.000, 0.070),
        (2093.0, 0.080, 0.100),
    ];

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let mut acc = 0.0f32;
        for &(freq, start, dur) in &TONES {
            if t >= start && t <= start + dur {
                let dt = t - start;
                let attack = (dt / 0.012).min(1.0);
                let decay = (-4.5 * (dt / dur)).exp();
                acc += (TAU * freq * dt).sin() * attack * decay * 0.14;
            }
        }
        *slot = (acc.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
    }
}

/// Trigger a button chirp if sound is enabled.
/// Non-blocking no-op on headless builds or hardware without a populated speaker (TODO Q7).
pub fn play_chirp(sound_on: bool) {
    if sound_on {
        #[cfg(target_os = "espidf")]
        {
            // TODO(Q7): Wire synthesized PCM buffer to ESP32-P4 I2S speaker output once
            // board audio codec / speaker presence is verified on hardware arrival.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chirp_synthesizes_non_silent_bounded_pcm() {
        let mut buf = [0i16; CHIRP_SAMPLES];
        synthesize_tng_chirp(&mut buf);
        let peak = buf.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 500 && peak < 12_000, "unexpected chirp peak {peak}");
        // Gap between 70 ms and 80 ms should be silent
        let mid_gap = (CHIRP_SAMPLE_RATE_HZ as usize * 75) / 1000;
        assert_eq!(buf[mid_gap], 0);
    }
}
