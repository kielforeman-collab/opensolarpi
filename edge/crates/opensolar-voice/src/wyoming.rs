//! Wyoming protocol glue (plan §8 Phase B3, §3 V4).
//!
//! Wyoming is the standard protocol for splitting cheap on-device
//! stages (wake word, STT) from a brain — this module implements the
//! wire format and a small server that exposes the Pi's ears and voice
//! to Wyoming clients (e.g. Home Assistant): `describe`/`info`,
//! `transcribe` (audio chunks → transcript) and `synthesize` (text →
//! audio chunks). Fully local: Whisper STT + Piper TTS only, no
//! network egress — the Wyoming server binds the address the operator
//! passes (`--wyoming-serve`, typically loopback) and talks to local
//! subprocesses only. The brain step itself stays in `brain.rs`;
//! Wyoming is the glue that lets the same stages be reached from
//! outside the voice service, and later lets the pipeline talk to
//! Home Assistant's voice ecosystem instead of its own mic.
//!
//! Wire format (wyoming protocol): one JSON line per event —
//! `{"type": "<event>", "data": {...}, "data_length": N}` — followed
//! by exactly N payload bytes (raw audio for `audio-chunk`, empty
//! for everything else). Audio is s16le PCM; `audio-start` declares
//! rate/width/channels.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use crate::stt::SttEngine;
use crate::tts::WavSynth;

/// Audit 1.9 caps: one packet payload, one header line, and one
/// utterance (30 s of declared-rate PCM) are all bounded — a hostile
/// or wedged client cannot OOM the Pi by declaring a huge
/// `data_length` or streaming audio forever.
pub const MAX_WYOMING_PACKET_BYTES: usize = 1024 * 1024;
pub const MAX_WYOMING_HEADER_BYTES: usize = 64 * 1024;
pub const MAX_UTTERANCE_SECS: u64 = 30;
/// Absolute utterance ceiling regardless of declared rate/channels
/// (30 s at 48 kHz stereo s16 = 5.76 MiB; 16 MiB leaves headroom).
pub const MAX_UTTERANCE_BYTES: usize = 16 * 1024 * 1024;

/// Byte cap for one utterance at the declared format. Defaults
/// (no/invalid audio-start) assume 16 kHz mono s16.
pub fn utterance_cap_bytes(rate: u64, width: u64, channels: u64) -> usize {
    let rate = if (1_000..=192_000).contains(&rate) {
        rate
    } else {
        16_000
    };
    let width = if (1..=4).contains(&width) { width } else { 2 };
    let channels = if (1..=8).contains(&channels) {
        channels
    } else {
        1
    };
    ((rate * width * channels * MAX_UTTERANCE_SECS) as usize).min(MAX_UTTERANCE_BYTES)
}

/// One Wyoming event: a JSON header line plus an optional binary
/// payload (audio bytes for `audio-chunk`).
#[derive(Debug)]
pub struct WyomingEvent {
    pub event_type: String,
    pub data: Value,
    pub payload: Vec<u8>,
}

/// Write one event: header line, then the payload bytes.
pub fn write_event<W: Write>(
    w: &mut W,
    event_type: &str,
    data: &Value,
    payload: &[u8],
) -> Result<()> {
    let header = json!({
        "type": event_type,
        "data": data,
        "data_length": payload.len(),
    });
    writeln!(w, "{}", serde_json::to_string(&header)?)?;
    if !payload.is_empty() {
        w.write_all(payload)?;
    }
    w.flush()?;
    Ok(())
}

