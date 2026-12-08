# opensolar-voice — on-device voice service (voice AI, offline-only)

Wake word ("hey jarvis", configurable — openWakeWord's built-in
hey_jarvis model, no custom training needed) → Whisper Tiny STT →
the hybrid brain (B1's deterministic classifier first, local Needle
for what the classifier can't match) → a spoken reply (local Piper).
**Voice is offline-only (Dec 2026):** the cloud brain, cloud TTS,
provider presets, bring-your-own keys and the cloud fallback chain
(Phase B3) were removed at Kiel's direction — nothing in this crate
makes a network call, and `tests/offline_only.rs` asserts that with
a hostile `curl` shim on PATH. See `docs/voice-ai-plan.md` §8 and
the removal note in §11/§12.

## Hardening (Phase D, plan §8)

- **It can't take the monitor down.** The voice service ships as a
  systemd unit, `opensolarpi-voice.service` (installed + enabled by
  the pi-gen image and by `install/install-pi.sh`, which mirrors it):
  `MemoryMax=20%` — the plan's hard ceiling, a percentage of physical
  RAM so one unit serves both tiers (800 MB on 4 GB, 1.6 GB on 8 GB) —
  plus `Nice=5` and `CPUWeight=10` so the daemon keeps priority under
  contention. There is deliberately no `MemoryHigh`: the 10% figure
  is a design target, and enforcing it would throttle legitimate
  4 GB command bursts (~380 MB active). `opensolar` is put in group
  `audio` so the service can open the mic. A mic-less Pi fails fast
  and stops after 3 tries (`StartLimitBurst=3`) — never a restart
  loop; plug in a mic and `systemctl start opensolarpi-voice`.
- **Idle timeout** (`service.idle_timeout_secs`, default 300 s, 0 =
  disabled): with no wake word for that long, the listen loop
  recycles the one long-lived subprocess — the MCP client — and logs
  the resident size, then keeps waiting. A failed recycle keeps the
  old client. The wake detector is already respawned every listen
  cycle and STT/brain/TTS already exit per utterance, so there was
  nothing else long-lived to recycle.
- **Audit log rotation** (`service.audit_log_max_bytes`, default
  1 MiB; `service.audit_log_keep_lines`, default 500): the log
  previously grew unbounded, one JSON line per command. It now keeps
  the newest 500 lines once it passes 1 MiB. Best-effort — a rotation
  failure leaves the file as it is.
- **Sustained load proof** (`tests/load_sustained.rs`): 120 commands
  back to back through the real pipeline (classifier brain, real
  Phase A MCP server, mock daemon with real-schema payloads) while a
  sampler thread watches the process tree's RSS. Measured on the
  build VM Dec 7, 2026: **peak tree RSS 15 MiB** against the 4 GB
  cap of 819 MiB, **0 MiB growth** across the run, **p95 latency
  2.9 ms**, every daemon request a GET. The test also covers the
  MCP recycle: success keeps answering, failure keeps the old client.
- **Wake-word detector stdin** writes run on their own thread: a
  detector that stops reading can no longer wedge the wait loop in a
  blocking write past its deadline.
- **`--check` reports the resource budget** (RAM, hard cap, target,
  active-stack estimate, fits-or-not) and the resolved TTS voice —
  with no voice file installed it says so as a note and replies stay
  text-only; voice is optional, so a missing voice is not a failure.
- **Mic (recommendation, Kiel's pick):** USB mic now — simplest,
  works with the ffmpeg ALSA default capture already configured; a
  far-field array is the later step if across-the-room listening
  matters. **Voice (provisional default):** `en_US-lessac-medium`
  (verified speaking in the VM); configurable via
  `service.tts_voice_name` — Kiel confirms after hearing samples.

## The brain (Phase B2)

Needle is Cactus Compute's 14 MB function-calling model
(Apache 2.0; weights at HuggingFace `Cactus-Compute/needle2`,
code at `github.com/cactus-compute/needle` — now moved to
`cactus-compute/cactus`). It runs as a short-lived subprocess per
utterance (`needle --tools tools.json --prompt ...`), like Whisper
and Piper: the model loads on wake and unloads after (plan §1).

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

## The cloud brain + cloud TTS — REMOVED (Dec 2026, offline-only rework)

Phase B3 (plan §11/§12) built a cloud LLM brain with local Needle
fallback and cloud TTS with local Piper fallback — provider presets
openai/grok/gemini/mistral/deepseek/openrouter/ollama, BYO keys via
`curl` as a subprocess, a connectivity monitor, and a LOCAL/CLOUD
chip in the audit log and `--text`/listen output. Kiel's direction
Dec 7, 2026: "the voice stuff is a complete mess. We have to go
completely offline LLM only." So it is all deleted: `cloud.rs` and
`tests/cloud_fallback.rs` are gone, the `cloud_*` config fields and
`OPENSOLAR_VOICE_CLOUD_*` env vars are load errors (not silently
ignored), the `--cloud` / `--cloud-provider` / `--cloud-model` /
`--cloud-tts` flags are gone, and the audit log has no `cloud`
field. What remains is the hybrid of B2 — classifier first, local
Needle only for novel phrasing — and Piper-only TTS. If a `[cloud]`
section or a cloud env var ever reappears in `voice.toml`, the
service fails plainly at startup saying voice is offline-only now,
rather than starting with a dead key in the config.

## Wyoming glue (Phase B3, plan §8 — fully local)

`opensolarpi-voice --wyoming-serve 127.0.0.1:10700` exposes the
Pi's STT and TTS over the Wyoming protocol (JSON-line events +
audio payloads) so Home Assistant can use them: `describe`/`info`,
`transcribe` (audio chunks → transcript), `synthesize` (text →
audio chunks, WAV header stripped, real sample rate declared).
The brain step stays in this crate; Wyoming is the glue that lets
the same stages be reached from outside the voice service. It is a
local TCP server only — transcribe is local Whisper, synthesize is
local Piper, nothing leaves the Pi.

## Installing the Whisper model (Phase C — tier pick)

The Pi image is built once for every board, so the Whisper model pick
cannot happen at image-build time: it happens on first boot, from the
board's actual RAM (plan §6). `opensolar-voice-models` (installed by
the image as a oneshot service, and runnable by hand) reads
`/proc/meminfo` and downloads the matching model from the whisper.cpp
release into `/usr/share/opensolarpi/voice/models`:

- total RAM < 6 GiB → `ggml-tiny.en.bin` (~42 MB, 4 GB tier)
- total RAM >= 6 GiB → `ggml-base.en.bin` (~148 MB, 8 GB tier)

The boundary is the same 6 GiB constant the service itself uses
(`STT_RAM_BOUNDARY_BYTES` in `config.rs`), so the installed file is
always the file the service picks at runtime; an explicit
`stt.model` in voice.toml still wins over the RAM pick. The script is
idempotent (a `.models-installed` stamp skips re-downloads) and, if
the Pi is offline on first boot, warns and exits 0 without the stamp
so the next boot retries — voice is optional and never blocks boot.
`opensolarpi-voice --check` reports the installed model plainly.
`install-pi.sh` runs the same script after a tarball install.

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
(`opensolarpi-mcp-server` over stdio). There is no write path to the
daemon anywhere in this crate — no POST/PUT/DELETE to it, no settings
or inverter writes. The MCP client also refuses to start if the
server ever advertises a tool outside the eight read-only tools
Phase A pins, and every intent maps only to those tools (pinned by
test). Out-of-list speech — including write-like commands such as
"turn the generator on" — is refused with "I can't do that.", never
guessed. There is no network path in this crate at all — no
POST/PUT/DELETE to the daemon, no cloud provider, no telemetry;
`tests/offline_only.rs` proves the `--text` turn makes no `curl`
call with a hostile shim on PATH. The write-verb guard runs before
any model ever sees the transcript.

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
cargo run -p opensolar-voice -- --wyoming-serve 127.0.0.1:10700
```

Config: `voice.toml` (`--config`), env (`OPENSOLAR_VOICE_WAKE_WORD`,
`OPENSOLAR_VOICE_STT_MODEL`, `OPENSOLAR_DAEMON_URL`,
`OPENSOLAR_DAEMON_TOKEN`, `OPENSOLAR_VOICE_BRAIN_ENGINE`,
`OPENSOLAR_VOICE_NEEDLE_BIN`), or CLI flags (`--brain`,
`--needle-binary`, `--needle-confidence`,
`--wyoming-serve`). The wake word is a setting —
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

## Voice bar (title-bar listener, offline-only rework Dec 2026)

The old Chat panel (Phase C) was cloud-only and is gone. Voice now
lives in a persistent listener in the title bar, on every page —
not its own menu item, not something you navigate to:

- **Web GUI** (`web/src/lib/voice.ts` + `TitleBarVoice.svelte`,
  docked in both topbars in `App.svelte`, between the site name and
  the LAN/Tailscale chip): a mic button for push-to-talk (records
  with `getUserMedia`, decodes + resamples to 16 kHz mono WAV in the
  browser) and a typed-question box. Mic turns go to the daemon's
  `POST /api/v1/voice/turn` (raw WAV in, `{transcript, reply,
  audio_base64?}` out — the reply audio is local Piper synthesis);
  typed questions go to `POST /api/v1/voice/text`. The bar polls
  `GET /api/v1/voice/status` to show whether the Pi's always-on
  `opensolarpi-voice listen` process is running. Wake-word split,
  stated plainly: the browser does NOT listen for "hey Jarvis" — it
  cannot cheaply run openWakeWord continuously. The Pi-side listen
  loop is the always-on listener; the browser bar is push-to-talk +
  typed. All three routes are admin-auth-gated like every other
  `/api/v1/*` route.
- **egui app** (`pi-native-egui/src/chat.rs`, top strip in `main.rs`):
  the same bar — TALK/STOP via `arecord` (ALSA) + the binary's
  `--wav` mode with `--audio-out`, reply played back with `aplay`,
  typed questions via `--text` on a worker thread, listener state
  from the daemon's voice-status endpoint. No Chat view, no `--view
  chat`, no CHAT nav item in any layout.

## What is NOT proven yet (honest gaps)

- **Runtimes proven on x86 in the VM (Dec 7, 2026), not on a Pi:**
  Whisper.cpp built from source (tiny model transcribed Piper speech
  correctly), openWakeWord 0.4.0 running with the built-in hey_jarvis
  model loading clean, Piper v1.2.0 with the lessac voice speaking.
  No mic on a Pi yet, so the full listen loop on hardware is still
  hardware-gated (Phase D is done; the Pi proof is not).
  Piper's active development is the OHF-Voice piper1-gpl fork
  (GPL-3.0, not MIT) — shipping it in the Pi image is a licensing
  call to be aware of; running it as a separate process keeps it out
  of OpenSolarPi's own code.
- **Needle is proven, but on x86 in the VM, not on a Pi.** The real
  `needle` CLI binary (linux-x86_64, from Hugging Face) and the real
  model ran the full bench here: hybrid 40/40, raw model 24/40. The
  linux-arm64 binary is the same release, but on-Pi latency/RAM and
  the first-call tool-index build time are still hardware-gated.
  The bench is slow on the build VM (~3 s per Needle call, ~2.5 min
  single-threaded) — run it with `--test-threads=1`; in parallel it
  took 8 minutes, mostly CPU contention on 1.5 shared cores.
- **Offline-only is proven by test, not by audit alone.**
  `tests/offline_only.rs` runs a real `--text` turn against the real
  MCP server + mock daemon with a hostile `curl` shim first on PATH
  and asserts the shim is never invoked and no audit entry carries a
  `cloud` field. What it does not prove: the listen loop on a real
  Pi with a real mic, and the browser mic path in a real browser
  (the headless-Chromium fake-mic check is a separate step, not part
  of this crate's tests).
- **The openWakeWord adapter shells out to the configured command** and
  watches stdout for a detection line; the exact invocation is config
  because it depends on how the Pi image installs it. The hey_jarvis
  model itself was verified to load in the VM; a custom wake word
  (e.g. "Hey Open Solar") still needs a trained model file.
- **No live Pi check.** The integration tests prove the pipeline
  end-to-end against the real Phase A MCP server and a mock daemon
  with real-schema payloads; the mic/STT/TTS legs are proven only
  through their adapters' error paths and the `--text` path.

## Audit

Every command appends one JSON line (timestamp, transcript, intent,
brain, needle confidence, reply) to the audit log
(`service.audit_log`, default `/var/log/opensolarpi/voice-audit.jsonl`).
No audio is stored. The log rotates at 1 MiB, keeping the newest 500
lines (`service.audit_log_max_bytes` / `service.audit_log_keep_lines`).
