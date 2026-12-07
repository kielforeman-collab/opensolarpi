//! `opensolar-voice` — on-device voice service for OpenSolarPi.
//!
//! Voice AI plan (`docs/voice-ai-plan.md`), Phase B2: wake word
//! ("hey jarvis", configurable — openWakeWord's built-in hey_jarvis
//! model) → Whisper Tiny STT → the hybrid brain (B1's deterministic
//! classifier first, Needle only for what the classifier can't match)
//! → a spoken Piper reply. The bench in `tests/needle_bench.rs` is
//! why the brain is a hybrid: raw Needle scores 25/41 (61%) on our
//! exact tool set, with high-confidence wrong calls, so the classifier
//! keeps the §10 list exact and Needle handles novel phrasings.
//!
//! Read-only by construction, same rule as Phase A: the service's only
//! data source is the Phase A read-only MCP server (`opensolarpi-mcp-server`
//! over stdio). There is no write path anywhere in this crate — no HTTP
//! client, no POST/PUT/DELETE, no settings or inverter writes. The MCP
//! client also refuses to run if the server ever advertises a tool outside
//! the eight read-only tools Phase A pins.
//!
//! Resource rule (plan §1): only the wake-word detector stays resident.
//! STT and TTS run as short-lived subprocesses per utterance and exit
//! afterwards, so idle cost is just the listener (~52 MB per the plan).

pub mod answer;
pub mod audio;
pub mod brain;
pub mod config;
pub mod intent;
pub mod mcp;
pub mod pipeline;
pub mod stt;
pub mod tts;
pub mod wake;
