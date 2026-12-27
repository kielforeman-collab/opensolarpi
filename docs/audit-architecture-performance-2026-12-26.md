# OpenSolarPi Architecture, Modularity & Performance Audit

- **Audited Commit:** `c325c67` (`main`, 2026-12-26, workspace `v0.1.4`)
- **Audit Scope:** Full read-only review of the entire repository — Edge Rust workspace (`edge/crates/*`, `cli/`, `simulators/`), Svelte 5 PWA (`web/`), Capacitor wrapper (`mobile/`), Pi touchscreen frontends (`pi-native-egui/`, `pi-native/`), Xanbus tooling (`xanbus-scanner/`, `xanbus-emu/`), ESP32 firmware (`firmware/esp32/`), CI/packaging (`.github/workflows/ci-and-release.yml`, `tools/`), and documentation.
- **Target Hardware Context:** Raspberry Pi 4 / Pi 5 / Pi Zero 2 W (ARM64, 512 MB–8 GB RAM, SD-card storage, Chromium kiosk / DRM touchscreen) and ESP32-S3 / ESP32-P4 displays.
- **Method:** Static analysis, dependency graph inspection, live test & lint baselines, and line-by-line code verification across every subsystem. No production code was modified during this audit.

---

## Executive Summary & Scorecard

OpenSolarPi is an ambitious **128,411 LOC** multi-target solar energy platform spanning **278 source files** across 15+ Rust crates, a Svelte 5 PWA, two Pi touchscreen apps, CAN/Xanbus capture tools, and three ESP32 firmware targets. The recent security hardening rounds and newer subsystems (`opensolar-voice`, `opensolar-mcp-server`, `xanbus-scanner`, `firmware/esp32/profiles/build.rs`, `layouts/shared-chrome.json`) demonstrate strong engineering instincts: clean crate boundaries, single-source-of-truth profile codegen, fail-closed write safety (`read_only_mode = true` by default), and solid unit test coverage on the Rust core.

However, rapid feature growth has accumulated **significant architectural concentration, async-runtime blocking, SD-card write amplification, memory spikes, and dead/duplicated surfaces** that directly impact reliability and responsiveness on Raspberry Pi and ESP32 hardware:

| Subsystem | Files | Source LOC | Modularity | Performance | Key Risk |
|---|---:|---:|---|---|---|
| `edge/crates` (13 crates) | 85 | 43,050 | Needs refactor | **High risk** | `auth.rs` (4,890 LOC) + `config.rs` (2,053 LOC) monoliths; deterministic Tailscale deadlock; paired-device lock-contention self-lockout; SQLite single-Mutex & O(all-history) retention; sync I/O + Argon2id on Tokio workers; MQTT silent lag-death |
| `web/src` (Svelte 5 PWA) | 55 | 21,540 | Needs refactor | **Medium–High** | `Settings.svelte` (3,044 LOC) & `App.svelte` (1,801 LOC); claim-code regex rejects `'L'` (~22.4% of codes); 5 runtime/type bugs hidden by missing `svelte-check`; monolithic JS bundle; deep `$state` proxy churn; 13-request Settings storm |
| `mobile/src` (Capacitor) | 12 | 2,342 | **Broken / dead** | Low | Completely unwired (`cap sync` ships `../web/build`); 5 contract drifts against Edge API; non-hex BLE UUIDs |
| `pi-native-egui` | 28 | 17,603 | Moderate | **High risk** | Synchronous blocking HTTP inside render frames; 60+ Hz CPU spin while recording voice; zombie `aplay` + premature WAV deletion; `layout.rs` (2,158 LOC) god-file; ~4,000 LOC unreachable fallback views |
| `pi-native` (Slint) | 5 | 5,134 (+1,394 `.slint`) | **Legacy duplicate** | N/A | Unshipped legacy app; `settings.rs` (908 LOC) is 100% byte-identical copy-paste of `pi-native-egui/src/settings.rs` |
| `cli` + `simulators` | 2 | 1,046 | Clean | Good | `oscli` hardcodes host `ARCH` in OTA manifests; `opensolar-sim` RX-12K register map is stale |
| `xanbus-scanner` + `xanbus-emu` | 13 | 3,727 | **Exemplary** | **High risk** | `slcan.rs:131` `read_line()` hangs forever on `\r`-terminated Lawicel frames; unbuffered per-frame `File` writes |
| `firmware/esp32` | 78 | 33,969 (+3,434 `.slint`) | Needs extraction | **High risk** | ~9,000 LOC duplicated UI/theme/keyboard/network across 3 targets; sync Modbus blocks GT911 touch 500 ms; S3 RGB bounce buffer = 0 + 2.3 MB PSRAM triple-buffer; P4 Slint 192 KB internal SRAM main stack |
| **Total** | **278** | **128,411** | — | — | — |

### Empirical Verification Baselines (at `c325c67`)

| Check | Result | Notes |
|---|---|---|
| `cargo test --workspace --locked` | **259 passed, 0 failed** | `opensolar-alerts`, `opensolar-sim`, `oscli` have **0 tests** |
| `cargo test` (`xanbus-scanner`) | **38 passed, 0 failed** | Clean crate isolation |
| `cargo test` (`xanbus-emu`) | **6 passed, 0 failed** | Clean emulator |
| `node web/tests/run-tests.mjs` | **58 passed, 0 failed** (2.26s) | Does **not** run `svelte-check` or Vite build |
| `node layouts/generate-chrome.mjs --check` | **OK** | All 20 egui JSON layouts match `layouts/shared-chrome.json` |
| `cargo clippy --workspace --locked --all-targets` | **27+ warnings** | Includes 4 unused manifest deps (`opensolar-core`: `serde_yaml`, `thiserror`, `uuid`; `opensolar-hal`: `async-trait`) and 2 dead functions (`opensolar-sys/src/passwords.rs:164,177`) |
| `cargo tree --workspace --duplicates --depth 1` | **Multiple heavy splits** | Dual TLS (`rustls` 0.22 + 0.23, `tokio-rustls` 0.25 + 0.26, `rustls-webpki` 0.102 + 0.103), dual RustCrypto (`digest` 0.10 + 0.11, `rand_core` 0.6 + 0.10, `signature` 2.2 + 3.0), dual `nix` (0.26 + 0.31), `base64` (0.22 + 0.23), `bitflags` (1.3 + 2.13) |
| `diff -u pi-native/src/settings.rs pi-native-egui/src/settings.rs` | **0 lines changed** | 908 LOC 100% verbatim duplication |

### Architectural Strengths Worth Preserving & Standardizing On

Before listing defects, several subsystems already model the target standard for the rest of the repo:

