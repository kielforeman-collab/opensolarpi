# OpenSolarPi Audit Remediation Verification Report

- **Verified Commit:** `8734b12` (`main`, 2026-12-28, Merge PR #166 `fix/esp-libc-flock-pin`)
- **Remediation Range Audited:** `c325c67..8734b12` — **15 PRs (`#152`–`#166`)**, **402 files changed**, **+59,468 / -45,857 lines**
- **Reference Baseline:** `docs/audit-architecture-performance-2026-12-26.md` (`c5dd4c9`) & `docs/audit-remediation-plan-2026-12-26.md` (`b19da8a`)
- **Method:** Read-only code inspection across every changed subsystem, live local test/lint/clippy/fmt execution, GitHub Actions CI log analysis, and live `gdb` backtrace diagnosis on the reproduced `opensolar-sys` test hang. No production code was modified during this verification.

---

## Executive Summary

The 15-PR remediation sweep landed the vast majority of the architectural, security, and performance overhaul cleanly:

- **Modularity target achieved across active daemon/web/egui code:** Every source file in `edge/crates/`, `web/src/`, and `pi-native-egui/` is now **≤ 792 LOC** (largest files: `opensolar-mqtt/src/lib.rs` 792 LOC, `web/src/lib/components/settings/SecurityGroup.svelte` 790 LOC, `pi-native-egui/src/main.rs` 752 LOC).
- **Edge daemon performance & safety wins verified:** Zero synchronous SQLite calls remain on Tokio request/loop workers; zero per-call `reqwest::Client::new()` instantiations remain in the daemon; SQLite runs on a dedicated writer actor + 4-connection WAL read pool + watermarked incremental retention; backups stream via v3 64 KiB chunked ChaCha20-Poly1305 AEAD + HMAC-SHA256; MQTT handles `RecvError::Lagged`, offloads `ConnAck` discovery, owns all subtasks in one `JoinSet`, and deduplicates topic fanout; `libc::statvfs`, `HistoryPoint` ring buffer, serialize-once WebSocket frames, `ConfigCell`, graceful `SIGTERM` shutdown + WAL checkpoint + watchdog magic-close, and `[profile.release]` `opt-level = 3` are all in place.
- **Dependencies & CI gates tightened:** `rustls 0.22` eliminated (unified on `rustls 0.23.49`), `serde_yaml` 100% replaced by `serde_yaml_ng`, `tokio` narrowed from `"full"` to per-crate minimal features, zero `|| true` left on security audits, and CI run `52221857250` passed all 32 jobs in 2m47s.

**However, this double-check uncovered 5 critical regressions / live bugs that must be fixed before shipping**—including the exact root cause (reproduced locally and proven with `gdb`) of the intermittent 10-minute `opensolar-sys` CI hangs seen on PRs `#165` and `#166`, a Modbus circuit-breaker regression that breaks live auto-detection for RTU-over-TCP and 19200/115200-baud RS485 devices, and 3 Web PWA reactivity/fetching regressions in `App.svelte` and `Settings.svelte` that slipped past string-matching perf tests.

---

## 1. Empirical Test, Lint & CI Verification Baseline

### 1.1 Local & CI Command Results (`8734b12`)

| Check | Result | Details |
|---|---|---|
| `cargo fmt --all -- --check` + standalone crates (`xanbus-*`, `pi-native-egui`) | **PASS** | Zero formatting diffs |
| `cargo clippy --workspace --locked --all-targets -- -D warnings` | **PASS** | **0 warnings** across all 15 workspace crates (down from 27+) |
| Standalone `clippy -D warnings` (`xanbus-scanner`, `xanbus-emu`, `firmware/esp32/{common-ui,common-net,common/model,profiles}`) | **PASS** | **0 warnings** |
| Local `cargo test --workspace --locked` (14 of 15 crates tested) | **13 PASS / 1 HANG** | Passed: `opensolar-alerts` (4), `opensolar-api` (81), `opensolar-automation` (2), `opensolar-core` (30), `opensolar-drivers` (20), `opensolar-hal` (28), `opensolar-mcp-server` (10), `opensolar-mqtt` (5), `opensolar-offgrid` (31), `opensolar-plugins` (3), `opensolar-sim` (6), `opensolar-storage` (8), `opensolar-voice` (67). **Hung in `opensolar-sys`** on `providers::tests::cancel_kills_login_child` (see §2.1). `oscli` passed in CI run `52221857250` (14s). |
| `xanbus-scanner` & `xanbus-emu` (`cargo test --locked`) | **PASS** | `xanbus-emu`: 6 passed; `xanbus-scanner`: all passed |
| `pi-native-egui` (`cargo test --locked`) | **PASS** | **52 passed, 0 failed** (37 dead-code warnings remain on unused fallback/helper items) |
| `firmware/esp32` host tests (`crowpanel` + `crowpanel-480x320`) | **PASS** | **26 passed** each (3 manifest unused-dep warnings on host build for `anyhow`, `log`, `open-solar-esp32-common-net`) |
| `node layouts/generate-chrome.mjs --check` | **PASS** | All 20 egui JSON screens match `layouts/shared-chrome.json` |
| Web PWA & Mobile (`svelte-check`, tests, build, mobile typecheck/tests) | **PASS in CI** | Local `web/node_modules` is pre-TS 7.1 (`--ignoreConfig` unsupported); CI run `52221857250` passed `Svelte 5 PWA (check, tests, chrome, build)` in 15s and `Mobile` in 8s |
| GitHub Actions CI history | **FLAKY HANG** | Run `52221857250` (`main` PR #166 push): **32/32 jobs PASS**. Runs `52218942632` (PR #166) and `52205712433` (`main` PR #165 push): **FAILED (`exit code 124`, 10m timeout)** on `cargo test (opensolar-sys)` with identical `cancel_kills_login_child` hang. |

### 1.2 Dependency Graph Check (`cargo tree --workspace --duplicates --depth 1`)
- `rustls` is cleanly unified on `0.23.49` (`tokio-rustls 0.26.6`, `rustls-webpki 0.103.17`).
- `signature` is unified on `3.0.0`, `sha2` on `0.11.3`, `ed25519-dalek` on `3.0.0`, `argon2` on `0.6.0`, `aes-gcm` / `chacha20poly1305` on `0.11`.
- Remaining duplicates are verified upstream-pinned: `rustls-webpki 0.102.8` (via `rumqttc 0.25.1`—verified directly in `rumqttc-0.25.1/src/tls.rs:42` that it is only an unconstructed error enum variant), `base64 0.22.1` & `sha1 0.10.7` (via `axum 0.8.9`), `tower-http 0.6.11` (via `reqwest 0.13.5`), `nix 0.26.4` & `bitflags 1.3.2` (via `serialport 4.10.1`), `rand 0.9.5` (via `tungstenite 0.29.0`).

---

## 2. Critical Regressions & Live Bugs (P0 — Fix Before Shipping)

### 2.1 `TailscaleLoginManager` 100% CPU Busy-Spin & Timer Starvation (Root Cause of CI Hangs) + `start()`/`cancel()` Orphan Race
- **Where:** `edge/crates/opensolar-sys/src/providers/login.rs:372-432` (busy-spin), `login.rs:234-341, 449-451, 567-577` (orphan race), `login.rs:277-339` & `providers/tests.rs:158-225` (leftover debug `eprintln!`)
- **Root Cause (Proven Live via `gdb`):**
  1. In `run_login_watchdog()`, the `drain` task polls `stdout` and `stderr` in a `tokio::select!` with **no `if out_lines.is_some()` / `if err_lines.is_some()` branch guards**:
     ```rust
     let out_fut = async {
         match out_lines.as_mut() {
             Some(l) => l.next_line().await,
             None => Ok(None), // resolves immediately on EVERY loop iteration!
         }
     };
     ```
     As soon as **either** `stdout` or `stderr` reaches EOF while the other pipe remains open, the closed arm resolves immediately on every iteration, spinning a Tokio worker at **98–100% CPU**.
  2. When reproduced locally on `cargo test --workspace --locked`, `ps -L` and `gdb` on the hung `opensolar_sys` binary (`PID 240054`) captured worker thread `LWP 240090` spinning at **97.9% CPU** inside `opensolar_sys::providers::login::TailscaleLoginManager::run_login_watchdog` at `login.rs:381` / `login.rs:391`, while all other 3 workers (`LWP 240091`, `240092`, `240094`) sat parked in `futex_wait` with **zero threads polling `epoll_wait`**. Because the spinning task starved Tokio's IO/time driver, neither `kill_child_bounded`'s 100 ms sleep nor `tokio::time::timeout(10s, mgr.cancel())` ever advanced—explaining both the 10-minute `exit code 124` timeouts in CI runs `52205712433` and `52218942632` and why prior workarounds (`LOGIN_TEST_SERIAL`, `kill_child_bounded`, `worker_threads = 4`, `net+signal`) did not cure it.
  3. **Production impact:** Whenever real `tailscale up` closes stdout while stderr stays open (or vice versa), a Tokio worker on the Raspberry Pi immediately pins at 100% CPU and starves timers/IO.
  4. **Additional `start()` vs `cancel()` orphan race:** `start()` clears `self.cancelled = false`, drops the `session` lock, then awaits `version_ok` (up to 10 s across two 5 s subprocesses) and `detect_tailscale_status_async()` (up to 5 s). If `cancel()` runs during that window, `cancel()` sets `cancelled = true` and finds `self.child` empty; `start()` never re-checks `self.cancelled` before spawning `tailscale up` (`login.rs:309-314`, without `.kill_on_drop(true)`) and storing it in `self.child`. `run_login_watchdog` immediately sees `cancelled == true` at `:449` and exits via `WaitOutcome::Taken` **without killing `self.child`**, orphaning `tailscale up`.
- **Fix:**
  - Guard both `tokio::select!` arms with `, if out_lines.is_some()` and `, if err_lines.is_some()` (and simplify by removing the `None => Ok(None)` fallbacks).
  - Re-check `self.cancelled.load(Ordering::SeqCst)` immediately before spawning (and under `self.child.lock().await` before storing), killing the child if cancelled in flight.
  - Use `&self.program` consistently in `login.rs:293,583` instead of hardcoding `"tailscale"`, replace `self.session.lock().unwrap()` at `:235` with `unwrap_or_else(|e| e.into_inner())`, use `mgr.status_async().await` in `tests.rs:227`, and remove leftover `#[cfg(test)] eprintln!` checkpoints.

### 2.2 Modbus Circuit Breaker Breaks Auto-Detection (RTU-over-TCP & 19200/115200-Baud RS485) & Collides Across Multi-Drop `unit_id`s
- **Where:** `edge/crates/opensolar-drivers/src/detection/probe.rs:69-71`, `detection/scan.rs:77, 143-146`, `edge/crates/opensolar-hal/src/modbus/transport.rs:233`, `modbus/execute.rs:18, 108`
- **Root Cause:**
  1. `probe_profile_outcome()` maps `is_modbus_circuit_open(&e)` to `ProbeOutcome::Unreachable`. In `detection/scan.rs`, `ProbeOutcome::Unreachable` executes `break 'port` (`:77`) for serial and `break 'host` (`:143-146`) for TCP.
  2. **RTU-over-TCP broken:** `scan.rs` probes `ModbusTcp` before `RtuOverTcp`. Against a live Waveshare RTU-over-TCP bridge, TCP connect succeeds, the first 3 MBAP probes time out → `CIRCUITS["tcp:<host>:<port>"]` reaches `CIRCUIT_FAILURE_THRESHOLD = 3` and opens → probe #4 returns `ModbusCircuitOpen` → `ProbeOutcome::Unreachable` → `break 'host`, **aborting before `RtuOverTcp` is ever attempted**.
  3. **Multi-baud / late-profile RS485 broken:** `DEFAULT_BAUD_RATES = &[9600, 19200, 115200]` probes 9600 first. Against any 19200-baud inverter/BMS (EG4 12000XP/18kPV, Seplos v3, MidNite Classic, Victron), any 115200-baud device (JK BMS, EPEVER, SunSpec), or any 9600-baud device later than index #3 in `ProfileRegistry`'s `BTreeMap`, 3 timeouts open `CIRCUITS["serial:<port>:9600"]` → probe #4 returns `ModbusCircuitOpen` → `break 'port`, **aborting the serial port before trying profiles #4–#39 or 19200/115200 baud**. Same breakage when scanning `unit_ids: [1, 2, 3, 4]` if units 1–3 time out.
  4. **Shared-bus `unit_id` collision:** Circuit keys are `"tcp:{host}:{port}"`, `"rtu_tcp:{host}:{port}"`, and `"serial:{port}:{baud_rate}"` with **no `unit_id`**. On a multi-drop RS485 bus or RTU-over-TCP bridge with healthy Unit 1, offline Unit 2 (≥3 read blocks), and healthy Unit 3, Unit 2's timeouts trip the bus-wide breaker and knock healthy Unit 1 and Unit 3 offline with `ModbusCircuitOpen`.
- **Why tests missed it:** `detection/tests.rs:194-273` only runs `serve_modbus_tcp` (answers every address with `0`) with explicit `tcp_modes: Some(vec![ModbusTcp])`, and `tests.rs:302-360` answers with Modbus exceptions (which reset the circuit).
- **Fix:**
  - Include `unit_id` in circuit keys (`"tcp:{addr}:{unit_id}"`, `"rtu_tcp:{addr}:{unit_id}"`, `"serial:{port}:{baud_rate}:{unit_id}"`).
  - Only map actual connect / port-open failures (`is_modbus_connect_error`) to `ProbeOutcome::Unreachable`, never `ModbusCircuitOpen`—and bypass or isolate the global polling circuit breaker during discovery probes.
  - Add regression tests: (a) Waveshare-style RTU-over-TCP target where MBAP silently times out must still discover the `RtuOverTcp` device; (b) RS485/multi-unit scan with >3 silent timeouts must continue to remaining profiles/bauds/units; (c) offline Unit 2 on shared bus must not trip breaker for Unit 1.

### 2.3 `Settings.svelte` `firstOpen` Race Breaks Initial Data Loading in All 4 Lazy Settings Groups
- **Where:** `web/src/lib/components/Settings.svelte:118-138, 416-490`, `settings/SecurityGroup.svelte:99-105`, `settings/DevicesGroup.svelte:55-60`, `settings/ConnectionsGroup.svelte:46-51`, `settings/SystemGroup.svelte:67-72`
- **Root Cause:**
  - `Settings.svelte:136-138` runs `$effect(() => { groupLoaded.add(group); })` synchronously on the reactive flush when `group` changes—**before** the async `{#await groupPromise(id) then mod}` block resolves and mounts the lazy group component (even for an already-resolved promise, Svelte 5 `{#await}` resolves via microtask after `$effect`).
  - When the lazy group mounts, `firstOpen={firstOpen(id)}` evaluates `!groupLoaded.has(id)` → **`false`**.
  - All 4 lazy-fetching groups gate their initial fetch on `if (!firstOpen || firstOpenStarted) return;`, so on first entry:
    - `SecurityGroup.svelte`: `refreshPairedDevices()` and `refreshGoogleConfig()` **never run** (and `refreshSecurityStatus()` / `refreshRecoveryCodes()` aren't called on initial open either).
    - `DevicesGroup.svelte`: `refreshCustomProfiles()` **never runs**.
    - `ConnectionsGroup.svelte`: `fetchMqttBridge()` **never runs**.
    - `SystemGroup.svelte`: `if (!sysStatus) refreshSysStatus()` **never runs**.
  - Secondary type-safety gap: `groupPromises` is typed `Record<string, Promise<{ default: any }>>` (`Settings.svelte:118`), disabling `svelte-check` prop validation across all 8 groups (masking `onShowView?` optional in `Settings.svelte:50` vs required in `SystemGroup.svelte:51` and `ConnectionsGroup.svelte:38`).
- **Fix:** Mark `groupLoaded.add(id)` inside a callback invoked by the mounted child once its initial fetch fires (or hoist the once-per-group fetch trigger into `Settings.svelte` on group selection). Remove `any` from `groupPromises` so `svelte-check` validates child props.

### 2.4 `let config = $state.raw(...)` Breaks Reactivity in 4 Child Editors
- **Where:** `web/src/App.svelte:165`, `web/src/lib/components/TotalsAndForecast.svelte:138-161`, `TariffEditor.svelte:40,47,58,146`, `PowerManagement.svelte:128-184,326`, `RemotePortal.svelte:185,192`
- **Root Cause:** Phase 1.4 changed `config` in `App.svelte:165` from `$state` to `$state.raw<AppConfig | null>(null)` alongside `snap` and `historyPoints`. While `$state.raw` is ideal for 2-second `snap` and 2,016-point `historyPoints`, `config` is small, rarely replaced, and **mutated in-place by 4 child editors**:
  - `TotalsAndForecast.svelte:138, 152`: changing Forecast Provider to `solcast` mutates raw `config.forecast.provider`, so `{#if config.forecast.provider === 'solcast'}` **never renders** the Solcast API Key and Site Resource ID fields.
  - `TariffEditor.svelte:40, 47, 58, 146`: selecting a Utility Preset, adding a TOU window, or deleting a period mutates raw `config.tariff` with **no table or input UI update**.
  - `PowerManagement.svelte:128, 139-142, 148-184`: toggling Read-Only / Bidirectional Writes mutates raw `config.read_only_mode` without updating card border state, status badges, or `Apply` button disabled state.
  - `RemotePortal.svelte:185, 192`: binds directly to raw `config.remote.mode` / `lan_hint`.
- **Fix:** Restore `let config = $state<AppConfig | null>(null)` in `App.svelte:165` (or give those 4 editors local deep `$state` drafts copied from `config`).

### 2.5 Shared `auxGate` 10-Second TTL Swallows Cross-View Fetches
- **Where:** `web/src/App.svelte:387-435`, `web/src/lib/requestGate.ts:55`, `web/src/lib/components/Settings.svelte:170, 177, 329`
- **Root Cause:** `refreshAuxData(scope)` tailors which endpoints it calls per view (`overview` skips `profiles` and `sys`; `devices` skips `totals` and `alerts`), yet **all scopes share one `auxGate = createRequestGate(10_000)`**.
  - Landing on `Overview` (`App.svelte:608`) skips `profiles` and `sys` and stamps `lastDoneAt`. Clicking `Devices` or `Settings` within 10 seconds calls `refreshAuxData('devices'|'settings')` (`force = false`), which `auxGate` silently drops—leaving `profiles === []` and `sysStatus === null`. Same in reverse from `?view=devices` → `Energy`/`Alerts` (`totals`/`alertEvents` remain `null`).
  - Compounded by `Settings.svelte:170, 177, 329` copying `passwordConfigured`, `totpEnabled`, and `sysStatus` from initial props once (`state_referenced_locally`) without syncing when `App` populates them later.
- **Fix:** Maintain per-resource gates/timestamps (e.g., `totals`, `profiles`, `config`, `offgrid`, `sys`, `alerts` each gated individually at 10 s), and derive or sync `sysStatus`/`edgeAuth` reactively inside `Settings.svelte`.

---

## 3. High & Medium Remaining Bugs / Partial Fixes (P1)

### 3.1 `TCP_POOL` / `SERIAL_POOL` Eviction Never Evicts Idle Connected Sockets
- **Where:** `edge/crates/opensolar-hal/src/modbus/pool.rs:29-36`
- **Bug:**
  ```rust
  map.retain(|_, slot| {
      Arc::strong_count(slot) > 1 || slot.try_lock().map(|g| g.is_some()).unwrap_or(true)
  });
  ```
  An idle slot holding an open socket has `strong_count == 1` and `g.is_some() == true`, so `retain` **never evicts it** (holding file descriptors forever). Once 64 distinct endpoints connect (e.g., network scans or IP edits), `retain` frees zero slots and every subsequent device falls through to line 35 (`Arc::new(AsyncMutex::new(None))`), permanently losing connection pooling until restart.
- **Fix:** Track `last_used: Instant` per slot and evict idle entries (`strong_count == 1`) LRU-first (dropping their open socket cleanly) when reaching `MAX_MODBUS_POOL_ENTRIES`.

### 3.2 `post_detection_confirm` Config Lost-Update / Double-Confirm Race
- **Where:** `edge/crates/opensolar-api/src/detection.rs:461-546`
- **Bug:** Checks for duplicate devices (`:462-474`) and clones `new_cfg = (*state.config.load()).clone()` (`:481`) **before** acquiring `state.config.lock_writes().await` at line 528, then stores `new_cfg` at `:545`. Concurrent confirms or an interleaved `PUT /api/v1/config` / `POST /api/v1/setup/claim` will silently clobber config updates or insert duplicate devices.
- **Fix:** Acquire `let _w = state.config.lock_writes().await;` before line 461 so duplicate check, clone, validation, verification write, config save, and store execute atomically.

### 3.3 `refresh_settings_cache` Omits `profile_content_hash` Check
- **Where:** `edge/crates/opensolar-api/src/poller/settings_cache.rs:49-51` (compare `control.rs:57-60`, `detection.rs:581-586`, `opensolar-storage/src/audit.rs:9-15`)
- **Bug:** Computes `map_verified_by_scan` via `rec.device_id == dev.id && rec.matches_device(dev)`, omitting `rec.profile_content_hash == profile.content_hash()`. After a profile YAML edit changes the hash, `GET /api/v1/settings` falsely reports `writable: true` while `POST /api/v1/settings/write` rejects the write.
- **Fix:** Add `&& rec.profile_content_hash == profile.content_hash()` (or share one helper method on `ProfileVerificationRecord`).

### 3.4 `run_telemetry_retention()` Empty-Gap / Epoch-0 Transaction Storm
- **Where:** `edge/crates/opensolar-storage/src/retention.rs:172-178`
- **Bug:** Steps `start` in fixed `CHUNK_S = 86_400` increments, executing `downsample_chunk` → `store_watermark` + `tx.commit()` for every single day, even empty gaps. On an off-grid Pi booted without RTC/NTP, two dense rows near epoch 0 (`ts = 100, 102`) make `load_watermark` return `0`, triggering ~20,500 sequential SQLite transactions to `kv_config` that stall `WriterActor` for minutes. Also at `:180` + `poller/settings_cache.rs:97`, `incremental_vacuum` only runs when `run_vacuum && raw_deleted > 0` (every 7th day), so freelist pages wait another week if day 7 has zero expired raw rows.
- **Fix:** Inside the loop, jump `start` to the bucket of `SELECT MIN(ts) FROM telemetry_points WHERE ts >= ?start AND ts < ?cutoff_bucket` (storing `cutoff_bucket` and exiting immediately when `None`).

### 3.5 `xanbus-scanner` `analysis::diff()` Still `O(E * N)` (+ Minor `slcan.rs` Blocking Nuance)
- **Where:** `xanbus-scanner/src/analysis.rs:134-200`, `xanbus-scanner/src/slcan.rs:144-183`
- **Bug:** `analysis.rs` was not updated (`diff()` still performs two full linear scans over `frames` per `LogEntry::Event` plus linear `novel.iter_mut().find(...)`). Also in `slcan.rs:144-183`, `poll()` checks readability then calls blocking `read_until(b'\r')` on a blocking serial FD (`VMIN=1, VTIME=0`), so a truncated partial frame without `\r` blocks past `timeout`.
- **Fix:** Binary-search (`partition_point`) timestamp slices per event and deduplicate `novel` via a `HashMap<(u32, &[u8]), usize>`.

### 3.6 ESP32-S3 RGB LCD `num_fbs = 2` Wastes 768 KB PSRAM Without VSYNC Swap
- **Where:** `firmware/esp32/esp32-s3/crowpanel/src/display.rs:188-206`, `crowpanel/src/main.rs:367`
- **Bug:** `bounce_buffer_size_px = PANEL_W * 10` (32 KB SRAM) is correctly sized, **but** `display.rs:191-196` keeps `config.num_fbs = 2` (1,536 KB PSRAM) on top of `Fb::new_sized` (768 KB PSRAM = 2.25 MiB total) under the mistaken assumption that `esp_lcd` has no `get-framebuffer` call and swaps on VSYNC when given an external buffer. In ESP-IDF v5.5, `esp_lcd_rgb_panel_get_frame_buffer` **does** exist, and passing an external `fb.buf` to `draw_bitmap` copies directly into the active scanout buffer `fbs[cur_fb_index]` with **no VSYNC flip**—so the second 768 KB driver framebuffer is completely unused.
- **Fix:** Either drop `num_fbs = 1` (saving 768 KB PSRAM immediately) or switch to `esp_lcd_rgb_panel_get_frame_buffer` to draw directly into the driver's back buffer and eliminate the separate 768 KB `Fb` render buffer.

### 3.7 Additional Medium / Low Edge, Voice, Off-Grid & Web Findings
1. **Voice WAV resample OOM panic (`edge/crates/opensolar-voice/src/audio.rs:154-174`):** `decode_wav` only checks `rate == 0`; a WAV with `rate = 1` Hz computes `out_len = samples.len() * 16000` and panics in `Vec::with_capacity(out_len)`. Enforce sane bounds (`rate >= 4000`, `out_len <= MAX_UTTERANCE_SAMPLES`).
2. **`vedirect.rs` public framing bug + leaked shunt reader (`edge/crates/opensolar-hal/src/vedirect.rs:105-106`, `opensolar-offgrid/src/shunt_parallel.rs:160-175`):** `read_vedirect_block_from_stream` still slices `buf[..len]` without stripping pre-`\r\n` bytes (unlike `pump_vedirect_blocks` at `:240-241`), and `shunt_parallel.rs`'s `static READER` never stops reconnecting/logging every 2 s if `cfg.offgrid.shunt.enabled` is later turned off.
3. **Subprocess lifecycle gaps:**
   - `edge/crates/opensolar-api/src/auth/tailnet.rs:7-16`: `tailscale_whois_login` uses `std::process::Command::output()` with no deadline (use `run_command_timeout`).
   - `edge/crates/opensolar-api/src/voice.rs:79-85`: 120 s voice turn subprocess lacks `.kill_on_drop(true)`.
   - `edge/crates/opensolar-offgrid/src/ags/dispatch.rs:29-70` & `main.rs:476-499`: persistent `gpioset` holders live in a `static OnceLock` and are never killed/reaped on `SIGTERM`; also the 50 ms single `try_wait()` check treats slow `gpioset` failures as success until the next pin toggle.
4. **Serial `tcflush` ordering & Modbus half-open race (`edge/crates/opensolar-hal/src/modbus/transport.rs:202-206, 234-236`):** `serial.clear(ClearBuffer::Input)` runs *before* `quiet_delay_ms` sleep instead of *after* it (late tail bytes arriving during quiet delay survive into the next read); `circuit_check` runs before `slot.lock().await`, letting concurrent un-arbitrated callers slip past half-open together.
5. **`is_bootstrap_active_sync()` fails open on lock contention (`edge/crates/opensolar-api/src/auth/manager_impl2.rs:227-237`):** Uses `.try_read().map(|g| g.is_some()).unwrap_or(false)`—a contended `owner_account` write lock (held across `save_kv_batch_async` in `manager_impl1.rs:546-568`) makes bootstrap appear active. Change fallback to `.unwrap_or(true)` to fail closed.
6. **In-memory state mutated before SQLite save succeeds:** `offgrid/commands.rs:27-30`, `ecosystem/plugins.rs:51-58`, `ecosystem/ota_key.rs:104-113`, `handlers/metrics.rs:298-305`, `remote.rs:43-57` publish to `ConfigCell` before `save_config_async` succeeds; `auth/manager_impl2.rs:430-436, 507-526` mutates recovery codes in RAM before `save_kv_async`.
7. **Minor async-worker & polish nits:**
   - `opensolar-sys/src/ota/apply.rs:58-79, 146-185`: sync `load_or_init_meta`, `rename`, `remove_dir_all`, and `fsync`ing `save_meta` run on async worker (extraction itself is properly in `spawn_blocking`); `:147-152` bails on `target_dir.exists()` without cleaning `staging_dir`.
   - `opensolar-api/src/offgrid/status.rs:38-43, 68, 89-97`: `StdMutex` `offgrid_hw_guard` + `Path::exists()` run on async worker.
   - `opensolar-api/src/handlers/ws.rs:153-154, 125, 160`: subscribes to both `ws_tx` and `tx` even when `unfiltered == true`, and clones `frame.to_string()` per subscriber (using Axum 0.8 `Utf8Bytes` avoids the copy).
   - `opensolar-api/src/poller/spawn.rs:138`: `FlushBuffer` queues up to 3,600 full `SiteSnapshot`s (~tens of MB during an SD stall) even though `flush_snapshots` only stores the 10 `HistoryPoint` fields.
   - `opensolar-alerts/src/lib.rs:35, 92`: `gotify_url` blindly appends `?token=` even if `endpoint` already has `?`; Ntfy `.header("Title", title)` fails if `title` contains non-ASCII or CR/LF.
   - `web/src/lib/components/UplotChart.svelte:185-218`: `lastWidth` initializes to `0` (extra initial `setSize`), `$effect` runs one redundant `setData` on non-empty mount, and theme changes while `points.length === 0` skip recreating the chart.
   - `opensolar-sys/src/wifi.rs:41`: still contains non-hex BLE UUID `"0000os01-736f-6c61-7270-696f70656e00"`.

---

## 4. Deliberate Deferrals, Remaining Duplication & CI/Doc Gaps (P2)

These items were deliberately kept/deferred in the remediation plan or left partially complete:

1. **Legacy / unwired surfaces kept in-tree:**
   - **`pi-native/` (Slint, 5,126 LOC):** Untouched functionally (`main.rs` 3,634 LOC; `settings.rs` 908 LOC duplicate of `pi-native-egui/src/settings/`); CI only runs `rustfmt --check` on it.
   - **`mobile/src/` (Capacitor, 2,342 LOC):** Upgraded to Capacitor 9 + TS 7.1 + Vitest 5 and gated in CI, **but still unwired at runtime** (`capacitor.config.ts:6` serves `../web/build`, `tsconfig.json:8` sets `noEmit: true`). Still contains broken claim payload fields (`mobile/src/onboarding/claim.ts:98-146` sends `phone_device_id`/`phone_public_key` and requires `owner_token`, while daemon `setup.rs:243,430` expects `device_public_key`/`device_name` and returns `device_token`) and contradictory `cleartext: false` / `allowMixedContent: false` (`capacitor.config.ts:8-29`).
2. **`pi-native-egui/` remaining blocking clicks & unreachable flows:**
   - Background read fetches, pooled `ureq::Agent`, repaint throttling (100 ms voice / 1 Hz static), `aplay` reaping/cleanup, graceful `Quit`, and trapezoid area-chart fills all landed cleanly.
   - **Still open:** ~22 button-click mutations still run synchronous blocking `ureq` calls (8 s timeout each) on the UI thread (`app_core.rs:370-382, 432, 454, 492`, `main.rs:454`, `first_run/ui.rs:464`, `views/nav.rs:142,185`, `views/controls.rs:57-246`, `views/voice_alerts.rs:292-353`, `settings_view.rs:213-547`). Sign-in/Sign-out, TOTP setup, Mockup toggle, Add Device, Interface Sounds, and Quit remain trapped in unreachable fallback views (`main.rs:474-569`), `app_core.rs:286-289` still reads nonexistent `control.read_only_mode`, and the crate has 37 compiler dead-code warnings.
3. **ESP32 firmware remaining duplication (`firmware/esp32/`):**
   - `common-ui` (`theme.rs`, `TouchScale`) and `common-net` (`SnapshotBuffer` / `PollChannel`) extracted ~172 duplicated LOC and cleanly decoupled Modbus polling from GT911 touch in `agc` and `crowpanel`, with sound mbedTLS RSA-3072 verification and lazy OTA thread spawning.
   - **Still open (explicitly deferred in `firmware/esp32/PLAN.md:362-369`):** ~2,700+ matching lines remain duplicated across `agc/src/crow_screens.rs` (2,005 LOC) vs `crowpanel/src/screens.rs` (1,724 LOC — 72.8% overlap), `network.rs` (1,798 vs 1,248 LOC), `font.rs` (77.4% overlap), `agc`/`slint` `modbus.rs` (61.2%), and `main.rs` (42.9%). Also `crowpanel/src/main.rs:413-428` does not yet use `TouchScale::for_panel`, and `esp32-p4/slint/src/main.rs:432-579` still uses shared `Arc<Mutex<Modbus>>` instead of `SnapshotBuffer`.
4. **CI, manifest & documentation nits:**
   - **No ESP32 `espidf` cross-compilation in CI:** All `#[cfg(target_os = "espidf")]` code (including the new mbedTLS RSA-3072 verifier, lazy OTA thread, bounce buffer, and `TouchScale`) is never compiled by CI.
   - `firmware/esp32/build.sh:63` runs `cargo test` without `--locked`.
   - `cargo audit` (`ci-and-release.yml:272`, `scripts/ci-gates.sh:109`) only audits root `Cargo.lock` (standalone crates' lockfiles are unaudited).
   - `docs/ci-audit-allowlist.md:32` puts `"Next rumqttc release"` instead of a concrete calendar review-by date required by its own Rule 3 (`:24`).
   - Packaging jobs (`linux-rpm`, `arm64-pi-image`, `publish-rpm`, `windows-portable`, `publish-windows`) omit `timeout-minutes`; `ci-and-release.yml:577` hardcodes `"0.1.0-dev"` for Windows zip fallback instead of `"0.1.4-dev"`; `deploy/opensolarpi.spec:122` stops at `0.1.2-1`.
   - 4 crates (`opensolar-mqtt`, `opensolar-alerts`, `opensolar-mcp-server`, `opensolar-voice`) still list unused `serde.workspace = true`; `opensolar-core/Cargo.toml:18` puts test-only `serde_yaml_ng` in `[dependencies]` instead of `[dev-dependencies]`; `firmware/esp32/profiles/Cargo.toml:16-17` has unused dev-deps `serde` & `serde_yaml_ng`.
   - `docs/source-map.md:97-104` has minor ESP32 drift: lists `gateway.rs` as 1,252 lines (actual 1,614), lists `deye` instead of `sunon12`, lists nonexistent `esp32-p4/slint/src/network.rs` while omitting `actions.rs` (830 LOC), and omits `crow_hires.rs` / `network.rs` in `agc` and `crowpanel`.

---

## 5. PR-by-PR Verification Scorecard (`#152`–`#166`)

| PR | Scope | Verdict | Notes |
|---|---|---|---|
| `#152` | Phase 0.1 — Auth exposure, paired-device lockout, OOM caps | **PASS** | All verified; minor fail-open nit in `is_bootstrap_active_sync()` (§3.7 #5) |
| `#153` | Phase 0.2 — Tailscale deadlock, profile `content_hash`, MQTT | **REGRESSION (P0)** | `content_hash` & MQTT **PASS**; `TailscaleLoginManager` still has `drain` 100% CPU spin (CI hang) + `start()`/`cancel()` race (§2.1) |
| `#154` | Phase 0.3 — Web claim `'L'`, `svelte-check`, 6 web bugs, CSP, CSS | **PASS** | All 6 bugs, CSP `media-src`, CSS classes, and cross-language claim-code test verified |
| `#155` | Phase 0.4 — Xanbus SLCAN/BufWriter, honesty, token leak, bounds | **PARTIAL** | SLCAN CR, BufWriter, SMS/shunt honesty, MCP env token, 0600 create, `age_seconds`, `oscli --arch` **PASS**; `analysis::diff` untouched (§3.5) and `audio.rs` `rate=1` OOM (§3.7 #1) |
| `#156` | Phase 1.1 — SQLite writer actor, WAL pool, watermark retention, poller flush | **PASS (1 P1 edge case)** | Architecture & steady-state retention verified; fix empty-gap/epoch-0 loop (§3.4) |
| `#157` | Phase 1.2 — Async offload, `statvfs`, ring, WS, `ConfigCell`, backup v3, OTA stream, `opt-level = 3` | **PASS (minor gaps)** | Major wins verified; minor gaps in `vedirect.rs`, `tailnet.rs`, `voice.rs`, `ags/dispatch.rs`, `ota/apply.rs` (§3.7) |
| `#158` | Phase 1.3 — Modbus exception/circuit/pool/coalescing/scan/detection/MQTT dedup | **REGRESSION (P0)** | Exception handling, `settings_blocks`, `BusArbitrator` scan, and MQTT dedup **PASS**; circuit breaker breaks RTU-over-TCP & multi-baud RS485 detection + omits `unit_id` (§2.2); pool never evicts idle open sockets (§3.1) |
| `#159` | Phase 1.4 — Web kiosk perf & `pi-native-egui` perf | **REGRESSION (P0)** | Lazy routes, poll pausing, GPU/leak fixes, egui repaint/`aplay`/Quit/trapezoid **PASS**; `$state.raw` on `config` breaks 4 editors (§2.4); shared `auxGate` drops cross-scope fetches (§2.5); ~22 blocking button-click `ureq` calls remain (§4 #2) |
| `#160` | Phase 2.1 — Edge monolith decomposition & `providers` core→sys | **PASS (minor race)** | All Edge files ≤ 792 LOC, `config/` serde/Default verified; `post_detection_confirm` lock order (§3.2) & `settings_cache` hash check (§3.3) |
| `#161` | Phase 2.2 — Web & `pi-native-egui` monolith decomposition | **REGRESSION (P0)** | All Web & egui files ≤ 790 LOC, `CompiledPath` & `WidgetKind` verified; `Settings.svelte` `firstOpen` race breaks all 4 lazy Settings groups (§2.3) |
| `#162` | Phase 2.3 — ESP32 `common-ui`/`common-net`, poll thread, mbedTLS OTA, bounce buffer | **PARTIAL** | Poll thread, `TouchScale` on `agc`, lazy OTA thread, and mbedTLS RSA-3072 logic **PASS**; S3 `num_fbs = 2` wastes 768 KB PSRAM (§3.6); ~2,700+ matching UI/net lines remain deferred (§4 #3) |
| `#163` | Phase 3.1 — Parallel CI gates, `ci-gates.sh`, audit allowlist | **PASS (minor gaps)** | All 32 gates wired, zero `|| true`; minor CI gaps in §4 #4 |
| `#164` | Phase 3.2 — Dependency pruning & TLS/RustCrypto/serde_yaml unification | **PASS** | `rustls 0.22` & `serde_yaml` gone; 4 unused `serde` deps remain (§4 #4) |
| `#165` | Phase 3.3 — Versions, lavapipe paths, `source-map.md`, `alerts`/`sim`/`oscli` tests | **PASS** | Versions `0.1.4`, zero `/home/hatch`, new tests pass; minor `source-map.md` ESP32 nits (§4 #4) |
| `#166` | ESP32 `libc = "=0.2.191"` pin | **PASS** | Verified across all 6 ESP32 lockfiles |

---

## 6. Recommended Follow-Up Fix Sequence

1. **PR A — Critical Edge, Tailscale & Modbus Fixes (`opensolar-sys`, `opensolar-hal`, `opensolar-drivers`, `opensolar-api`):**
   - Fix `run_login_watchdog` `tokio::select!` guards + `start()`/`cancel()` race + remove debug `eprintln!`s (§2.1).
   - Add `unit_id` to Modbus circuit keys, stop treating `ModbusCircuitOpen` as `Unreachable` in `detection/probe.rs`, and fix LRU eviction for idle open sockets in `modbus/pool.rs` (§2.2, §3.1).
   - Move `state.config.lock_writes().await` above the duplicate check/clone in `post_detection_confirm` (§3.2) and add `profile_content_hash` check to `refresh_settings_cache` (§3.3).
   - Fix `is_bootstrap_active_sync()` fail-closed fallback and persist-before-publish config writes (§3.7 #5–6).
2. **PR B — Critical Web PWA Regressions (`web/`):**
   - Fix `Settings.svelte` `firstOpen` lazy-load race and type `groupPromises` strictly (§2.3).
   - Change `config` in `App.svelte:165` back to `$state` (keep `snap`/`historyPoints` as `$state.raw`) (§2.4).
   - Replace single shared `auxGate` with per-resource TTL tracking and reactive `Settings` prop sync (§2.5).
   - Add real component/mount tests (or Playwright smoke checks) verifying Settings lazy tabs populate, Solcast fields appear on select, and Overview → Settings navigation populates `profiles` and `sysStatus`.
3. **PR C — Storage, Xanbus, Voice, ESP32 & CI Polish:**
   - Jump empty gaps via `MIN(ts)` in `retention.rs` (§3.4); index `xanbus-scanner/src/analysis.rs::diff` (§3.5); bound `audio.rs::decode_wav` resample rate (§3.7 #1); fix `vedirect.rs:105` framing, `tailnet.rs` timeout, `voice.rs` `kill_on_drop`, and `ags/dispatch.rs` shutdown cleanup (§3.7 #2–3).
   - Drop unused second S3 framebuffer (`num_fbs = 1`) or adopt `esp_lcd_rgb_panel_get_frame_buffer` in `crowpanel/src/display.rs` (§3.6).
   - Add `--locked` to `firmware/esp32/build.sh:63`, add a calendar review-by date to `docs/ci-audit-allowlist.md:32`, prune the 4 unused `serde` deps, fix `0.1.0-dev` in `ci-and-release.yml:577`, and correct the ESP32 entries in `docs/source-map.md`.
