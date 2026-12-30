# OpenSolarPi Voice AI — Plan (read-only, on-device)

**TinyASR swap + pipeline fix (Dec 30, 2026):** STT is now Telegram
TinyASR (Apache-2.0 since Dec 29; vendored crate
`edge/crates/tinyasr`, en-ru-uk pack for every RAM tier — no
tiny/base pick), Whisper kept only as a `stt.engine =
"whisper-cpp"` fallback. The same pass fixed the install/runtime
wiring that kept voice from ever working end-to-end: voice binaries
copied by install-pi.sh + PATH symlinks in image/installer,
ffmpeg/alsa/python deps, first-boot runtime install (TinyASR,
Piper, Needle, openWakeWord venv + detector wrapper), daemon port
8080 defaults, loopback read-only telemetry for MCP, writable audit
path, listen-loop error survival, honest `--check`/status. Sections
below describing Whisper tier picks are history. Benchmark (VM x86,
Piper-synthesized phrases): TinyASR 30–148 ms, 63 MiB vs Whisper
tiny 2.0–2.5 s, 242 MiB / base 4.0–4.7 s, 372 MiB. Pi ARM64 +
real mic still hardware-gated.



**Status:** Phase A done (Dec 7, 2026 — read-only MCP server, `edge/crates/opensolar-mcp-server`, 8 tools, no write tools exist). Phase B1 done (Dec 7, 2026 — `edge/crates/opensolar-voice`: wake word + Whisper Tiny adapter + zero-LLM classifier over the §10 list + Piper adapter; proof is `--text` mode + integration test against the real MCP server, since no whisper/openWakeWord/Piper install or model exists in the build VM and no mic on a Pi yet). Wake word decided Dec 7, 2026: default is **"hey jarvis"** (openWakeWord's built-in hey_jarvis model — verified to load, no custom training needed); "Hey Open Solar" remains a possible custom-trained model later, not the default. Phase B2 done (Dec 7, 2026 — hybrid brain: B1 classifier first, real Needle 2 CLI only for what it can't match; bench `edge/crates/opensolar-voice/tests/needle_bench.rs` against the real model: raw Needle 24/40 (60%) on the §10 list + synonyms + out-of-list, with high-confidence wrong calls and confidence that doesn't separate right from wrong — so the hybrid ships and scores 40/40; write-verb guard is final before any model, since Needle maps "turn the generator on" to the status tool at 0.96. Needle proven on x86 in the VM only; on-Pi latency/RAM still hardware-gated). Phase B3 done (Dec 7, 2026 — cloud LLM brain with local Needle fallback + cloud TTS with local Piper fallback + Wyoming glue, in `edge/crates/opensolar-voice`: `cloud.rs` with provider presets openai/grok/gemini/mistral/deepseek/openrouter/ollama — Claude via the openrouter preset since its API is not OpenAI-compatible — plus cloud TTS presets elevenlabs/openai/google/speechify/grok; transport is `curl` as a subprocess, keys via a mode-0600 `curl -K` config file deleted right after, never on argv; connectivity cached 30 s, two failures = offline; hybrid order guard → classifier → cloud-if-online (Err falls through) → Needle; `LOCAL/CLOUD` chip in the audit log and `--text`/listen output; Wyoming server on `--wyoming-serve` handles describe/info/transcribe/synthesize. Integration proof in `tests/cloud_fallback.rs` against mock OpenAI-compatible + mock MCP servers: cloud answers novel phrasing, a dead cloud falls back to local without a restart, and the same command gets the same reply online (cloud) then offline (local). Cloud proven against mocks only — no real API key exists, so no live provider call has ever been made; Grok TTS uses the documented OpenAI-shaped path, unproven against the live API; on-Pi latency/RAM still hardware-gated). Phase C done (Dec 7, 2026 — 8 GB tier + GUI chat panel: first-boot `opensolar-voice-models` script + oneshot service download the Whisper model matching the board's RAM (tiny < 6 GiB, base >= 6 GiB) into `/usr/share/opensolarpi/voice/models` — the image is built once for every board, so the pick happens on first boot, not at image-build time; voice binaries ride in the image + OTA tarball via CI; web Chat view (`web/src/lib/chat.ts` + `ChatPanel.svelte`, cloud only, BYO key in localStorage, off by default — the model only picks the tool, the answer is formatted locally with the same one-sentence rules as `answer.rs`) and egui Chat view (`pi-native-egui/src/chat.rs`, `--view chat`, runs `opensolarpi-voice --cloud --no-tts --text` on a worker thread). Proven: model script downloaded ggml-base.en.bin (142 MB) for a 7.7 GiB board and the service's `--check` reports it; web chat tests + egui chat tests green. Chat is cloud-only in both GUIs — no live provider call has ever been made (no real API key), and the egui panel has no nav button in the Studio layouts yet, so it is reachable via `--view chat` until the designer gains one). Phase D done (Dec 7, 2026 — hardening: `MemoryMax=20%` cgroup cap + `Nice=5`/`CPUWeight=10` in `opensolarpi-voice.service`, installed and enabled by the image and `install-pi.sh`, `opensolar` in group `audio`; idle timeout 300 s recycles the MCP client; audit log rotates at 1 MiB keeping 500 lines; `--check` reports the resource budget and the resolved TTS voice; sustained load test `tests/load_sustained.rs` — 120 commands, peak tree RSS 15 MiB against the 4 GB cap of 819 MiB, 0 MiB growth, p95 latency 2.9 ms, all daemon requests GETs; wake-word detector stdin writes moved to a writer thread so a wedged detector can't stall the deadline. Mic and Piper voice still Kiel's picks — USB mic recommended now, lessac-medium the provisional default voice — and the on-Pi listen loop + live cloud call are still hardware-gated). Written Dec 5, 2026, at Kiel's request.

**Offline-only rework (Dec 7–8, 2026 — REMOVES Phase B3's cloud half and Phase C's chat panels):** Kiel's direction Dec 7: "the voice stuff is a complete mess. We have to go completely offline LLM only." Removed: `cloud.rs` + `tests/cloud_fallback.rs`, all `cloud_*` config/env/flags, cloud TTS, the web Chat view (`chat.ts`/`ChatPanel.svelte`) and the egui Chat view (`--view chat`). What replaced them: a persistent title-bar voice listener on every page — web (`web/src/lib/voice.ts` + `TitleBarVoice.svelte`, mic push-to-talk via `getUserMedia` + typed questions) and egui (`pi-native-egui/src/chat.rs`, TALK/STOP via `arecord` + typed questions) — backed by new daemon routes `POST /api/v1/voice/turn` (WAV), `POST /api/v1/voice/text`, `GET /api/v1/voice/status`, all admin-gated. Wyoming serving stays, fully local (local Whisper + local Piper, no egress). `tests/offline_only.rs` asserts a real `--text` turn makes no network call (hostile `curl` shim on PATH). §11/§12 below describe the removed design and are kept as history, not as current behaviour.
**Goal:** Talk directly to the Raspberry Pi — mic on the Pi, voice activates the AI — and ask it about the solar system. Basic commands only: report status, answer questions, switch views. Never change anything.

## 1. The rules that shape everything

1. **Read-only, by construction.** The AI's only tools are reads (live metrics, totals, history, forecast, settings *read*, alerts) plus view-switching in the GUI. No inverter writes, no settings writes, no generator control, no system changes. Even if the model mishears, there is nothing destructive it can call.
2. **Resource budget: ≤20% hard cap, ≤10% target.** Voice + language models together must stay under 20% of the machine's RAM and CPU, aiming for 10%. Monitoring is the Pi's real job and keeps priority (voice work runs niced down; the daemon is never starved).
   - 4 GB Pi: ≤800 MB RAM hard cap, ≤400 MB target. Idle (just listening) ≤~60 MB.
   - 8 GB Pi: ≤1.6 GB RAM hard cap, ≤800 MB target. Idle (just listening) ≤~60 MB.
   - CPU: idle ≤5% total; a single command may burst to ~1 core for a few seconds, but the sustained average stays under 10%.
   - Consequence: only the wake-word detector stays resident. STT and LLM load when the wake word fires and unload after an idle timeout. Nothing sits in RAM "just in case".
3. **Offline-only (Dec 7–8, 2026 rework — supersedes the old rule).** Nothing leaves the Pi — no audio, no text, no telemetry, ever. The cloud escalation in §11/§12 was removed entirely: no provider presets, no BYO keys, no cloud fallback chain. The default path is the only path.
4. **Fixed command list, short replies.** The on-device brain does intent matching over ~10–20 commands, not open-ended chat. Anything outside the list gets a plain "I can't do that". Replies are kept short: at 10–30 tokens/sec, a 30-token answer takes 1–3 seconds.

## 2. Architecture

```
Mic (USB mic / array on the Pi)
  → Wake-word detector (always on, ~52 MB)
  → Speech-to-text (loads on wake, unloads after)
  → Intent / tiny LLM (loads on wake, unloads after)
  → Read-only MCP tools → daemon's existing REST API (127.0.0.1:18081)
  → Text-to-speech reply (Piper, loads on demand)
  → Speaker + optional on-screen transcript / view switch
```

- **MCP server (Phase A, prerequisite):** a small stdio sidecar that wraps the daemon's existing `/api/v1/*` routes as read-only MCP tools. One fixed *tool set*: `get_metrics`, `get_totals`, `get_history`, `get_forecast`, `get_settings` (read), `get_alerts`, `get_sys_status`, `switch_view`. No write tools exist in the server at all, so no client can smuggle one in. This is also what lets Claude / Grok / ChatGPT / Muse talk to the system from outside.
- **Voice service (Phase B):** a small on-Pi service owning mic → wake → STT → LLM → TTS. Talks to the MCP server over stdio (same machine). Owns the audio devices; nothing else touches the mic.
- **Hybrid routing (decided, §11 — REMOVED Dec 7, 2026):** the voice service used to route the LLM step to a cloud provider's model when the Pi had internet, falling back to local Needle when it didn't. Deleted in the offline-only rework: local Needle only, always.
- **GUI voice bar (Phase C, reworked Dec 7–8, 2026):** a persistent title-bar listener in the web GUI / egui app using the same read-only tools — mic push-to-talk + typed questions, local only. (Was: a cloud-only chat panel with a bring-your-own API key — removed.)
- **Staleness rule (carried over from the Phase 6 live-preview work):** if the daemon hasn't polled recently, the voice answer says the data is stale or shows "—". Never reads a frozen number out loud as if it were live.

## 3. Voice model options (speech-to-text — the ears)

All four are fully offline. The wake-word detector is the same in every option (Section 4).

### Option V1 — Whisper `tiny.en` via whisper.cpp ⭐ 4 GB pick
- 39M params, ~42 MB file, ~180 MB RSS. 10 s of speech transcribed in ~2 s on a Pi 5; 3 s of speech in ~0.7 s. Accuracy ~88% on clean commands.
- Cheapest option that is still good. Best fit for the 4 GB tier and for short command phrases in a quiet room.
- Licence: MIT. Runtime: C/C++, no Python needed.

### Option V2 — Whisper `base.en` via whisper.cpp ⭐ 8 GB pick
- 74M params, ~148 MB file, ~385 MB RSS. 10 s of speech in ~3.8 s; ~94% accuracy on clean speech, noticeably better with accents and background noise than tiny.
- The accuracy pick. Fits the 8 GB tier comfortably; on 4 GB it only fits if paired with the smallest LLM (V1 + Needle, Section 5) and with STT unloaded before the LLM loads.
- Licence: MIT.

### Option V3 — Vosk small English model
- ~50 MB model, streaming recognition (partial results as you speak), very low CPU, ~100 MB RSS.
- Lowest resource use of all four and the simplest to embed. Trade-off: clearly lower accuracy than Whisper — fine for a fixed list of short commands ("show battery", "solar power"), weaker on free-form questions.
- Licence: Apache-2.0. Needs a bench against Kiel's actual command list before picking it over V1.

### Option V4 — faster-whisper (Wyoming protocol)
- Same Whisper weights as V1/V2 (`tiny` or `base`), different runtime: Python + CTranslate2, spoken over Home Assistant's Wyoming protocol.
- Pick this if OpenSolarPi ever wants Home Assistant's voice ecosystem (their Assist pipeline, their mic/satellite hardware) instead of a bespoke glue layer. Costs a little more RAM than whisper.cpp for the same weights; easier to wire up.
- **This is the glue for the local design:** Wyoming is the standard protocol for splitting cheap on-device stages (wake, STT) from a brain — here the brain is local Needle, reached over the same protocol, so the pipeline can later talk to Home Assistant's voice ecosystem too.
- Licence: MIT (weights) / Apache-2.0 (Wyoming glue).

## 4. Supporting pieces (not one of the four — same in every option)

- **Wake word:** openWakeWord — 4.2 ms per audio chunk, ~128 ms detection latency, ~3.8% of one core, 52 MB RAM, <0.5 false activations per day. Open source, custom wake word trainable. Kiel's pick (Dec 7, 2026): **"hey jarvis"** — openWakeWord's built-in hey_jarvis model, verified to load, no custom training needed. "Hey Open Solar" would need a custom-trained model and remains a possible later option, not the default. **Configurable:** the wake word is a setting, not a hardcoded string — changeable in the GUI (Settings → Voice) and in the config file, no rebuild. Changing it selects/trains the matching openWakeWord model for the new phrase and restarts just the listener. Porcupine is the closed alternative with a free tier; openWakeWord is the default because OpenSolarPi is fully open source.
- **Text-to-speech (replies):** Piper — small VITS voices, several times faster than real time on a Pi 5, ~100 MB RSS while speaking. MIT licence. **Yes, male and female, with options:** dozens of English voices, US and British. Female (US): Amy, Lessac, LJSpeech, Kristin; male (US): Ryan, Joe, Bryce, Danny, John, Norman, Sam; British: Alan (male), Cori and Alba and Jenny Dioco (female). Quality tiers x-low / low / medium / high — medium models are ~60 MB and answer in 1–2 s on ARM; high models are ~110 MB and take 2–4 s. **The voice is a setting** (Settings → Voice, pick by voice ID), plus speed/pitch tweaks — Kiel picks after hearing samples. Multi-speaker models (LibriTTS, VCTK) bundle many speakers in one file. Piper does no voice cloning. Local Piper is the only voice — there is no cloud TTS any more (§12, removed).
- **Mic hardware (open item):** the Pi has no built-in mic. Needs a USB mic or mic array on the Pi (e.g. a ReSpeaker-style array if far-field listening matters). Not chosen yet.

## 5. LLM options (the brain — intent matching + short answers)

All four are small, quantized (Q4_K_M unless noted), run on CPU via llama.cpp / Ollama, and fit the resource budget. Numbers are published Pi 5 measurements, not estimates.

**Decided (Dec 5, 2026): Needle (L1) is the brain in both tiers.** The other three stay as documented alternates if Needle proves too narrow, but the default build uses Needle everywhere. The thing that swaps with RAM is the speech-to-text model, not the LLM: Whisper tiny on 4 GB, Whisper base on 8 GB.

### Option L1 — Needle (14 MB function-calling model) ⭐ 4 GB pick
- 14 MB. 248–314 tokens/sec decode on a Pi 5 8 GB CPU, 43–46 MB peak RAM, whole requests in 76–149 ms.
- Built for exactly one job: map an utterance to a tool call. For a fixed list of basic commands it is the fastest and cheapest option by a wide margin, and it leaves the most headroom for monitoring.
- Caveats: very new (Sept 2026), narrow by design — it does not chat. If Kiel asks something outside the command list, the answer is a canned "I can't do that", not a real reply. Needs a bench for reliable tool choice on our exact tool set.

### Option L2 — Qwen3 0.6B (Q4_K_M) — 4 GB alternate
- ~0.4 GB file, ~16.6 tokens/sec on a Pi 5. Small enough to hold a short conversation and do simple tool calls.
- The smallest general chat model that is actually usable. Good when the command needs a one-sentence explanation, not just a tool call.

### Option L3 — Gemma 3 1B (Q4_K_M) ⭐ 8 GB pick
- ~0.8 GB file, ~10 tokens/sec on a Pi 5 (one report measured 18–22). Google's current small model; better instruction-following and tool use than the 0.6B class.
- The balanced 8 GB pick: real short answers, reliable intent matching, still leaves room for Whisper base alongside it.

### Option L4 — Qwen2.5-1.5B-Instruct (Q4_K_M) — 8 GB max
- ~1.0 GB file, ~10–12 tokens/sec on a Pi 5. The most capable model that still fits the 20% cap on 8 GB, and only just — it is the ceiling, not the default.
- Pick this only if L3 proves too weak on tool choice. Do not pair with Whisper base on 8 GB without unloading STT first (see totals below).

**Deliberately excluded (over budget):** Llama 3.2 3B (~2.0 GB resident, ~5 tok/s) is 25% of an 8 GB Pi and 50% of a 4 GB Pi — over the 20% cap. Phi-3.5-mini (2.4 GB) is worse. Both are good models; they just don't fit the rule Kiel set.

**Zero-LLM fallback:** for a fixed command list, a tiny intent classifier (or even keyword matching on the transcript) uses ~0 extra resources and cannot hallucinate. Worth keeping as the fallback if every LLM option proves flaky on tool choice — the plan's Phase B proof step tests this first.

## 6. The two tiers (totals — this is where the budget is enforced)

### 4 GB Pi — recommended stack
| Stage | Component | RAM |
|---|---|---|
| Idle (always on) | openWakeWord | ~52 MB (~1.3%) |
| Active (+STT) | + Whisper tiny.en | ~180 MB |
| Active (+brain) | + Needle | ~45 MB |
| Active (+voice) | + Piper (while speaking) | ~100 MB |
| **Active total** | | **~380 MB (~9.5%) — inside the 10% target** |

- 8 GB alternate for the same tier: swap Needle → Qwen3 0.6B (~0.4 GB) and the active total is ~700 MB (~17.5% of 4 GB) — still under the 20% cap, but only if STT unloads before the LLM loads. Default stays Needle on 4 GB. **STT swaps by RAM: Whisper tiny here; Whisper base on 8 GB (same Needle brain).**

### 8 GB Pi — recommended stack
| Stage | Component | RAM |
|---|---|---|
| Idle (always on) | openWakeWord | ~52 MB (~0.7%) |
| Active (+STT) | + Whisper base.en | ~385 MB |
| Active (+brain) | + Needle | ~45 MB |
| Active (+voice) | + Piper (while speaking) | ~100 MB |
| **Active total** | | **~582 MB (~7%) — well inside the 20% cap** |

- **STT swaps by RAM (decided):** 8 GB gets Whisper base, 4 GB falls back to Whisper tiny; the brain stays Needle in both. Nobody with an 8 GB Pi gets the worse transcription, nobody with a 4 GB Pi gets a stack that doesn't fit.
- Optional upgrade on 8 GB: swap Needle → Gemma 3 1B (~0.8 GB) for real short answers, active total ~1.34 GB (~17%); or → Qwen2.5-1.5B (~1.0 GB), ~1.54 GB (~19%) — legal but tight, STT must unload before the LLM loads. Neither is the default.

## 7. Safety and privacy

- **Read-only tools only.** The MCP server exposes no write tools, so no model — local only, there is no cloud model any more — can change the system through it. View-switching is a UI action, not a system change.
- **Audio never leaves the Pi.** Wake word, STT, LLM and TTS all run on-device.
- **Cloud escalation — REMOVED Dec 7, 2026 (was §11, opt-in in principle):** the LLM step no longer goes to any cloud provider; there is no key anywhere in the repo or the image, because there is nothing to key.
- **Wake word is not speaker verification.** Anyone in the room who says the wake word can ask it things — but all it can do is read status and switch views. Kiel's separate voice-lock idea (voiceprint + spatial tracking) is a later, separate project; do not conflate it with this one.
- **Audit:** every voice command is logged locally (transcript + tool called + timestamp) so a misheard command can be reviewed. No audio is stored by default.

## 8. Phases (in order — each one gates the next, and each one is shippable on its own)

### Phase A — Read-only MCP server (~1 session)
- **Goal:** any AI can read the system, none can change it.
- **Steps:** stdio sidecar over the daemon's existing REST API; 8 tools — metrics, totals, history, forecast, settings-read, alerts, sys status, switch-view. No write tool exists in the server at all.
- **Proof:** an MCP client (Claude Code / the designer's acceptance-harness pattern) lists the tools, calls each, gets live values.
- **Stop here and you have:** Claude / Grok / ChatGPT / Muse talking to OpenSolarPi from outside. No voice yet.

### Phase B1 — Wake word + STT + fixed commands, no LLM (~1 session)
- **Goal:** spoken commands work, offline, with the smallest possible brain.
- **Steps:** openWakeWord ("hey jarvis", configurable — built-in hey_jarvis model) → Whisper tiny → the zero-LLM intent classifier over the §10 command list → Piper reply.
- **Proof:** speak each of the 11 commands, correct spoken answer every time; out-of-list commands refused, not guessed.
- **Stop here and you have:** a working voice on the Pi — fixed commands, offline, ~230 MB active.

### Phase B2 — Needle brain + full vocabulary (~1 session)
- **Goal:** the full vocabulary, understood properly.
- **Steps:** Needle replaces the classifier as the brain (both tiers); full §10 vocabulary with synonyms; view switching; one-sentence answers with units; stale data announced as stale.
- **Proof:** accuracy over the command list including synonyms; every out-of-list command refused; end-to-end latency and RAM/CPU per command measured on a real Pi.
- **Stop here and you have:** the full local voice assistant.

### Phase B3 — Wyoming + cloud fallbacks (~1 session) — REMOVED Dec 7, 2026

- **Was:** better models when online, same voice when offline — Wyoming glue; cloud LLM when online (any provider, §11 — BYO key) with per-request fallback to local Needle; cloud TTS (§12) with fallback to Piper; LOCAL/CLOUD chip on the on-screen transcript. **Now:** Wyoming glue stays, fully local; the cloud half is deleted (see the status line). The phase's surviving work is the Wyoming server on `--wyoming-serve`.

### Phase C — 8 GB tier + GUI voice bar (~1 session)
- **Goal:** the 8 GB board gets the better ears, and a persistent title-bar listener for when you don't want to talk.
- **Steps:** installer detects board RAM and picks the stack — Whisper base on 8 GB, tiny on 4 GB (brain stays Needle in both tiers; the other LLMs remain documented alternates only). Add the title-bar voice listener in the web GUI / egui app — mic push-to-talk + typed questions, local only. (Was: a cloud-only BYO-key chat panel — removed Dec 7–8, 2026.)
- **Proof:** 8 GB board answers with base accuracy; 4 GB board unchanged.

### Phase D — Hardening (~1 session)
- **Goal:** it can't take the monitor down.
- **Steps:** cgroup memory cap at the 20% ceiling; unload/idle-timeout tuning; mic hardware decision (USB mic vs far-field array); wake-word final; Piper voice pick.
- **Proof:** sustained load test — voice never starves the daemon; the resource budget holds.
- **Done Dec 7, 2026:** see the status line at the top of this file. The sustained load test is `edge/crates/opensolar-voice/tests/load_sustained.rs`. Mic and Piper voice remain Kiel's picks (recommendation recorded in §9); the on-Pi listen loop is still hardware-gated.
- **Estimated effort (Dec 5, 2026 — estimate, not a promise):** A ~1, B1 ~1, B2 ~1, B3 ~1, C ~1, D ~1 — about 6 sessions total. Spoken fixed commands after A+B1 (~2 sessions); full local voice after A+B2 (~3); whole plan 2–3 weeks of sessions. Wall-clock stretches with the go-ahead taps on flagged build/push steps and with the real-Pi proof, which needs Kiel's board and a mic choice.

## 9. Open decisions (Kiel's calls)

1. **Wake word** — decided Dec 7, 2026: "hey jarvis" (openWakeWord's built-in hey_jarvis model; no custom training needed). "Hey Open Solar" remains a possible custom-trained model later, not the default. **Final in Phase D (Dec 7, 2026)** — hey jarvis is the shipped default. **Configurable:** a setting in the GUI (Settings → Voice) and the config file — changeable without rebuilding; changing it retrains/selects the matching openWakeWord model and restarts just the listener.
2. **Which Pi is the target?** Decided: both tiers ship; the installer detects board RAM and picks the stack (tiny on 4 GB, base on 8 GB).
3. **Cloud escalation** — decided Dec 7, 2026: no. The offline-only rework removed it (§11, deleted). Nothing to list.
4. **Mic hardware** — USB mic now, or a far-field array for across-the-room use. **Recommendation (Phase D, Dec 7, 2026): USB mic now** — simplest, works with the ffmpeg ALSA default capture already configured; a far-field array is the later step if across-the-room listening matters. Still Kiel's pick, and needs a real Pi to prove.
5. **Voice (TTS)** — Piper voice is a setting (male/female, US/GB — see §4); Kiel picks after hearing samples. **Provisional default (Phase D, Dec 7, 2026): `en_US-lessac-medium`** — verified speaking in the VM; the setting is configurable (`service.tts_voice_name`, default voice file `voices/en_US-lessac-medium.onnx` next to the model dir), and with no voice file installed replies stay text-only. (Cloud TTS, §12, was removed Dec 7, 2026 — Piper only.)
6. **Command list** — decided, see §10 Command vocabulary.

## 10. Command vocabulary (decided Dec 5, 2026 — Kiel: "you decide, make it logical")

**Design rules**
- **Verb-first.** Every command starts with the action: *tell*, *show*, *what's*, *how much*, *is*. You say what you want, then what about.
- **One intent, one canonical phrase.** Synonyms map to the same tool call, so the model never has to guess between two similar-sounding commands.
- **"Show" switches the screen; "tell me / what's / how much" speaks a reading.** Same nouns, different verb, no ambiguity.
- **Short spoken answers, one sentence, numbers always with units:** kW to one decimal, state of charge as a whole percent, kWh to one decimal, amps whole.
- **It talks back** (Piper TTS): every command gets a spoken reply, not just a screen change.
- **Out-of-list → "I can't do that."** Never a guessed answer. Stale data → "that reading is stale", never a frozen number read out as live.

| Intent | Say this | Also understood | It answers |
|---|---|---|---|
| Solar right now | "how much solar right now" | "what's the solar output", "solar power" | "Solar is producing 10.4 kilowatts." |
| Charge rate | "tell me the current solar charge rate" | "what's the charge rate", "how fast is the battery charging" | "Solar array charging at 8.2 kilowatts." (discharging: "Battery is discharging at 1.1 kilowatts.") |
| Battery | "what's the battery at" | "battery level", "how much charge" | "Battery is at 75 percent, 38.4 kilowatt-hours remaining." |
| Total load | "what's the total load" | "what's the home load", "how much are we using" | "Total load is 3.2 kilowatts." |
| Generator | "is the generator running" | "generator status" | "Generator is on standby." / "Generator is running, producing 6.0 kilowatts." |
| Per string | "what's string one doing" | "how's string two", "string three power" | "String 1 is producing 2.6 kilowatts." |
| Today's solar | "how much solar today" | "how much did we make today" | "Today's solar production is 42 kilowatt-hours." |
| Today's use | "how much did we use today" | "today's consumption" | "Today's home use is 28 kilowatt-hours." |
| Alerts | "any alerts" | "anything wrong", "any problems" | "No active alerts." / "One alert: …" |
| Show a view | "show power flow" | "show energy / devices / alerts / settings" | Switches the screen, confirms: "Showing Energy." |
| Status summary | "how's the system" | "give me a status", "system status" | "Solar 10.4 kilowatts, battery 75 percent, load 3.2 kilowatts, generator standby." |

## 11. Cloud model with local fallback (decided Dec 5, 2026 — REMOVED Dec 7, 2026)

> Removed in the offline-only rework (see the status line at the top). Everything below describes the deleted design and is kept as history only. There is no cloud path in the code any more: `cloud.rs` is deleted, cloud config keys are load errors, and `tests/offline_only.rs` asserts no network call happens.

Kiel: "If we have internet we can access a better model. But fall back to the local LLM if we lose the internet." This is a designed option in the plan, not a separate project.

- **Shape:** when the Pi has internet, the voice pipeline may route the LLM step to a cloud provider's model (better answers, open-ended questions) while wake word and speech-to-text stay local. When the internet drops, it falls back to local Needle automatically — same commands, same voice, slightly shorter answers. The fallback is per-request: each question checks connectivity first; a failed cloud call retries once, then goes local. No restart, no settings change.
- **Why Wyoming:** the Wyoming protocol is the standard glue for exactly this split — cheap on-device stages (wake, STT) speaking to a brain that can live locally or remotely. Using it means the cloud/local switch is a config change, not a rewrite, and the pipeline can later talk to Home Assistant's voice ecosystem too.
- **RAM when cloud is active:** the local LLM unloads, so the Pi-side stack is just wake word (~52 MB) + Whisper tiny/base (~180/385 MB) + Piper (~100 MB while speaking) — ~330 MB on 4 GB with tiny, ~540 MB on 8 GB with base. The cloud model uses no Pi RAM at all.
- **What leaves the Pi in cloud mode:** the transcribed text of the question plus the read-only system snapshot the local model would have seen (same fields, same limits). Audio stays on the Pi unless cloud STT is explicitly enabled (default: local STT always). No audio recording is stored.
- **Offline detection:** a lightweight connectivity check (DNS + HTTPS HEAD to the provider, every 30 s, plus failure counting on each call). Two consecutive failures = offline; first success after a failure = back online. The voice reply says nothing about the switch unless asked — but the on-screen transcript can show a small LOCAL/CLOUD chip so Kiel can see which brain answered.
- **Scope guard (unchanged):** cloud or local, the tools are the same read-only set. A better model can answer better; it cannot do more.
- **Any cloud LLM:** yes — the provider is a setting, not a hardcoded choice. It speaks the OpenAI-compatible chat API, which nearly every cloud provider offers, so effectively any cloud LLM works: Claude, Grok, OpenAI, Gemini, Mistral, DeepSeek — or OpenRouter as a gateway to dozens of them — plus Ollama or llama.cpp on the LAN over the same interface, no cloud at all. BYO key for the cloud ones. Still open: which providers to list as ready-made presets, and whether cloud STT is ever enabled (default no).

## 12. Cloud voices (TTS) with local fallback (decided Dec 5, 2026 — REMOVED Dec 7, 2026)

> Removed in the offline-only rework (see the status line at the top). Everything below describes the deleted design and is kept as history only. TTS is local Piper only.

Same pattern as the cloud LLM (§11): when online, spoken replies may use a cloud voice — much more natural than Piper; when offline, Piper speaks instead. Per-request failover, no restart. Only the reply *text* goes to the provider — never audio of Kiel. Bring-your-own API key, off by default until a key is configured.

Options (5):
1. **ElevenLabs** — the most natural and expressive; Flash/Turbo $40 per 1M chars (~3.6¢/min of speech), v3/v4 $80 per 1M; Starter $6/mo; instant voice cloning from a short sample. The quality pick; also the priciest.
2. **OpenAI tts-1 / gpt-4o-mini-tts** — tts-1 $15 per 1M (~1.4¢/min), tts-1-hd $30 per 1M; gpt-4o-mini-tts is token-billed and steerable by instruction. Simplest if Kiel already has an OpenAI key. Note: tts-1 is listed as shutting down Jan 6, 2027 — gpt-4o-mini-tts is the forward path, check before choosing.
3. **Google Cloud Chirp 3 HD** — $30 per 1M, with a 1M chars/month free tier (Standard/WaveNet $4 per 1M). Best free tier; very natural HD voices.
4. **SpeechifyAI** — top-five on the independent Artificial Analysis TTS leaderboard (Sep 2026), above every ElevenLabs and OpenAI model, at $6–10 per 1M chars with 500K/month free. Best quality-per-dollar on paper.
5. **Grok TTS (xAI)** — yes, Grok has a voice option: a standalone TTS API (`POST https://api.x.ai/v1/tts`, released April 17, 2026), plus a realtime speech-to-speech agent (`wss://api.x.ai/v1/realtime`). 28 built-in voices — five personas (Eve, Ara, Rex, Sal, Leo) plus 23 more — all multilingual, with inline speech tags for laughter, whispers, and pauses. Voice cloning from a short clip. $15 per 1M chars. Same BYO-key, cloud-when-online / Piper-when-offline pattern as the others. Grok can also be the *brain* via the xAI chat API — voice and brain are separate choices.

Cost at this volume: one spoken answer is ~100–150 characters, so even the priciest option is well under a cent per answer — a few cents a day at most. Piper (local) stays the default voice and the offline fallback.

## 13. Sources for the numbers

Pi 5 measurements quoted from published runs (late 2026): Raspberry Pi's Needle post (Sept 22, 2026); Geerling / pi5-llm-arena / Adafruit Pi 5 LLM runs (Qwen3 0.6B 16.6 tok/s, Gemma 3 1B ~10 tok/s, Llama 3.2 3B 4.6–5.7 tok/s, Qwen2.5-1.5B 11–12 tok/s, Phi-3.5-mini 2.4 GB resident); aura-voice-assistant Pi 5 benchmarks (openWakeWord 52 MB / 3.8% of one core; Whisper tiny.en 180 MB RSS / 0.72 s per 3 s audio; Whisper base.en 385 MB RSS / 1.35 s per 3 s audio; TinyLlama 1.1B 28.5 tok/s decode); faster-whisper Pi 5 notes (tiny: 10 s audio in 2–3 s); Piper faster-than-real-time TTS on Pi 5. All figures are other people's measured runs on Pi 5 8 GB hardware, not our own benchmarks — Phase B re-measures them on Kiel's actual board before anything ships.