1. **`edge/crates/opensolar-voice/` & `edge/crates/opensolar-mcp-server/`** — Small, cohesive modules (`audio.rs`, `wyoming.rs`, `intent.rs`, `tools.rs`) with focused responsibilities and zero circular dependencies.
2. **`xanbus-scanner/` & `xanbus-emu/`** — Clean separation between wire decoding (`pgn.rs`, `fast_packet.rs`), analysis (`analysis.rs`), transport (`slcan.rs`), and CLI orchestration.
3. **`firmware/esp32/profiles/build.rs`** — Single-source-of-truth code generation from YAML device profiles directly into embedded Rust tables.
4. **`layouts/shared-chrome.json` + `layouts/generate-chrome.mjs --check`** — Deterministic shared-chrome verification across all 20 touchscreen screens.
5. **Write-safety posture** — `read_only_mode = true` by default, audited write pipeline, Argon2id password/backup KDF, and ChaCha20-Poly1305/AES-GCM authenticated encryption primitives.

---

## 1. Critical Findings (P0 — Fix First)

These issues cause deterministic deadlocks, security bypasses, silent runtime failures, data corruption, or live hardware hangs.

### 1.1 Deterministic Self-Deadlock & Orphaned Child Process in `TailscaleLoginManager`
- **Where:** `edge/crates/opensolar-core/src/providers.rs:466-472` → `:375`, and `providers.rs:626, 724-735`
- **Root Cause:** `TailscaleLoginManager::start()` acquires `let mut session = self.session.lock().unwrap();` and, if a login flow is already running, executes `return self.status();` while `session` is still in scope. `status()` immediately calls `self.session.lock().unwrap()` on the same non-reentrant `std::sync::Mutex`. Separately, `run_login_watchdog()` immediately calls `self.child.lock().unwrap().take()` at `:626`, leaving `self.child` as `None` for the entire lifetime of the process — so `cancel()` at `:724-735` never finds a child to kill.
- **Impact:** Calling `POST /api/v1/remote/tailscale/login/start` twice (e.g., double-tap or page refresh during onboarding) permanently deadlocks a Tokio worker thread and every subsequent Tailscale API call. Clicking Cancel leaves `tailscale up` running for up to 15 minutes.
- **Fix:** Drop `session` (or clone the status DTO directly from `*session`) before returning from `start()`. Keep a kill-handle or `Arc<tokio::sync::Mutex<Option<Child>>>` / cancellation channel so `cancel()` reliably terminates `tailscale up`.

### 1.2 Paired-Device Auth Contention Causes Owner Self-Lockout
- **Where:** `edge/crates/opensolar-api/src/auth.rs:1567-1618`, `:2565-2570`
- **Root Cause:** `note_device_token_use()` acquires `paired_devices.write().await` on **every authenticated request** — and once per hour holds that write lock across a synchronous SQLite `save_kv()` write. Meanwhile, `verify_device_token()` uses non-blocking `paired_devices.try_read()` and returns `false` on `Err`.
- **Impact:** Any concurrent burst of requests from a paired phone (e.g., `web/src/App.svelte:338-343` fires 4 parallel fetches on login) races `try_read()` against `write().await`. Failing `try_read()` returns `401 Unauthorized`, increments `AuthRateLimiter`, and locks the owner out of their own Pi.
- **Fix:** Replace `try_read()` with `.read().await` (or `ArcSwap`), track `last_seen_at` via per-device `AtomicI64` so hot-path requests never acquire a write lock, and persist dirty timestamps asynchronously from a background debouncer via `spawn_blocking`.

### 1.3 Non-Deterministic `DeviceProfile::content_hash()` Invalidates Verifications on Restart
- **Where:** `edge/crates/opensolar-core/src/profile.rs:426, 475, 498-505` (consumed by `control.rs:64`, `detection.rs:483, 563`)
- **Root Cause:** `content_hash()` hashes `serde_json::to_vec(self)`, but `ProfileField::enum_map` and `ProfileSetting::enum_values` use `HashMap<u16, String>`. Rust's default `RandomState` randomizes `HashMap` key order on every process start.
- **Impact:** Every daemon restart changes the profile's SHA-256 `content_hash()`, silently invalidating live-scan verification records stored in SQLite and blocking previously verified write operations until re-scanned.
- **Fix:** Change `enum_map` and `enum_values` to `BTreeMap<u16, String>` (canonical deterministic serialization) and precompute/cache `content_hash` once at profile load time.

### 1.4 `OPENSOLAR_DISABLE_AUTH` Loopback Guard Bypass
- **Where:** `edge/crates/opensolar-api/src/main.rs:436-447` vs `edge/crates/opensolar-api/src/auth.rs:1107-1114`
- **Root Cause:** `main.rs` refuses to bind to a non-loopback address only when `OPENSOLAR_DISABLE_AUTH == "1"`. However, `auth.rs` disables authentication for `"1" | "true" | "yes" | "on"` (case-insensitive).
- **Impact:** Setting `OPENSOLAR_DISABLE_AUTH=true` bypasses the startup safety check and exposes a completely unauthenticated Edge API (including config and write routes) on `0.0.0.0:8080`.
- **Fix:** Extract a single shared `pub fn auth_disabled_from_env() -> bool` helper and call it in both `main.rs` and `auth.rs`.

### 1.5 MQTT Bridge Silent Death on Lag & `ConnAck` Self-Deadlock
- **Where:** `edge/crates/opensolar-mqtt/src/lib.rs:83, 93-189`
- **Root Cause:**
  1. The telemetry publisher loop uses `while let Ok(snap) = rx.recv().await` (`lib.rs:171`). On any `broadcast::error::RecvError::Lagged(n)` (easily triggered during a broker reconnect or SD-card stall), `while let Ok` exits cleanly and permanently terminates MQTT publishing until daemon restart.
  2. Inside the `eventloop.poll()` task, `ConnAck` awaits `client_ev.publish(...).await` for Home Assistant discovery topics into a 128-slot `rumqttc` channel that is drained **only** by the same `eventloop.poll()` loop. If discovery + queued writes exceed 128 items, the event loop deadlocks on itself.
  3. Inner tasks spawned inside the MQTT runner are detached and orphaned on config reload.
- **Impact:** MQTT telemetry and Home Assistant integration silently go dark after brief broker outages or config edits.
- **Fix:** Match `RecvError::Lagged(n)` (log warning and `continue`), dispatch `ConnAck` discovery publishing into a separate bounded task (never inside the `eventloop.poll()` branch), and hold a `CancellationToken` / `JoinSet` so reloads cleanly tear down prior connections.

