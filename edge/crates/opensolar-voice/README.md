# opensolar-voice — on-device voice service (voice AI Phase C)

Wake word ("hey jarvis", configurable — openWakeWord's built-in
hey_jarvis model, no custom training needed) → Whisper Tiny STT →
the hybrid brain (B1's deterministic classifier first; the cloud LLM
when online, Needle when offline, for what the classifier can't
match) → a spoken reply (cloud TTS when online, Piper when offline).
See `docs/voice-ai-plan.md` §8, Phase B3.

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

## The brain (Phase B2 + B3)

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

## The cloud brain + cloud TTS (Phase B3, plan §11/§12)

Off by default (`cloud.enabled = false`). When Kiel enables it, novel
phrasing the classifier can't match goes to a cloud LLM instead of
local Needle — and falls back to Needle automatically when offline
or the call fails, per request, no restart. The §10 list still
answers from the classifier itself in both modes (instant, exact,
free), so the cloud only ever sees what the deterministic rules
can't match. The audit log records `cloud: true/false` per command,
and `--text` / the listen loop print a `[CLOUD]` / `[LOCAL]` chip —
that is the LOCAL/CLOUD chip on the on-screen transcript (§8 B3).

**Providers (plan §11):** any provider, via the OpenAI-compatible
chat API — `openai`, `grok` (xAI), `gemini`, `mistral`, `deepseek`,
`openrouter`, or `ollama` on the LAN (no key, no cloud). Claude has
no native preset: its API is not OpenAI-compatible, so Claude runs
through the `openrouter` preset. Bring-your-own API key — the key is
never shipped in the repo or the image, never logged, and never
printed (`--print-config` shows `[redacted]`). Set it with
`OPENSOLAR_VOICE_CLOUD_API_KEY` or `cloud.api_key` in `voice.toml`;
a provider-specific env var (`OPENAI_API_KEY`, `XAI_API_KEY`, …)
works too.

**What leaves the Pi in cloud mode:** the transcribed text of the
question only. The cloud model sees the same 11 read-only intent
tools the local model sees, and its answer is mapped through the
same tool-call gate — a model that returns free text instead of a
tool call is a refusal, never a spoken answer. Audio stays on the Pi
(cloud STT is not implemented; the default is local STT always).

**Cloud TTS (plan §12):** when a `cloud.tts_provider` is set and the
Pi is online, replies use the cloud voice — `elevenlabs`, `openai`
(`gpt-4o-mini-tts`), `google` (Chirp 3 HD), `speechify`, or `grok`.
When offline or the call fails, Piper speaks the same reply instead.
Only the reply *text* leaves the Pi — never audio of Kiel. The TTS
key defaults to the cloud LLM key when unset.

**Transport:** `curl` as a subprocess (no new crates). The key
travels in a `curl -K` config file written with mode 0600 and
deleted right after the call — never on a command line, so it never
shows in `ps`. `curl` ships on Raspberry Pi OS; the service fails
plainly if it is missing.

**Connectivity (plan §11):** a lightweight check (DNS + HTTPS HEAD
to the provider) every 30 s, cached and shared between the brain
and TTS. Two consecutive failures = offline; the first success
after a failure = back online. A failed cloud call retries once,
then goes local even if the monitor still says online.

## Wyoming glue (Phase B3, plan §8)

`opensolarpi-voice --wyoming-serve 127.0.0.1:10700` exposes the
Pi's STT and TTS over the Wyoming protocol (JSON-line events +
audio payloads) so Home Assistant can use them: `describe`/`info`,
`transcribe` (audio chunks → transcript), `synthesize` (text →
audio chunks, WAV header stripped, real sample rate declared).
The brain step stays in this crate; Wyoming is the glue that lets
the same stages be reached from outside the voice service.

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
guessed. The opt-in cloud path (off by default) POSTs only to the
configured provider — transcript for the brain, reply text for TTS —
and the cloud model only ever sees the same 11 read-only intent
tools; the write-verb guard runs before any model, local or cloud,
ever sees the transcript.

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
`--needle-binary`, `--needle-confidence`, `--cloud`,
`--cloud-provider`, `--cloud-model`, `--cloud-tts`,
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

[cloud]
enabled = false     # off by default — nothing leaves the Pi until set
provider = "openai" # openai | grok | gemini | mistral | deepseek | openrouter | ollama
# model = "gpt-4o-mini"   # unset → the preset's default
# api_key = "..."         # prefer OPENSOLAR_VOICE_CLOUD_API_KEY; never commit a key
tts_provider = "openai"   # elevenlabs | openai | google | speechify | grok (unset → Piper only)
# tts_voice = "alloy"
```

## Chat panel (Phase C, plan §8)

The typed twin of the voice pipeline, in two places:

- **Web GUI** (`web/src/lib/chat.ts` + `ChatPanel.svelte`, a Chat view
  in `App.svelte`): the browser calls the cloud LLM directly with the
  same 11 tool definitions; the model only picks the tool, and the
  answer is formatted locally from the daemon's read-only GETs with
  the same one-sentence rules as `answer.rs` (ported to `chat.ts` —
  keep the two in step). Cloud ONLY, off by default: it needs a
  bring-your-own API key, stored in the browser's localStorage and
  never sent to the Pi. No key, no chat. There is no local fallback in
  the browser; a failed cloud call reports its error instead of
  guessing. `show_view` turns switch the GUI view.
- **egui app** (`pi-native-egui/src/chat.rs`, `--view chat`): each
  question runs `opensolarpi-voice --cloud --no-tts --text "<q>"` on
  a worker thread, so the cloud brain and key live in voice.toml /
  env exactly as for voice. Reachable via `--view chat`; the Studio
  layouts have no Chat button yet — `view_for_label` already maps
  "CHAT", so adding the button in the designer later just works.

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
- **The cloud path is proven against mock servers only.** No real API
  key exists anywhere, so no live provider call has ever been made.
  The mock is OpenAI-compatible; Grok TTS uses the documented
  OpenAI-shaped path, unproven against the live API. Google TTS
  returns base64 audio, decoded in-crate. A first real call (any
  provider, any key) is the remaining cloud proof — and it is Kiel's
  key to supply, never the repo's.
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
