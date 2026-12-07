//! `opensolar-voice` — on-device voice service for OpenSolarPi.
//!
//! Voice AI plan (`docs/voice-ai-plan.md`), Phase B1: wake word
//! ("hey jarvis", configurable — openWakeWord's built-in hey_jarvis
//! model) → Whisper Tiny STT → the zero-LLM
//! intent classifier over the plan's §10 command list → a spoken Piper
//! reply. No LLM in this phase; B2 swaps the classifier for Needle.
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
pub mod config;
pub mod intent;
pub mod mcp;
pub mod pipeline;
pub mod stt;
pub mod tts;
pub mod wake;