### 1.6 Web Claim-Code Regex Rejects Valid Codes Containing `'L'` (~22.4% Failure Rate)
- **Where:** `web/src/lib/onboarding.ts:91, 94` vs `edge/crates/opensolar-core/src/onboarding.rs:60`
- **Root Cause:** The Rust backend generates 8-character claim codes from a 32-char alphabet `23456789ABCDEFGHJKLMNPQRSTUVWXYZ` (which **includes `'L'`** and excludes `0, 1, I, O`). The PWA validator uses `/^[2-9A-HJKMNP-Z]{4}-[2-9A-HJKMNP-Z]{4}$/` (which **excludes `'L'`**).
- **Impact:** $1 - (31/32)^8 \approx 22.4\%$ of all genuine claim codes printed on device labels / QR stickers are rejected client-side by the web onboarding UI.
- **Fix:** Align `onboarding.ts` to the exact backend alphabet `[2-9A-HJ-NP-Z]` (or derive from one shared constant/spec tested against Rust).

### 1.7 Five Web Runtime/Type Bugs Hidden by Missing `svelte-check`
- **Where:**
  - `web/src/App.svelte:1428` — renders `Shed below {tier.shed_below_soc_pct}%`, but `TierRuntimeState` has no `shed_below_soc_pct` field → literally displays **`Shed below undefined%`**.
  - `web/src/lib/components/OffGridAutonomy.svelte:608-617` — reads undeclared `fuel_tank_source` property on status payload.
  - `web/src/lib/components/SetupWizard.svelte:502, 526` — assigns mismatched object shape to `DeviceConfig`.
  - `web/src/lib/themes/index.ts` — missing `ThemePlugin` re-export; `web/src/lib/components/AutomationBuilder.svelte:199` calls `POST` instead of `PUT` on rule updates.
  - `web/index.html:5` — Content-Security-Policy omits `media-src 'self' data:`, blocking browser playback of voice WAV `data:` URIs.
  - `web/src/app.css` — missing global definitions for `.kpi-card`, `.grid-4`, `.subbox`, and `.badge.{active,muted,dry}` (causing `VERIFIED` profiles to inherit error/red styling!).
- **Fix:** Add `svelte-check` to `web/package.json` scripts and CI, fix all 6 defects above, and define the missing CSS badge/layout primitives.

### 1.8 `xanbus-scanner` Live SLCAN Hangs Forever
- **Where:** `xanbus-scanner/src/slcan.rs:115-145` (specifically `:131`)
- **Root Cause:** Lawicel/SLCAN adapters terminate every CAN frame with carriage return (`\r`, `0x0D`), never line feed (`\n`, `0x0A`). `slcan.rs:131` calls `BufRead::read_line(&mut line)`, which blocks indefinitely waiting for `\n` or EOF.
- **Impact:** Live USB-CAN capture via SLCAN (CANable / USBtin / Lawicel) never yields a single frame.
- **Fix:** Replace `read_line` with `read_until(b'\r', &mut buf)` (handling optional `\r\n` and `0x07` BEL error bytes) and add a mock serial test feeding `\r`-terminated frames.

### 1.9 Unbounded Memory / OOM DoS Vectors on Edge Daemon
- **Where:**
  - `edge/crates/opensolar-api/src/auth.rs:335, 2529, 3102-3109` — public, un-rate-limited `GET /api/v1/auth/google/start` inserts entries into `google_pending: HashMap` with no capacity cap (trivial remote OOM).
  - `edge/crates/opensolar-voice/src/wyoming.rs:77-84, 182-192` — allocates `vec![0u8; data_length]` directly from untrusted network header length and appends audio chunks to an unbounded `pcm_bytes: Vec<u8>`. Also WAV header slice-index panics in `audio.rs:131` and `wyoming.rs:108`.
  - Unbounded growth maps: `AuthRateLimiter::buckets` (`auth.rs:140`), `detection_scans` (`poller.rs:56`), `tailnet_whois_cache` (`auth.rs:314`), `EepromGuardState` daily maps (`write_pipeline.rs:13-20`), `TCP_POOL`/`SERIAL_POOL` (`modbus.rs:15-45`).
- **Fix:** Enforce strict capacity caps + TTL eviction (LRU/ring) on every in-memory map, rate-limit `/auth/google/start`, cap Wyoming packet size (e.g., 1 MiB) and max utterance duration (e.g., 30 s), and use `.get(..)` bounds checks on WAV parsers.

### 1.10 Dishonest Delivery Claims, Argument Secret Leakage & File-Permission Races
- **Where:**
  - `edge/crates/opensolar-offgrid/src/local_alerts.rs:301-319` — `usb_gsm_sms` sets `delivered_live: true` without opening any serial modem device.
  - `edge/crates/opensolar-offgrid/src/shunt_parallel.rs:138-161` — fabricates an online SmartShunt state when real reads fail.
  - `edge/crates/opensolar-api/src/mcp.rs:79` — passes `--daemon-token <secret>` via command-line `argv` (world-readable via `/proc/<pid>/cmdline` and `ps`).
  - `edge/crates/opensolar-sys/src/passwords.rs:154` & `wifi.rs:114` — write secrets with default `0644` permissions then `chmod 0600` afterward (TOCTOU race).
  - `edge/crates/opensolar-mcp-server/src/tools.rs:179` — reads float `age_seconds` via `.as_u64()`, which always evaluates to `None` → `0`.
  - `cli/oscli/src/main.rs:582` — embeds host `std::env::consts::ARCH` when signing cross-compiled ARM64 OTA manifests on x86_64.
- **Fix:** Return `delivered_live: false` / `not_dispatched` for unimplemented SMS & shunt paths; pass daemon tokens over environment variable or stdin pipe; create secret files atomically with `OpenOptionsExt::mode(0o600)`; parse `age_seconds` with `.as_f64()`; add explicit `--arch` flag to `oscli` OTA signing.

---

## 2. Performance & Resource Efficiency Deep Dive

OpenSolarPi runs 24/7 on constrained ARM64 boards (512 MB–4 GB RAM, flash/SD storage) and microcontrollers (ESP32-S3/P4). The findings below directly explain CPU spikes, sluggish dashboards, SD-card wear, and polling stalls.

### 2.1 Tokio Async-Runtime Blocking & Lock Contention (Edge Daemon)
The Edge daemon runs on a default multi-threaded Tokio runtime (4 workers on a quad-core Pi). Blocking even 2–3 workers stalls Modbus polling, WebSocket heartbeats, and API responses:

1. **Argon2id on Async Workers (`edge/crates/opensolar-api/src/auth.rs:1693-1723`):** Password verification/hashing (~80–250 ms CPU + 19 MiB RAM per login on Pi 4) executes directly inside `async fn` while holding `password_hash.read().await`. **Fix:** Clone the hash string, drop the lock, and run Argon2id inside `tokio::task::spawn_blocking` gated by a `Semaphore` (e.g., max 2 concurrent KDFs) to prevent RAM spikes under login bursts.
2. **~25 Synchronous SQLite Calls on Async Workers:** `handlers/alerts.rs:16,28,62`, `handlers/automation.rs:31,38,57,59,101`, `handlers/metrics.rs:250,261,281,312`, `auth.rs` (~15 sites), `remote.rs:48,83,124,168`, `setup.rs:98,374`, `ecosystem.rs:71,585,701`, and `detection.rs:547-550` call blocking `Storage` methods directly on Tokio workers — often while holding `state.config.write().await` or auth write locks.
3. **Lock Held Across Network HTTP in 2s Poller (`edge/crates/opensolar-api/src/offgrid.rs:955-958` → `local_alerts.rs:292`):** Holds `offgrid_local_alerts.write().await` across an external Meshtastic HTTP `.send().await`. Because `poller.rs:410` acquires this lock on every 2-second cycle, a slow Meshtastic node stalls polling past the 5-second staleness threshold and marks the entire solar plant `stale: true`.
4. **Blocking OS Subprocesses & Hardware Sysfs on Async Workers:**
   - `edge/crates/opensolar-offgrid/src/homestead.rs:197-205` — synchronous `std::fs::read_to_string` on DS18B20 1-Wire sysfs (blocks in kernel for ~750 ms per sensor conversion!).
   - `edge/crates/opensolar-offgrid/src/ags.rs:619-637` & `load_manager.rs:507` — synchronous `Command::new("gpioset")` called directly inside `poller.rs:411`. Note: on `libgpiod` v2 (Bookworm/Trixie), `gpioset` without `-t` blocks **forever** until signalled!
   - `ecosystem.rs:30-38,67,86,333,525`, `remote.rs:27,75,117`, `setup.rs:169`, `ota.rs:539-696,994-1034` — synchronous `nmcli`, `tailscale`, `vcgencmd`, and tarball extraction on async workers.
   - `voice.rs:132-160` — scans all `/proc/*/cmdline` entries and reads the entire `voice-audit.jsonl` file synchronously on async workers.
   - `edge/crates/opensolar-offgrid/src/vedirect.rs:53-120` — reopens the USB serial port on every `GET /api/v1/offgrid/status` (1–2 s block), and slices `buf[..len]` including pre-`\r\n` garbage bytes.

### 2.2 SQLite Concurrency Bottleneck & SD-Card Write Amplification
- **Where:** `edge/crates/opensolar-storage/src/lib.rs:84-86, 246-264, 358-455`, `edge/crates/opensolar-api/src/poller.rs:416-439`
- **Bottlenecks:**
  1. **Single `Mutex<Connection>` defeats WAL mode:** Although WAL is enabled, routing every read and write through one `Mutex<Connection>` serializes all queries behind writes, backups (`VACUUM INTO`), and retention. Worse, 27 `.lock().unwrap()` calls convert any single panic into permanent poison-panics across the daemon.
  2. **Missing pragmas & indexes:** No `PRAGMA busy_timeout = 5000`, no `PRAGMA journal_size_limit`, 20 of 23 queries skip `prepare_cached`, and `write_audit_log` lacks a composite index on `(date_utc, status, device_id, setting_key)`.
  3. **O(All-History) daily retention rewrite (`lib.rs:358-455`):** `run_telemetry_retention()` queries `WHERE ts < ?1` (everything older than 30 days), loads all historical rows into RAM, aggregates them into 5-minute buckets, `DELETE`s **every row older than 30 days** (including months/years of already-downsampled rows!), re-`INSERT`s them all, and runs a full blocking `VACUUM` every 7 days. On a 2-year installation on a Raspberry Pi microSD card, this rewrites hundreds of thousands of rows every single day and accelerates flash wear.
  4. **Inline DB flush stalls the 2s poller (`poller.rs:416-439`):** The poller loop awaits batch SQLite flushes inline, and the `pending_flush.len() >= 30` check overrides user-configured `storage_flush_interval_s > 60`.
- **Fix:**
  - Split `Storage` into a dedicated single writer thread (bounded `mpsc` queue) + a small read-only connection pool (`r2d2` or 2–4 read `Connection`s with `SQLITE_OPEN_READ_ONLY`, `busy_timeout = 5000`, `journal_size_limit = 16MB`).
  - Add a `granularity` column (or `ts BETWEEN ?last_compacted AND ?cutoff` watermark in `kv_store`) so retention only downsamples the newly aged 24-hour window, never re-rewriting older 5-min data. Replace weekly blocking `VACUUM` with `PRAGMA auto_vacuum = INCREMENTAL` + `PRAGMA incremental_vacuum(200)`.
  - Decouple telemetry persistence from the 2s poll loop via a bounded async channel so SD-card hiccups never trip live dashboard staleness.

### 2.3 Daemon Hot-Path CPU, Memory & Process Churn
- **43,200 `fork+exec`s/day (`edge/crates/opensolar-sys/src/system.rs:123-126` via `poller.rs:371`):** Spawns `Command::new("stat")` every 2 seconds just to check free disk space! **Fix:** Call `libc::statvfs` directly and cache system metrics for 15–30 seconds.
- **Redundant Cloning & Serialization (`poller.rs:34, 312, 392-400`, `handlers/ws.rs:83-130`):**
  - `SiteSnapshot` is deep-cloned 3× per tick plus once per WebSocket subscriber (`serve_view`), and JSON-serialized separately for every WS client instead of serializing once into a shared `Arc<str>` (or `Bytes`) per role/view.
  - `live_ring` stores 1,800 full `SiteSnapshot` structs (~10–25 MB RAM) even though consumers only read `HistoryPoint` (88 bytes × 1,800 = **158 KB** — a ~100× reduction).
  - `AppConfig` is deep-cloned on every 2s and 5s supervisor tick instead of reading lock-free `Arc<AppConfig>` via `arc-swap`.
- **9× RAM Amplification in Backup & 256 MiB RAM Buffering in OTA:**
  - `opensolar-offgrid/src/backup.rs:340-371, 466-491`: encodes the entire SQLite DB as base64 inside a JSON payload, then base64-encodes the encrypted envelope again in RAM (~9× DB size: a 50 MB DB allocates ~450 MB RAM, triggering OOM-killer on Pi Zero 2 W / 512 MB devices). Stream binary tar/zstd chunks through AEAD instead.
  - `opensolar-sys/src/ota.rs:388-400, 487-498, 703, 976-982`: buffers up-to-256 MiB tarballs and extracted files in memory; `fetch_ota_manifest` reads full body before checking size; `resolve_ota_root` (`ota.rs:250-266`) creates/deletes `.writable_check` on SD card on every read; `ota-state.json` uses non-atomic `std::fs::write` (risk of corruption on power loss).
  - `ecosystem.rs:479` & `offgrid.rs:797` read full firmware/backup files into `Vec<u8>` instead of streaming via `ReaderStream`.