/// Read one event. `Ok(None)` on clean EOF (client disconnected).
/// A short payload (connection dropped mid-audio) is an error, not a
/// silent truncation.
pub fn read_event<R: BufRead>(r: &mut R) -> Result<Option<WyomingEvent>> {
    let mut line = String::new();
    // Bounded header line (audit 1.9).
    let n = r
        .by_ref()
        .take(MAX_WYOMING_HEADER_BYTES as u64)
        .read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if n >= MAX_WYOMING_HEADER_BYTES && !line.ends_with('\n') {
        return Err(anyhow!(
            "wyoming header exceeds {MAX_WYOMING_HEADER_BYTES} bytes"
        ));
    }
    let header: Value = serde_json::from_str(line.trim())
        .map_err(|e| anyhow!("wyoming header is not JSON: {e}: {}", line.trim()))?;
    let event_type = header
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("wyoming header has no type: {}", line.trim()))?
        .to_string();
    let data = header.get("data").cloned().unwrap_or(Value::Null);
    let len_u64 = header
        .get("data_length")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if len_u64 > MAX_WYOMING_PACKET_BYTES as u64 {
        return Err(anyhow!(
            "wyoming data_length {len_u64} exceeds packet cap {MAX_WYOMING_PACKET_BYTES}"
        ));
    }
    let len = len_u64 as usize;
    let mut payload = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut payload)?;
    }
    Ok(Some(WyomingEvent {
        event_type,
        data,
        payload,
    }))
}

/// Parse a WAV file's header: (sample rate, channels, bits per
/// sample, data offset, data length). Piper writes standard WAVs;
/// the Wyoming client wants raw PCM, so the server strips the header
/// and declares the real rate in `audio-start`.
pub fn parse_wav_header(bytes: &[u8]) -> Result<(u32, u16, u16, usize, usize)> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(anyhow!("not a WAV file"));
    }
    let mut off = 12;
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    while off + 8 <= bytes.len() {
        let id = &bytes[off..off + 4];
        let size = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap()) as usize;
        let body = off + 8;
        // Bounds-checked chunk body (audit 1.9: no slice panics on
        // truncated/hostile WAV headers).
        let chunk = bytes
            .get(body..body.saturating_add(size))
            .ok_or_else(|| anyhow!("WAV chunk is truncated"))?;
        if id == b"fmt " {
            if chunk.len() < 16 {
                return Err(anyhow!("WAV fmt chunk too short"));
            }
            let audio_format = u16::from_le_bytes(chunk[0..2].try_into().unwrap());
            if audio_format != 1 {
                return Err(anyhow!("WAV is not PCM (format {audio_format})"));
            }
            channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap());
            rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap());
        } else if id == b"data" {
            return Ok((rate, channels, bits, body, size));
        }
        off = body
            .checked_add(size + (size % 2))
            .ok_or_else(|| anyhow!("WAV chunk size overflow"))?;
    }
    Err(anyhow!("WAV has no data chunk"))
}

/// A Wyoming server: the Pi's STT and TTS behind the standard
/// protocol. One connection at a time per thread (the caller spawns
/// threads); `serve_on` loops until the listener errors.
pub struct WyomingServer {
    pub stt: Arc<dyn SttEngine>,
    pub synth: Arc<dyn WavSynth>,
}

impl WyomingServer {
    pub fn new(stt: Arc<dyn SttEngine>, synth: Arc<dyn WavSynth>) -> Self {
        Self { stt, synth }
    }

    pub fn serve_on(&self, listener: TcpListener) -> Result<()> {
        for stream in listener.incoming() {
            match stream {
                Ok(s) => {
                    if let Err(e) = self.handle_client(s) {
                        eprintln!("wyoming: client error: {e}");
                    }
                }
                Err(_) => break,
            }
        }
        Ok(())
    }

