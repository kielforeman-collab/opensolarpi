//! Audio sources: 16 kHz mono s16 PCM frames.
//!
//! B1 runs on a Pi with a USB mic (plan §4: mic hardware still an open
//! item). Capture is a configurable command producing raw PCM on stdout
//! (default: ffmpeg from the ALSA default device), so the service never
//! depends on one audio stack. `--wav` mode reads a file instead — the
//! proof path that needs no mic at all.

use anyhow::{anyhow, Result};
use std::io::Read;
use std::process::{Child, Command, Stdio};

/// One frame of audio: 160 samples = 10 ms at 16 kHz.
pub const FRAME_SAMPLES: usize = 160;

/// A source of 16 kHz mono s16 PCM frames.
pub trait AudioSource {
    /// Next 10 ms frame, or `None` at end of stream.
    fn next_frame(&mut self) -> Result<Option<Vec<i16>>>;
}

/// RMS energy of a frame, 0.0–1.0. Used for end-of-utterance silence.
pub fn frame_rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f64 = frame.iter().map(|s| (*s as f64) * (*s as f64)).sum();
    ((sum / frame.len() as f64).sqrt() / 32768.0) as f32
}

/// Capture from a shell command producing raw s16le 16 kHz mono PCM.
pub struct CommandAudioSource {
    child: Child,
    buf: Vec<u8>,
}

impl CommandAudioSource {
    pub fn spawn(command: &str) -> Result<Self> {
        let mut parts = command.split_whitespace();
        let prog = parts.next().ok_or_else(|| anyhow!("empty audio command"))?;
        let args: Vec<&str> = parts.collect();
        let child = Command::new(prog)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Inherit stderr: a missing mic must say so in the
            // journal, not die as a silent "audio source ended".
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| anyhow!("spawn audio source `{command}`: {e}"))?;
        Ok(Self {
            child,
            buf: Vec::new(),
        })
    }
}

impl AudioSource for CommandAudioSource {
    fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
        let want = FRAME_SAMPLES * 2;
        while self.buf.len() < want {
            let mut chunk = [0u8; 4096];
            let stdout = self.child.stdout.as_mut().unwrap();
            match stdout.read(&mut chunk)? {
                0 => break,
                n => self.buf.extend_from_slice(&chunk[..n]),
            }
        }
        if self.buf.len() < want {
            return Ok(None);
        }
        let bytes: Vec<u8> = self.buf.drain(..want).collect();
        let mut frame = Vec::with_capacity(FRAME_SAMPLES);
        for pair in bytes.as_chunks::<2>().0 {
            frame.push(i16::from_le_bytes(*pair));
        }
        Ok(Some(frame))
    }
}

impl Drop for CommandAudioSource {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

/// Read a whole .wav file (PCM16, any channels/rate) and resample to
/// 16 kHz mono. Used by `--wav` mode and tests.
pub struct WavFileSource {
    frames: std::vec::IntoIter<Vec<i16>>,
}

impl WavFileSource {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let pcm = decode_wav(&bytes)?;
        let frames: Vec<Vec<i16>> = pcm.chunks(FRAME_SAMPLES).map(|c| c.to_vec()).collect();
        Ok(Self {
            frames: frames.into_iter(),
        })
    }

    /// All samples (for STT), resampled to 16 kHz mono.
    pub fn read_all(path: &std::path::Path) -> Result<Vec<i16>> {
        let bytes = std::fs::read(path)?;
        decode_wav(&bytes)
    }
}

impl AudioSource for WavFileSource {
    fn next_frame(&mut self) -> Result<Option<Vec<i16>>> {
        Ok(self.frames.next())
    }
}

/// Decoded-output cap (audit-verification §3.7#1): 10 minutes of
/// 16 kHz mono. Bounds the resample allocation regardless of what
/// the header claims.
pub const MAX_DECODED_SAMPLES: usize = 16_000 * 600;
/// Sane header bounds: below 4 kHz the resample ratio explodes
/// (`rate = 1` computed `out_len = samples.len() * 16000` and
/// panicked in `Vec::with_capacity`); above 384 kHz / 8 channels
/// is not a voice-capture WAV.
const MIN_WAV_RATE: u32 = 4_000;
const MAX_WAV_RATE: u32 = 384_000;
const MAX_WAV_CHANNELS: u16 = 8;