- **11 Per-Call `reqwest::Client` Constructions:** `auth.rs`, `forecast.rs`, `ota.rs`, `ev_chargers.rs`, `smart_meters.rs`, and `spot_tariffs.rs` instantiate fresh `reqwest::Client` instances (rebuilding rustls roots and throwing away TLS session/connection pools) even though `state.http_client` already exists (and is used only once).
- **No Graceful `SIGTERM` Shutdown (`main.rs`, `poller.rs`):** 10 detached `tokio::spawn` background tasks are never joined or cancelled on `SIGTERM` — risking unflushed telemetry batches, uncheckpointed WAL, and skipped hardware watchdog magic-close (`'V'`). Also `EnergyIntegrator` never refreshes `tz_offset_hours` after config changes.

### 2.4 Modbus HAL Reconnect Storms & N+1 Settings Reads
- **Where:** `edge/crates/opensolar-hal/src/modbus.rs:223, 375-397, 441-464`, `opensolar-drivers/src/write_pipeline.rs:81-168`, `yaml_driver.rs:11-34`, `detection.rs:371-506`, `handlers/config.rs:178`
- **Bottlenecks:**
  1. **Healthy TCP/serial sockets dropped on valid Modbus exceptions:** `read_rtu_frame()` (`modbus.rs:223`) returns `Err` for valid Modbus exception responses (e.g., `IllegalDataAddress`). The persistent transport helpers (`375-397, 441-464`) treat every `Err` as a dead link, close the healthy socket/port, reconnect, and replay the exact same doomed request. Timeouts also double-retry immediately with zero exponential backoff or circuit breaker, and wrong-unit-ID frames skip `tcflush`.
  2. **N+1 settings reads:** `WritePipeline::read_device_settings` (`write_pipeline.rs:81-168`) issues one individual Modbus transaction per setting instead of coalescing reads across declared `settings_blocks`.
  3. **Coarse bus lock & fragile offline marking:** `yaml_driver.rs:11-34` holds `BusArbitrator` across all read blocks plus CPU decoding, and marks the entire inverter `Offline` if a single optional block fails. Meanwhile `handlers/config.rs:178` (`post_modbus_scan`) bypasses `BusArbitrator` altogether, risking RS-485 bus collisions.
  4. **Slow auto-detection (`detection.rs:371-506`):** Clones all 39 profiles per target host and burns 25–37.5 seconds per unreachable IP instead of short-circuiting immediately on TCP `ECONNREFUSED` / connect timeout.
  5. **MQTT publish fanout (`opensolar-mqtt/src/lib.rs`):** Publishes 80+ individual topics sequentially every 2 seconds without change deduplication.

### 2.5 Web PWA Performance on Pi Chromium Kiosk
- **Monolithic JS Bundle (`web/src/App.svelte:3-32`):** All 20+ views (Settings, Profile Studio, Automation Builder, Setup Wizard, Ecosystem, Off-Grid, uPlot charts, QR scanner) are eagerly imported into the root chunk instead of lazy `import()` per tab/route.
- **Excessive Svelte 5 Deep Proxy Allocation:** `snap` and the 2,016-point `historyPoints` array use deep `$state(...)` proxies instead of `$state.raw(...)`. Updating `snap` every 2 seconds allocates thousands of nested Proxy objects (~1.3M Proxy allocations/day on a 24/7 kiosk).
- **Triple Chart Construction on Mount (`web/src/lib/components/UplotChart.svelte:171-200`):** Tracking `lastThemeId` in `$state` causes the effect to build the uPlot canvas twice and run `setData` a third time on every mount.
- **Request Storms & Wasted Background Polling:**
  - Opening Settings triggers **13 concurrent HTTP requests** (`App.goView` fires 7 fetches + `Settings.svelte` dual `onMount` fires 6 more).
  - `App.svelte:482-506` starts WebSocket streams, history fetches, aux polls, and a 1 Hz clock even when on `/setup`, `/wizard`, `/tailnet`, or `?kiosk=1`.
  - `KioskFlow.svelte:150-154` polls 1-hour history + totals every 5 seconds even while logged out.
  - `TitleBarVoice` polls every 20 seconds even when hidden on mobile viewports.
- **GPU Repaints & Resource Leaks:** Continuous 60 fps `box-shadow` animation (`livePulse`) and `height` CSS transitions across 160 `CellChart` bars force full layout/paint passes on Pi software/VC4 GPUs; `SoundToggle.svelte:12` leaks its store subscription; `QrScanner.svelte:40-88` can leak active MediaStream camera tracks on early unmount.
- **Draft-Clobber UX Bug:** `Settings.svelte:569-583` and `EcosystemAndSystem.svelte:94-104` overwrite unsaved user form drafts whenever background polls refresh config.

### 2.6 `pi-native-egui` Render-Thread Blocking & CPU Spin
- **Where:** `pi-native-egui/src/views.rs:128-130, 651, 659, 793, 938-943, 1010-1027`, `pi-native-egui/src/main.rs:389-391, 429, 460, 490`, `pi-native-egui/src/api.rs:166-184`, `pi-native-egui/src/layout_render/lists.rs:581-586`
- **Bottlenecks:**
  1. **Synchronous HTTP inside `egui` render frames:** `views.rs:651, 659, 793` invoke blocking `ureq` calls (`sys_status`, `profiles`, `ev_status`) directly during UI painting; `main.rs:429, 460, 490` block the UI thread for up to 24 seconds. `api.rs:166-184` calls top-level `ureq::get/post` instead of a persistent `ureq::Agent` (zero HTTP keep-alive pooling).
  2. **100% CPU busy-spin during voice capture:** `views.rs:938-943` calls `ctx.request_repaint()` unconditionally on every frame while recording — pegging a Pi CPU core at 60+ fps right when `arecord` and Whisper STT need CPU most.
  3. **Continuous 10 Hz repaint of static screens:** `main.rs:389-391` schedules `request_repaint_after(100ms)` whenever `layout_active` is true (which is always true), preventing the Pi display loop from ever idling.
  4. **Audio playback race & zombie leak:** `views.rs:1010-1027` spawns `aplay` detached (never reaped → zombie process) and immediately calls `remove_dir_all` on the temp WAV directory before `aplay` finishes reading it.
  5. **Orphaned child processes on Quit:** `views.rs:128-130` calls `std::process::exit(0)` directly, bypassing `Drop` handlers and leaving spawned daemon/simulator processes running.
  6. **Per-frame allocations & geometry bug:** Every frame clones 90-field `Widget` structs, deep `serde_json::Value` trees, and fresh trigonometric `Vec`s in `rr_path()`. In `layout_render/lists.rs:581-586`, area-chart fills use a convex triangle-fan, corrupting non-convex time-series polygons (use vertical trapezoid strips instead).

