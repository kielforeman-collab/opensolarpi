# opensolar-voice — on-device voice service (voice AI Phase B1)

Wake word ("hey jarvis", configurable — openWakeWord's built-in
hey_jarvis model, no custom training needed) → Whisper Tiny STT → the
zero-LLM intent classifier over the plan's §10 command list → a spoken
Piper reply. No LLM in this phase; B2 swaps the classifier for Needle.
See `docs/voice-ai-plan.md` §8, Phase B1.

## Read-only by construction

The service's only data source is the Phase A read-only MCP server
(`opensolarpi-mcp-server` over stdio). There is no HTTP client, no
POST/PUT/DELETE, no settings or inverter write anywhere in this crate.
The MCP client also refuses to start if the server ever advertises a
tool outside the eight read-only tools Phase A pins, and every intent
maps only to those tools (pinned by test). Out-of-list speech —
including write-like commands such as "turn the generator on" — is
refused with "I can't do that.", never guessed.

## Resource rule (plan §1)

Only the wake-word detector stays resident (~52 MB). Whisper and Piper
run as short-lived subprocesses per utterance and exit afterwards.
STT model swaps by RAM: Whisper tiny below 6 GiB, base at or above
(the 8 GB pick; the brain stays the classifier in both tiers here).

## Commands (plan §10 — all eleven, plus synonyms)

Solar right now · charge rate · battery · total load · generator ·
per-string power · today's solar · today's use · alerts · show a view ·
status summary. Answers are one sentence, numbers with units (kW to
one decimal, SoC whole percent, kWh to one decimal). Stale data is
announced as stale, never read as live.

## Run

```sh
# needs the Phase A server on PATH (cargo build -p opensolar-mcp-server)
cargo run -p opensolar-voice -- --check        # preflight: what is installed?
cargo run -p opensolar-voice -- --text "what's the battery at"
cargo run -p opensolar-voice -- --wav utterance.wav
cargo run -p opensolar-voice                    # listen on the mic
```

Config: `voice.toml` (`--config`), env (`OPENSOLAR_VOICE_WAKE_WORD`,
`OPENSOLAR_VOICE_STT_MODEL`, `OPENSOLAR_DAEMON_URL`,
`OPENSOLAR_DAEMON_TOKEN`), or CLI flags. The wake word is a setting —
change it in the file, no rebuild. Example `voice.toml`:

```toml
[wake]
word = "hey jarvis"
# No model file needed: hey_jarvis is built into openWakeWord. A custom
# wake word (e.g. "Hey Open Solar") would need a trained model file here:
# model = "/usr/share/opensolarpi/voice/models/hey_open_solar.onnx"

[stt]
binary = "whisper-cli"
model_dir = "/usr/share/opensolarpi/voice/models"

[tts]
voice_model = "/usr/share/opensolarpi/voice/models/en_US-lessac-medium.onnx"

[mcp]
daemon_url = "http://127.0.0.1:18081"
```

## What is NOT proven yet (honest gaps)

- **No real whisper.cpp / openWakeWord / Piper install exists in the
  build VM**, and no model files could be downloaded (registry
  unreachable). The engines are subprocess adapters with clear
  missing-piece errors; `--check` reports exactly what is absent.
  Real-audio proof needs a Pi with a mic (Phase D).
- **The openWakeWord adapter shells out to the configured command** and
  watches stdout for a detection line; the exact invocation is config
  because it depends on how the Pi image installs it. Not yet proven
  against a real openWakeWord install.
- **The wake-word model file is not in the repo** — the image provides
  it; changing the wake word selects the matching model.
- **No live Pi check.** The integration test proves the pipeline
  end-to-end against the real Phase A MCP server and a mock daemon
  with real-schema payloads; the mic/STT/TTS legs are proven only
  through their adapters' error paths and the `--text` path.

## Audit

Every command appends one JSON line (timestamp, transcript, intent,
reply) to the audit log (`service.audit_log`, default
`/var/log/opensolarpi/voice-audit.jsonl`). No audio is stored.