    fn handle_client(&self, stream: TcpStream) -> Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut writer = stream;
        loop {
            let Some(ev) = read_event(&mut reader)? else {
                return Ok(());
            };
            match ev.event_type.as_str() {
                "describe" => {
                    write_event(
                        &mut writer,
                        "info",
                        &json!({
                            "name": "opensolarpi-voice",
                            "version": env!("CARGO_PKG_VERSION"),
                            "description": "OpenSolarPi voice service (read-only): Whisper STT + Piper TTS over Wyoming",
                            "attribution": {"name": "OpenSolarPi", "url": "https://github.com/kielforeman-collab/opensolarpi"},
                            "installed": true,
                            "asr": [{"name": "whisper", "description": "Whisper via whisper.cpp", "languages": ["en"], "installed": true}],
                            "tts": [{"name": "piper", "description": "Piper local TTS", "languages": ["en"], "installed": true}],
                        }),
                        &[],
                    )?;
                }
                "transcribe" => {
                    // Collect audio chunks until audio-stop, then
                    // transcribe the whole utterance at once (Whisper
                    // is not streaming in this service).
                    let mut pcm_bytes: Vec<u8> = Vec::new();
                    let mut cap = utterance_cap_bytes(16_000, 2, 1);
                    loop {
                        let Some(chunk) = read_event(&mut reader)? else {
                            return Err(anyhow!("wyoming: client disconnected mid-utterance"));
                        };
                        match chunk.event_type.as_str() {
                            "audio-start" => {
                                cap = utterance_cap_bytes(
                                    chunk
                                        .data
                                        .get("rate")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(16_000),
                                    chunk.data.get("width").and_then(Value::as_u64).unwrap_or(2),
                                    chunk
                                        .data
                                        .get("channels")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(1),
                                );
                            }
                            "audio-chunk" => {
                                if pcm_bytes.len() + chunk.payload.len() > cap {
                                    return Err(anyhow!(
                                        "wyoming utterance exceeds {MAX_UTTERANCE_SECS}s cap ({cap} bytes)"
                                    ));
                                }
                                pcm_bytes.extend_from_slice(&chunk.payload);
                            }
                            "audio-stop" => break,
                            _ => {}
                        }
                    }
                    let mut pcm: Vec<i16> = Vec::with_capacity(pcm_bytes.len() / 2);
                    for pair in pcm_bytes.as_chunks::<2>().0 {
                        pcm.push(i16::from_le_bytes(*pair));
                    }
                    let text = self.stt.transcribe(&pcm)?;
                    write_event(&mut writer, "transcript", &json!({"text": text}), &[])?;
                }
                "synthesize" => {
                    let text = ev
                        .data
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let wav = self.synth.synthesize(&text)?;
                    let (rate, channels, bits, off, len) = parse_wav_header(&wav)?;
                    let pcm = &wav[off..off + len];
                    write_event(
                        &mut writer,
                        "audio-start",
                        &json!({"rate": rate, "width": bits / 8, "channels": channels}),
                        &[],
                    )?;
                    for chunk in pcm.chunks(4096) {
                        write_event(&mut writer, "audio-chunk", &json!({}), chunk)?;
                    }
                    write_event(&mut writer, "audio-stop", &json!({}), &[])?;
                }
                _ => {
                    // Unknown events are ignored, per the protocol's
                    // forward-compatibility rule.
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::StubStt;
    use std::io::Cursor;

    fn test_wav() -> Vec<u8> {
        // Minimal valid WAV: 22050 Hz mono 16-bit, 4 bytes of PCM.
        // RIFF size = file size - 8 = 40.
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&22050u32.to_le_bytes());
        wav.extend_from_slice(&44100u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0x01, 0x02, 0x03, 0x04]);
        wav
    }

    #[test]
    fn framing_round_trips_with_and_without_payload() {
        let mut buf: Vec<u8> = Vec::new();
        write_event(&mut buf, "transcript", &json!({"text": "hi"}), &[]).unwrap();
        write_event(&mut buf, "audio-chunk", &json!({}), &[1, 2, 3, 4]).unwrap();
        let mut reader = BufReader::new(Cursor::new(buf));
        let e1 = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(e1.event_type, "transcript");
        assert_eq!(e1.data["text"], "hi");
        assert!(e1.payload.is_empty());
        let e2 = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(e2.event_type, "audio-chunk");
        assert_eq!(e2.payload, vec![1, 2, 3, 4]);
        assert!(read_event(&mut reader).unwrap().is_none());
    }

    #[test]
    fn wav_header_parses_and_rejects_junk() {
        let wav = test_wav();
        let (rate, channels, bits, off, len) = parse_wav_header(&wav).unwrap();
        assert_eq!((rate, channels, bits), (22050, 1, 16));
        assert_eq!(&wav[off..off + len], &[0x01, 0x02, 0x03, 0x04]);
        assert!(parse_wav_header(b"not a wav file at all........").is_err());
        assert!(parse_wav_header(&wav[..20]).is_err());
    }

    struct StubSynth {
        wav: Vec<u8>,
    }
    impl WavSynth for StubSynth {
        fn synthesize(&self, _text: &str) -> Result<Vec<u8>> {
            Ok(self.wav.clone())
        }
    }

    #[test]
    fn server_answers_describe_transcribe_synthesize() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = WyomingServer::new(
            Arc::new(StubStt {
                transcript: "what's the battery at".to_string(),
            }),
            Arc::new(StubSynth { wav: test_wav() }),
        );
        std::thread::spawn(move || {
            let _ = server.serve_on(listener);
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        // describe → info
        write_event(&mut stream, "describe", &json!({}), &[]).unwrap();
        let info = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(info.event_type, "info");
        assert_eq!(info.data["asr"][0]["name"], "whisper");
        // transcribe: one audio chunk, then stop → transcript
        write_event(&mut stream, "transcribe", &json!({"language": "en"}), &[]).unwrap();
        write_event(&mut stream, "audio-chunk", &json!({}), &[0u8; 320]).unwrap();
        write_event(&mut stream, "audio-stop", &json!({}), &[]).unwrap();
        let t = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(t.event_type, "transcript");
        assert_eq!(t.data["text"], "what's the battery at");
        // synthesize → audio-start, one chunk of 4 PCM bytes, stop
        write_event(
            &mut stream,
            "synthesize",
            &json!({"text": "Battery is at 75 percent."}),
            &[],
        )
        .unwrap();
        let start = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(start.event_type, "audio-start");
        assert_eq!(start.data["rate"], 22050);
        let chunk = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(chunk.event_type, "audio-chunk");
        assert_eq!(chunk.payload, vec![0x01, 0x02, 0x03, 0x04]);
        let stop = read_event(&mut reader).unwrap().unwrap();
        assert_eq!(stop.event_type, "audio-stop");
    }
    #[test]
    fn oversized_packet_and_header_are_rejected() {
        // Audit 1.9: declared data_length is never trusted for alloc.
        let wire = format!(
            "{{\"type\":\"audio-chunk\",\"data\":{{}},\"data_length\":{}}}\n",
            MAX_WYOMING_PACKET_BYTES + 1
        );
        let mut reader = BufReader::new(Cursor::new(wire.into_bytes()));
        assert!(read_event(&mut reader).is_err());
        let big_header = vec![b'x'; MAX_WYOMING_HEADER_BYTES + 10];
        let mut reader = BufReader::new(Cursor::new(big_header));
        assert!(read_event(&mut reader).is_err());
        assert_eq!(utterance_cap_bytes(16_000, 2, 1), 960_000);
        assert!(utterance_cap_bytes(192_000, 4, 8) <= MAX_UTTERANCE_BYTES);
        assert_eq!(utterance_cap_bytes(0, 0, 0), 960_000);
    }

    #[test]
    fn truncated_wav_chunks_error_not_panic() {
        let mut wav = test_wav();
        // fmt chunk declares a huge size beyond the buffer.
        wav[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_wav_header(&wav).is_err());
        let mut wav = test_wav();
        wav[16..20].copy_from_slice(&4u32.to_le_bytes());
        assert!(parse_wav_header(&wav).is_err());
    }
}