### 2.7 ESP32 Firmware (`firmware/esp32/`) Performance & Memory Traps
- **Synchronous Modbus blocks GT911 touch for 500 ms:** Both `firmware/esp32/esp32-s3/crowpanel` and `firmware/esp32/esp32-p4/agc` poll Modbus TCP/RTU synchronously on the UI/input loop, causing noticeable touch freezes when an inverter is slow or offline. Move polling to a dedicated FreeRTOS task publishing snapshots via an atomic double-buffer or `Arc<Mutex<Telemetry>>`.
- **ESP32-S3 RGB LCD tearing & PSRAM waste:** `crowpanel` sets `bounce_buffer_size_px = 0` (exposing LCD DMA directly to PSRAM bus contention during Wi-Fi/SPI flash bursts) while allocating a triple 800×480×2 framebuffer (**2.3 MB PSRAM**). Enable an SRAM bounce buffer (e.g., 10–20 scanlines) and evaluate double-buffering.
- **ESP32-S3 flash & RAM pressure (slot 87.5% full):** Keeps a 16 KB idle OTA thread stack alive permanently and bundles pure-Rust `rsa` even though ESP-IDF's hardware-accelerated `mbedTLS` is already linked in flash.
- **ESP32-P4 Slint 192 KB internal SRAM main stack:** `firmware/esp32/esp32-p4/slint` allocates a massive 192 KB stack out of precious internal SRAM; profile actual high-water mark (`uxTaskGetStackHighWaterMark`) and trim to 32–48 KB.
- **Hardcoded touch calibration bug:** `firmware/esp32/esp32-p4/agc/src/main.rs:406` hardcodes 1280×800 GT911 touch scaling even when compiled for 800×480 panels.

### 2.8 Xanbus Capture I/O & Workspace Release Profile
- **Unbuffered per-frame `File` writes (`xanbus-scanner/src/main.rs:133`):** Every captured CAN frame triggers an unbuffered `write()` syscall; wrap in `BufWriter` (flush on newline/interval). Also `analysis::diff` is $O(E \times N)$ where indexing by `(pgn, source)` gives $O(E + N)$.
- **Workspace `[profile.release]` uses `opt-level = "z"` (`Cargo.toml:70`):** Optimizing the entire Linux server workspace for minimal binary size slows down bundled C SQLite, Argon2id, ML-DSA/Ed25519 crypto, and voice DSP on ARM64 Raspberry Pi. Use `opt-level = 3` (or `2`) with `lto = "thin"` for Linux Edge binaries; reserve `opt-level = "z"` strictly for flash-constrained ESP32 firmware targets.

---

## 3. Modularity, Architecture & Code Structure Deep Dive

### 3.1 Monolith Inventory & Exact Decomposition Blueprints

Eleven files account for over **25,000 LOC** (~20% of the entire repository) and bundle unrelated domains into single compilation units:

| File | LOC | Current Coupling / Smell | Recommended Decomposition |
|---|---:|---|---|
| `edge/crates/opensolar-api/src/auth.rs` | 4,890 | 14 responsibilities in one file; 24-field / 13-lock `EdgeAuthManager` god-struct | Split into `src/auth/{mod,crypto,rate_limit,network,sessions,passwords,devices,totp,tailnet,google,middleware,cors}.rs` + `src/auth/handlers/{login,devices,totp,tailnet,google,setup}.rs`. Separate auth domain state into cohesive sub-structs (`SessionStore`, `DeviceRegistry`, `LoginThrottle`, `OAuthPending`). |
| `pi-native/src/main.rs` | 3,639 | Legacy Slint app, unshipped, duplicates `pi-native-egui` (`settings.rs` 908 LOC 100% identical) | Retire/archive `pi-native/` (or extract shared `opensolar-pi-client` crate for `api.rs`, `settings.rs`, `sound.rs` if Slint is still planned). |
| `edge/crates/opensolar-api/src/tests.rs` | 3,097 | Single monolithic integration test file | Split into `tests/` integration modules by domain (`auth.rs`, `ws.rs`, `config.rs`, `offgrid.rs`, `ota.rs`, `writes.rs`). |
| `web/src/lib/components/Settings.svelte` | 3,044 | 8 full settings sections + custom controls + API orchestration in one component | Extract `settings/SettingsShell.svelte`, shared form primitives (`FieldRow`, `SecretInput`, `SaveBar`), and 8 lazy-loaded group components (`Devices`, `Security`, `Remote`, `Network`, `Mqtt`, `Automation`, `OffGrid`, `System`). |
| `pi-native-egui/src/layout.rs` | 2,158 | Schema, validation, data binding, palette, and embedded JSON in one file; stringly-typed 90-field `Widget` | Split into `layout/{schema,validate,binding,palette,embed}.rs`; replace 90-field flat `Widget` with a tagged `WidgetKind` enum; pre-compile data-binding paths at load time instead of parsing JSON paths per frame. |
| `web/src/app.css` | 2,089 | Single global stylesheet with missing utility classes and duplicated theme overrides | Split into `styles/{tokens,base,primitives,shell,themes}.css` + component-scoped `<style>` blocks. |
| `edge/crates/opensolar-core/src/config.rs` | 2,053 | 78 boilerplate `default_*` functions; `SpotTariffPluginConfig` serde-default vs `Default::default()` drift | Split into `config/{mod,network,energy,appliance,offgrid,validate}.rs`; use container-level `#[serde(default)]` backed by `Default` impls to delete ~500 LOC of boilerplate and eliminate serde/Default drift. |
| `web/src/App.svelte` | 1,801 | Root shell, auth panel, WS lifecycle, 20+ eager imports, overview + alerts inline | Extract Svelte 5 rune stores (`stores/{auth,telemetry,config,ui}.svelte.ts`), `AppShell.svelte`, `AuthPanel.svelte`, `OverviewView.svelte`, `AlertsView.svelte`, and lazy `import()` route loaders. |
| `edge/crates/opensolar-sys/src/ota.rs` | 1,528 | Manifest fetch, Ed25519/ML-DSA verify, archive extract, A/B slot swap, rollback, watchdog | Split into `ota/{mod,manifest,verify,archive,slots,watchdog}.rs`. |
| `web/src/lib/components/SetupWizard.svelte` | 1,375 | Multi-step onboarding + Wi-Fi + Tailscale + device scan + validation | Extract one component per wizard step + shared state machine in `wizard/state.svelte.ts`. |
| `edge/crates/opensolar-hal/src/modbus.rs` | 1,357 | Framing, CRC, TCP pool, serial pool, retries, register codec | Split into `modbus/{mod,frame,pool,tcp,serial,codec}.rs`. |
| `edge/crates/opensolar-storage/src/lib.rs` | 1,296 | Schema/migrations, telemetry CRUD, retention, KV, alerts, audit log, backups | Split into `storage/{mod,schema,telemetry,retention,audit,kv,backup}.rs` with separated writer actor + read pool. |
| `web/src/lib/api.ts` & `types.ts` | 1,284 / 1,232 | All endpoints & DTOs in two flat files | Split by domain (`api/{client,auth,telemetry,config,offgrid,ecosystem}.ts` & matching `types/`). Consider generating TS DTOs via `ts-rs` or `specta` to prevent drift like `shed_below_soc_pct`. |
| `edge/crates/opensolar-api/src/offgrid.rs` | 1,211 | Mixes Off-Grid safety/AGS/BMS/loads with Profile Studio YAML editing | Move Profile Studio routes out to `handlers/profiles.rs`; keep `offgrid.rs` strictly for autonomy/BMS/AGS/loads/backup. |
| `edge/crates/opensolar-api/src/ecosystem.rs` | 897 | Mixes 4 unrelated domains (Wi-Fi, OTA, EV/tariffs, hardware diagnostics) | Split into `handlers/{wifi,ota,integrations,diagnostics}.rs`. |
| `edge/crates/opensolar-api/src/poller.rs` | 782 | Contains 27-field `SharedState` god-struct alongside polling, retention, and alert loops | Move `SharedState` to `src/state.rs` decomposed into sub-states (`TelemetryState`, `AuthState`, `HardwareState`, `IntegrationsState`) wired with Axum `FromRef`. |