/// Minimal WAV decoder: PCM16 only, any channel count / sample rate.
/// Multi-channel is mixed to mono; other rates are linearly resampled
/// to 16 kHz.
pub fn decode_wav(bytes: &[u8]) -> Result<Vec<i16>> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(anyhow!("not a WAV file"));
    }
    let mut pos = 12;
    let mut channels: u16 = 0;
    let mut rate: u32 = 0;
    let mut bits: u16 = 0;
    let mut data: &[u8] = &[];
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        // Bounds-checked (audit 1.9): truncated chunk = error, and a
        // short fmt chunk must not slice-panic.
        let body = bytes
            .get(pos + 8..pos.saturating_add(8).saturating_add(size))
            .ok_or_else(|| anyhow!("WAV chunk is truncated"))?;
        match id {
            b"fmt " => {
                if body.len() < 16 {
                    return Err(anyhow!("WAV fmt chunk too short"));
                }
                let fmt = u16::from_le_bytes(body[0..2].try_into().unwrap());
                if fmt != 1 {
                    return Err(anyhow!("WAV is not PCM (format {fmt})"));
                }
                channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            }
            b"data" => data = body,
            _ => {}
        }
        pos = pos
            .checked_add(8 + size + (size % 2))
            .ok_or_else(|| anyhow!("WAV chunk size overflow"))?;
    }
    if channels == 0 || rate == 0 {
        return Err(anyhow!("WAV has no fmt chunk"));
    }
    if !(MIN_WAV_RATE..=MAX_WAV_RATE).contains(&rate) {
        return Err(anyhow!(
            "WAV sample rate {rate} Hz out of supported range {MIN_WAV_RATE}..={MAX_WAV_RATE}"
        ));
    }
    if channels > MAX_WAV_CHANNELS {
        return Err(anyhow!(
            "WAV channel count {channels} exceeds {MAX_WAV_CHANNELS}"
        ));
    }
    if bits != 16 {
        return Err(anyhow!("WAV is not 16-bit (bits {bits})"));
    }
    let mut samples = Vec::new();
    for frame in data.chunks_exact(2 * channels as usize) {
        let mut acc: i32 = 0;
        for ch in 0..channels as usize {
            acc += i16::from_le_bytes([frame[ch * 2], frame[ch * 2 + 1]]) as i32;
        }
        samples.push((acc / channels as i32) as i16);
    }
    if samples.len() > MAX_DECODED_SAMPLES && rate <= 16000 {
        return Err(anyhow!(
            "WAV decodes to more than {MAX_DECODED_SAMPLES} samples"
        ));
    }
    if rate == 16000 {
        return Ok(samples);
    }
    // Linear resample to 16 kHz. out_len in u128 so a hostile
    // header cannot overflow/wrap it before the cap check.
    let out_len_u128 = samples.len() as u128 * 16_000 / rate as u128;
    if out_len_u128 > MAX_DECODED_SAMPLES as u128 {
        return Err(anyhow!(
            "WAV resamples to {out_len_u128} samples, over the {MAX_DECODED_SAMPLES} cap"
        ));
    }
    let ratio = rate as f64 / 16000.0;
    let out_len = out_len_u128 as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let j = pos as usize;
        let frac = pos - j as f64;
        let a = samples.get(j).copied().unwrap_or(0) as f64;
        let b = samples.get(j + 1).copied().unwrap_or(0) as f64;
        out.push((a + (b - a) * frac) as i16);
    }
    Ok(out)
}

/// Write 16 kHz mono s16 PCM as a .wav file (for the whisper.cpp call).
pub fn write_wav_16k(pcm: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    let data_len = (pcm.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&32000u32.to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip() {
        let pcm: Vec<i16> = (0..1600).map(|i| ((i % 100) * 300) as i16).collect();
        let bytes = write_wav_16k(&pcm);
        assert_eq!(decode_wav(&bytes).unwrap(), pcm);
    }

    #[test]
    fn wav_resamples_8k_to_16k() {
        let pcm: Vec<i16> = vec![0, 1000, 2000, 3000, 4000, 5000, 6000, 7000];
        // Build an 8 kHz wav by hand from write_wav_16k output, patching rate.
        let mut bytes = write_wav_16k(&pcm);
        bytes[24..28].copy_from_slice(&8000u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&16000u32.to_le_bytes());
        let out = decode_wav(&bytes).unwrap();
        assert_eq!(out.len(), 16); // 8 samples at 8k -> 16 at 16k
        assert_eq!(out[0], 0);
    }

    #[test]
    fn silence_has_zero_rms() {
        assert_eq!(frame_rms(&[0i16; 160]), 0.0);
        assert!(frame_rms(&[16000i16; 160]) > 0.4);
    }
    #[test]
    fn wav_absurd_rate_errors_not_ooms() {
        // §3.7#1: rate=1 used to compute out_len = len*16000 and
        // panic/OOM in with_capacity.
        let pcm: Vec<i16> = vec![0; 1600];
        for rate in [1u32, 3999, 384_001, u32::MAX] {
            let mut bytes = write_wav_16k(&pcm);
            bytes[24..28].copy_from_slice(&rate.to_le_bytes());
            assert!(decode_wav(&bytes).is_err(), "rate {rate} must be refused");
        }
        // Boundary rates still decode.
        for rate in [4000u32, 48_000] {
            let mut bytes = write_wav_16k(&pcm);
            bytes[24..28].copy_from_slice(&rate.to_le_bytes());
            assert!(decode_wav(&bytes).is_ok(), "rate {rate}");
        }
        // Absurd channel count refused.
        let mut bytes = write_wav_16k(&pcm);
        bytes[22..24].copy_from_slice(&64u16.to_le_bytes());
        assert!(decode_wav(&bytes).is_err());
    }

    #[test]
    fn truncated_wav_errors_not_panics() {
        let pcm: Vec<i16> = vec![0, 1000, 2000, 3000];
        let mut bytes = write_wav_16k(&pcm);
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes()); // short fmt
        assert!(decode_wav(&bytes).is_err());
        let mut bytes = write_wav_16k(&pcm);
        bytes[40..44].copy_from_slice(&u32::MAX.to_le_bytes()); // huge data
        assert!(decode_wav(&bytes).is_err());
    }
}
