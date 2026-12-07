# opensolar-voice — on-device voice service (voice AI Phase B2)

Wake word ("hey jarvis", configurable — openWakeWord's built-in
hey_jarvis model, no custom training needed) → Whisper Tiny STT →
the hybrid brain (B1's deterministic classifier first, Needle only
for what the classifier can't match) → a spoken Piper reply.
See `docs/voice-ai-plan.md` §8, Phase B2.

## The brain (Phase B2)

Needle is Cactus Compute's 14 MB function-calling model
(Apache 2.0; weights at HuggingFace `Cactus-Compute/needle2`,
code at `github.com/cactus-compute/needle` — now moved to
`cactus-compute/cactus`). It runs as a short-lived subprocess per
utterance (`needle --tools tools.json --prompt ...`), like Whisper
and Piper: the model loads on wake and unloads after (plan §1).

**Why a hybrid, not pure Needle:** the bench
(`tests/needle_bench.rs`, real model, Dec 7, 2026) shows raw Needle
scores 24/40 (60%) on our exact tool set — including high-confidence
wrong calls ("how's the system" → alerts at 0.84; "what's string one
doing" → status summary at 0.95) and correct calls at very low
confidence ("any alerts" at 0.09). Confidence does not separate right
from wrong on our tools, so no threshold can fix the raw model. That
is exactly the situation the plan's §5 anticipates for the zero-LLM
fallback, so B2 ships:

1. **Write-verb guard first** — Needle maps "turn the generator on"
   to the generator status tool at 0.96, so write-like speech is
   refused before any model sees it. The guard is final.
2. **Classifier first** — proven 100% on the §10 list + synonyms,
   instant, free.
3. **Needle only for novel phrasing** — what the classifier can't
   match. A Needle call below the confidence threshold (default 0.7,
   `brain.confidence_threshold`) is a refusal, not a guess.

With the hybrid, the bench is 40/40: all 32 in-list phrases answer
correctly and all 8 out-of-list/ambiguous phrases are refused with
no tool call. Every audit entry records which brain decided and
Needle's confidence when it ran.

## Installing Needle (Pi image)

The `needle` CLI binary is provided by the image, not bundled in
the repo (like the wake/STT/TTS models). On the Pi it is the
`linux-arm64` binary from the `Cactus-Compute/needle2` Hugging Face
repo, installed as `/usr/share/opensolarpi/voice/needle` (the model
is baked into the binary — no separate model file is needed at
runtime). The service writes `needle-tools.json` (and its
`needle-tools.idx` embedding cache) into the model dir itself from
an embedded constant at startup, so the tool set always matches the
code. `--check` reports the binary, the tools file, and the engine.
Without the binary, hybrid mode runs classifier-only and says so;
`--brain needle` (pure Needle, benching only) fails loudly instead.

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

Only the wake-word detector stays resident (~52 MB). Whisper, Needle
and Piper run as short-lived subprocesses per utterance and exit
afterwards. STT model swaps by RAM: Whisper tiny below 6 GiB, base at
or above (the 8 GB pick; the brain stays the hybrid in both tiers).
Needle's peak session RAM measured ~25 MB on the build VM (plan
figure: ~43–46 MB including the Python interpreter; the CLI binary
is leaner).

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
`OPENSOLAR_DAEMON_TOKEN`, `OPENSOLAR_VOICE_BRAIN_ENGINE`,
`OPENSOLAR_VOICE_NEEDLE_BIN`), or CLI flags (`--brain`,
`--needle-binary`, `--needle-confidence`). The wake word is a setting —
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

[brain]
engine = "hybrid"   # hybrid | classifier | needle (pure, benching only)
binary = "needle"
confidence_threshold = 0.7
```

## What is NOT proven yet (honest gaps)

- **No real whisper.cpp / openWakeWord / Piper install exists in the
  build VM**, and no model files could be downloaded (registry
  unreachable). The engines are subprocess adapters with clear
  missing-piece errors; `--check` reports exactly what is absent.
  Real-audio proof needs a Pi with a mic (Phase D).
- **Needle is proven, but on x86 in the VM, not on a Pi.** The real
  `needle` CLI binary (linux-x86_64, from Hugging Face) and the real
  model ran the full bench here: hybrid 40/40, raw model 24/40. The
  linux-arm64 binary is the same release, but on-Pi latency/RAM and
  the first-call tool-index build time are unmeasured until Phase D.
  The bench is slow on the build VM (~3 s per Needle call, ~2.5 min
  single-threaded) — run it with `--test-threads=1`; in parallel it
  took 8 minutes, mostly CPU contention on 1.5 shared cores.
- **The openWakeWord adapter shells out to the configured command** and
  watches stdout for a detection line; the exact invocation is config
  because it depends on how the Pi image installs it. Not yet proven
  against a real openWakeWord install.
- **The wake-word model file is not in the repo** — the image provides
  it; changing the wake word selects the matching model.
- **No live Pi check.** The integration tests prove the pipeline
  end-to-end against the real Phase A MCP server and a mock daemon
  with real-schema payloads; the mic/STT/TTS legs are proven only
  through their adapters' error paths and the `--text` path.

## Audit

Every command appends one JSON line (timestamp, transcript, intent,
brain, needle confidence, reply) to the audit log
(`service.audit_log`, default `/var/log/opensolarpi/voice-audit.jsonl`).
No audio is stored.