### 3.2 Cross-Cutting Architectural Layer Violations & Dead Code
1. **System subprocesses inside `opensolar-core`:** `edge/crates/opensolar-core/src/providers.rs` (857 LOC) spawns `tailscale` and OS network commands inside the pure domain/types crate. Move `providers.rs` to `opensolar-sys` (leaving only pure config/status DTOs in `opensolar-core`).
2. **Unwired & Broken `mobile/src/` (2,342 LOC):** `mobile/capacitor.config.ts` points `webDir` to `../web/build`, so nothing under `mobile/src/` is bundled or shipped. Its onboarding client has 5 breaking contract mismatches against the live Edge API (`phone_device_id`/`phone_public_key` field names, `https://` on `:18081` which breaks its own `wizard-tailscale.test.ts:96,122`, missing auth headers, non-hex BLE UUIDs `'0000os01-...'`, `cleartext: false`, and 60 fps `jsQR` canvas reallocation). **Decision needed:** Either wire `mobile/src` cleanly as thin native plugins invoked by `web/` (fixing the 5 contracts), or delete the dead TypeScript code and keep `mobile/` purely as a Capacitor shell around `web/build`.
3. **Unreachable Fallback Views vs Missing Flows in `pi-native-egui`:** ~4,000+ LOC of hand-coded fallback views remain in `pi-native-egui/src/views.rs` and `settings.rs` that cannot execute when JSON layout mode is active — yet critical flows (Sign-in, TOTP, Mockup toggle, Add Device) exist only in the unreachable code and are missing from the active layout UI. Consolidate onto one rendering path.
4. **Massive Duplication Across ESP32 Firmware (~9,000 LOC):** `firmware/esp32/esp32-p4/agc`, `esp32-s3/crowpanel`, and `esp32-p4/slint` copy-paste identical `theme.rs` (100% identical), 33/35 functions between `crow_screens.rs` and `screens.rs`, and 24/33 functions in `network.rs` + on-screen keyboard code. Extract shared `firmware/esp32/common-ui` and `firmware/esp32/common-net` crates (matching the exemplary pattern already established by `firmware/esp32/profiles`).

### 3.3 Dependency, Build, CI & Documentation Hygiene
1. **Unused dependencies & feature bloat:**
   - Workspace `Cargo.toml:61` enables `tokio = { version = "1.42", features = ["full"] }` globally instead of minimal features per crate.
   - 13 unused dependencies across crate manifests — including 4 flagged directly by `cargo clippy` (`opensolar-core`: `serde_yaml`, `thiserror`, `uuid`; `opensolar-hal`: `async-trait`).
   - Dual AEAD crates (`aes-gcm` + `chacha20poly1305`) — standardize on one AEAD (keep `chacha20poly1305` for v2 backups/envelopes and drop duplicate AEAD unless required for legacy migration).
   - Dual TLS & RustCrypto dependency trees (`rustls` 0.22 + 0.23, `digest` 0.10 + 0.11, `rand_core` 0.6 + 0.10, `signature` 2.2 + 3.0, `nix` 0.26 + 0.31) inflating ARM64 compile times and binary size.
   - `serde_yaml` is archived/unmaintained upstream — migrate to `serde_yaml_ng` or `serde_yml`.
2. **CI Coverage Gaps (`.github/workflows/ci-and-release.yml`):**
   - Does **not** run `cargo clippy --workspace --all-targets -- -D warnings` or `cargo fmt --check`.
   - Does **not** run `svelte-check`, `node web/tests/run-tests.mjs`, `mobile` tests, `pi-native-egui` build/check, `xanbus-scanner` / `xanbus-emu` tests, `firmware/esp32/common` host tests, or `node layouts/generate-chrome.mjs --check`.
   - Swallows `cargo audit` and `npm audit` failures with `|| true`.
   - `opensolarpi-voice` and `opensolarpi-mcp-server` binaries are only compiled on ARM64 release tags, not on PRs.
3. **Version, Script & Doc Drift:**
   - Package versions have drifted: `Cargo.toml` & `web/package.json` are `0.1.4`, while `pi-native-egui/Cargo.toml`, `pi-native/Cargo.toml`, and `mobile/package.json` are still `0.1.2`.
   - Hardcoded developer machine paths (`/home/hatch/tmp-build/lavapipe/...`) in `tools/egui-shots-all.sh:7,9` and `tools/egui-live-shot.sh:8,10`.
   - `docs/source-map.md` is 107 commits behind `main` and no longer reflects the current module layout.
   - Zero unit tests in `opensolar-alerts`, `opensolar-sim`, and `oscli`.

---

## 4. Prioritized Remediation Roadmap

Each phase is scoped into clean, reviewable PR groups with concrete verification gates.

### Phase 0 — Stop the Bleeding (P0 Correctness, Security & Deadlocks)
- **PR 0.1 — Edge Concurrency & Security Hotfixes:**
  - Fix `TailscaleLoginManager::start()` deadlock and `cancel()` child-kill handle (`providers.rs`).
  - Fix `verify_device_token()` `try_read()` contention & `note_device_token_use()` write-lock (`auth.rs`).
  - Unify `OPENSOLAR_DISABLE_AUTH` check between `main.rs` and `auth.rs`.
  - Fix `DeviceProfile::content_hash()` determinism with `BTreeMap` (`profile.rs`).
  - Bound `google_pending`, `AuthRateLimiter::buckets`, `detection_scans`, `tailnet_whois_cache`, `wyoming.rs` allocations, and WAV bounds checks.
  - Fix `mcp.rs` argv token leak, `passwords.rs`/`wifi.rs` `0600` creation race, `local_alerts.rs` / `shunt_parallel.rs` honest status, `mcp-server` `age_seconds`, and `oscli` `--arch`.
- **PR 0.2 — MQTT Reliability & Xanbus SLCAN Fix:**
  - Handle `RecvError::Lagged` and fix `ConnAck` channel deadlock + graceful reload cancellation in `opensolar-mqtt`.
  - Switch `xanbus-scanner/src/slcan.rs` from `read_line` to `read_until(b'\r')` + `BufWriter` log output.
- **PR 0.3 — Web Claim-Code, Type/Runtime Bugs & CSP:**
  - Fix `onboarding.ts` regex to accept `'L'`; add `svelte-check` and fix the 5 TS/runtime bugs (`App.svelte:1428`, `OffGridAutonomy.svelte`, `SetupWizard.svelte`, `AutomationBuilder.svelte`, `themes/index.ts`), `index.html` `media-src`, and missing `.badge` / layout classes in `app.css`.

### Phase 1 — Raspberry Pi Performance & SD-Card Endurance (P1)
- **PR 1.1 — SQLite Architecture & Incremental Retention:**
  - Split `opensolar-storage` into dedicated writer task + read-only WAL connection pool; add `busy_timeout`, `journal_size_limit`, `prepare_cached`, and `write_audit_log` index; remove `.lock().unwrap()` poison panics.
  - Rewrite `run_telemetry_retention()` with a compacted watermark + `incremental_vacuum` so historical 5-min data is never rewritten daily.
  - Decouple telemetry persistence from the 2s `poller.rs` hot loop.
- **PR 1.2 — Async Worker Offloading & Daemon Hot-Path Cleanup:**
  - Move Argon2id (semaphore-bounded), all ~25 synchronous `Storage` calls, `homestead.rs` 1-Wire reads, `ags.rs`/`load_manager.rs` GPIO, `vedirect.rs` persistent reader, `voice.rs` `/proc` scan, and `ota`/`nmcli`/`tailscale` calls off Tokio workers (`spawn_blocking` / async drivers).
  - Release `offgrid_local_alerts` lock before Meshtastic HTTP I/O.
  - Replace 2s `Command::new("stat")` with cached `libc::statvfs`; store `HistoryPoint` (158 KB) in `live_ring`; serialize WS snapshots once into `Arc<str>`; switch `AppConfig` reads to `ArcSwap`; share `state.http_client` across all 11 callers; wire graceful `SIGTERM` shutdown.
  - Stream encrypted backups & OTA archives instead of multi-hundred-MB RAM buffering; use atomic write-rename for `ota-state.json`.
  - Switch Linux workspace `[profile.release]` from `opt-level = "z"` to `opt-level = 3`, `lto = "thin"`.
- **PR 1.3 — Modbus HAL & Auto-Detection Efficiency:**
  - Distinguish Modbus exception responses from transport errors (stop dropping healthy sockets); add backoff/circuit-breaker; fix `tcflush` on unit mismatch; coalesce `read_device_settings` across `settings_blocks`; run `post_modbus_scan` through `BusArbitrator`; short-circuit dead hosts in `detection.rs`.
- **PR 1.4 — Web Kiosk & `pi-native-egui` Responsiveness:**
  - Web: lazy-load views (`import()`), use `$state.raw` for `snap` & `historyPoints`, fix `UplotChart` double-init, deduplicate Settings fetch storm, pause background polls on setup/kiosk/logged-out routes, fix `livePulse`/160-bar transitions, fix `SoundToggle`/`QrScanner` leaks, protect unsaved form drafts.
  - `pi-native-egui`: move all `ureq` calls onto a background worker with pooled `ureq::Agent`; eliminate 60+ Hz voice busy-spin and constant 10 Hz static repaints; reap `aplay` before deleting temp WAV; clean child-process shutdown on Quit; fix non-convex area-chart triangulation.

### Phase 2 — Modularity Refactoring & Dead-Code Cleanup (P2)
- **PR 2.1 — Edge Crate Decomposition:**
  - Split `auth.rs` (4,890 LOC), `config.rs` (2,053 LOC), `poller.rs` (`SharedState` → `state.rs` + `FromRef`), `ota.rs`, `modbus.rs`, `storage/lib.rs`, `offgrid.rs` (extract Profile Studio), `ecosystem.rs`, and `tests.rs`.
  - Move `providers.rs` from `opensolar-core` to `opensolar-sys`.
- **PR 2.2 — Frontend & Touchscreen Cleanup:**
  - Split `Settings.svelte` (3,044 LOC), `App.svelte` (1,801 LOC), `SetupWizard.svelte` (1,375 LOC), `app.css` (2,089 LOC), `api.ts`, and `types.ts`.
  - Decide & execute fate of `pi-native/` (5,134 LOC legacy duplicate) and `mobile/src/` (2,342 LOC unwired/broken code); decompose `pi-native-egui/src/layout.rs` (2,158 LOC) and reconcile fallback views with layout screens.
- **PR 2.3 — ESP32 Shared UI & Hardware Performance:**
  - Extract `firmware/esp32/common-ui` and `common-net` (~9,000 LOC deduplication).
  - Decouple Modbus polling from GT911 touch loop; enable S3 RGB bounce buffer; fix P4 `agc` 800×480 touch coordinates; trim P4 Slint 192 KB main stack; replace pure-Rust `rsa` with ESP-IDF `mbedTLS` on S3.

### Phase 3 — CI Hardening, Dependency Consolidation & Docs (P3)
- **PR 3.1 — CI Quality Gates & Dependencies:**
  - Enforce `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `svelte-check`, `web/tests`, `layouts/generate-chrome.mjs --check`, `xanbus-*`, `pi-native-egui`, and `firmware/esp32/common` host tests in `.github/workflows/ci-and-release.yml`; remove `|| true` on security audits; compile `voice` & `mcp-server` on PRs.
  - Prune 13 unused dependencies, narrow `tokio` features, unify TLS/AEAD stacks, migrate off deprecated `serde_yaml`, align package versions (`0.1.4`), add unit tests for `opensolar-alerts`/`opensolar-sim`/`oscli`, fix hardcoded paths in `tools/egui-*.sh`, and regenerate `docs/source-map.md`.

---

### Measurable Exit Criteria
- **Zero** blocking SQLite, Argon2id, sysfs, or subprocess calls on Tokio async workers.
- **Zero** `cargo clippy --workspace --all-targets -- -D warnings` warnings and **zero** `svelte-check` errors in CI.
- **No source file > 800 LOC** outside generated code or test fixtures.
- **Pi 4 idle CPU < 5%** (daemon + touchscreen/kiosk) and **daily SD-card retention writes O(1 day)** instead of O(all history).
- **100% honest hardware status reporting** (zero fabricated `delivered_live: true` or simulated shunt/sensor online flags).
