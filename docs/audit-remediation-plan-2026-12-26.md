# OpenSolarPi Audit Remediation Plan — 2026-12-26

Source: `docs/audit-architecture-performance-2026-12-26.md`, branch
`docs/audit-architecture-performance-2026-12-26` @ `c5dd4c9`, audited main
`c325c67` (v0.1.4). Plan only — no code changed.

## Findings inventory (verified count)

- **§1 P0 critical: 10 findings** (1.1–1.10), several bundling sub-defects:
  1.7 = 6 web defects, 1.9 = 3 OOM groups, 1.10 = 6 honesty/leak items.
- **§2 performance: 8 sections** (2.1–2.8), ~30 distinct items.
- **§3 modularity/hygiene: 3 sections** — 16 monolith files in 3.1
  (11 files >25,000 LOC), 4 layer/dead-code items in 3.2, dependency/CI/doc
  hygiene in 3.3.
- Scorecard: 128,411 LOC / 278 files. High-risk: `edge/crates` 43,050 LOC,
  `pi-native-egui` 17,603, `firmware/esp32` 33,969, xanbus; medium-high
  `web/src` 21,540; `mobile/src` broken/dead; `pi-native` legacy duplicate.
- Audit's own roadmap (§4) is Phase 0–3; this plan keeps that order,
  splits oversized PRs into reviewable slices, adds tests/exit gates,
  dependencies, hardware gates, and branch-status marks.

## Branch status

Verified 2026-12-26: **25 branches = main + gh-pages + audit branch +
22 dependabot.** Main still `c325c67` (audited commit) — **no finding
1.1–3.3 is addressed or partial on any branch**; audit branch adds only
the report (1 ahead/0 behind, no PR yet); gh-pages 6 ahead/353 behind,
keep (live Pages content not in main). Non-dependabot prune candidates:
**none** — merged fix branches already deleted.

Dependabot: 22 open PRs #129–149, #151, none merged, 21 ahead1/behind2,
#151 ahead1/behind0, all merge-tree clean vs main individually, 19 CI
green, 3 red (#142 ed25519-dalek 3, #143 qrcode 0.15, #151
vite-plugin-svelte 7 needs vite 8). §3.3.1 essentially unaddressed by
all 22: dual TLS, serde_yaml, 13 unused, tokio-full, duplicates remain;
#138 chacha 0.11 worsens dual-AEAD; #142 partly unifies crypto but red.
- Merge-ready (8): #129 sccache, #132 tokio 1.55, #134 chrono,
  #135 checkout-7, #136 types/qrcode, #137 libc, #141 svelte 5.63,
  #145 html5-qrcode.
- Hold (4): #130 action-gh-release-3, #131 pi-gen-action-2,
  #133 download-artifact-8 (proving jobs skipped on PRs; tag-build risk),
  #144 typescript 7.1.2 (hold until svelte-check gate, PR 0.3).
- Close/supersede, do not merge as-is (10): #138, #142, #143, #151,
  and 6 Capacitor 6→9 singles #139/#140/#146/#147/#148/#149 (mixed 6/9
  tree; one grouped PR after mobile keep/delete decision).
- These 10 are prune candidates only via closing their PRs with Kiel's
  explicit confirmation — dependabot branches with open PRs are not
  dead and are not deleted in Step 0.0.

## Phase 0 — Branch prune gate, then P0 fixes

### Step 0.0 Branch audit/prune (before any fix PR)
- List every branch: merged/ahead-behind vs main, open PR, dependabot
  status, audit-finding coverage.
- Prune candidates vs keep listed below (branch sweep). **Nothing deleted
  in plan phase — Kiel confirms exact delete list first** (destructive).
- Keep at minimum: `main`, `gh-pages`, audit branch until plan merged
  into docs or superseded; dependabot branches Kiel intends to merge.
- After confirmed deletion, re-verify branch list; stale dependabot PRs
  closed by branch deletion are noted, not silently lost.

## Phase 0 — P0 correctness/security/deadlocks (first, no dependencies)

Order inside phase by blast radius: unauthenticated exposure and lockouts
before hangs and cosmetic honesty.

### PR 0.1 Auth exposure + lockout (1.4, 1.2, part 1.9)
- Shared `auth_disabled_from_env()`; non-loopback bind refused for every
  truthy spelling. Regression test per spelling.
- `verify_device_token` read().await/ArcSwap; `last_seen_at` AtomicI64;
  async debounced persistence via spawn_blocking.
- Cap/TTL: `google_pending` (+rate-limit start), rate-limiter buckets,
  whois cache.
- Tests: parallel paired-device burst no 401/lockout; bind-guard matrix;
  pending-cap flood.
- Exit: no unauthenticated non-loopback path; owner burst test green.

### PR 0.2 Deadlocks + determinism (1.1, 1.3, 1.5)
- Tailscale start() drop lock before status; cancel() kill handle.
- Profile enum maps → BTreeMap; cache content_hash at load. Migration note:
  stored verification hashes change once — re-scan or migrate-on-load test.
- MQTT Lagged continue; ConnAck discovery off eventloop; JoinSet/cancel on
  reload.
- Tests: double-start, cancel kills child (mock), hash stable across
  processes/restarts, MQTT lag + >128 discovery, reload teardown.
- Hardware gate: real tailnet login/cancel + broker outage on Pi before
  calling live-verified; desk tests gate merge.

### PR 0.3 Web claim + type bugs (1.6, 1.7)
- Claim regex accept L, shared alphabet test vs Rust.
- Add svelte-check script+CI (may land red-then-fix in same PR), fix 6
  defects, CSP media-src, missing CSS primitives/badge colours.
- Tests: claim-code property test all alphabet chars; svelte-check 0;
  web tests; screenshot Settings/autonomy badges desktop+390.
- Exit: 0 svelte-check errors; no `undefined%` render.

### PR 0.4 Xanbus SLCAN + honesty/leaks (1.8, 1.10, rest 1.9)
- read_until(b'\r'), BEL handling, mock serial test; BufWriter (2.8 early).
- SMS/shunt honest not_dispatched; MCP token via env/stdin not argv;
  secret files mode 0600 at create; age_seconds as_f64; oscli --arch.
- Wyoming caps (packet 1 MiB, utterance 30 s), WAV bounds; cap
  detection_scans, EepromGuard maps, modbus pools.
- Hardware gate: SLCAN adapter capture Sessions A/B/E still owed — mock
  test gates merge, live capture gates "verified" claim.
- Exit: grep shows no fabricated delivered/online; ps shows no token.

Phase 0 exit: all 10 P0 closed with regression tests; cargo workspace +
xanbus 38+6 + web tests green; no new clippy warnings in touched crates.

## Phase 1 — Pi performance / SD endurance

Depends on Phase 0 auth/storage-adjacent changes landing first to avoid
conflicts in auth.rs/poller.rs.

### PR 1.1 Storage architecture (2.2, part 3.1 storage split)
- Writer actor bounded mpsc + read pool, busy_timeout, journal_size_limit,
  prepare_cached, audit index, poison-panic removal.
- Retention watermark/granularity, incremental_vacuum; decouple flush
  from 2s poller; respect flush interval.
- Tests: 2-year synthetic DB retention rewrites only new day; WAL reader
  during VACUUM/backup; poller tick latency under SD stall (simulated).
- Hardware gate: Pi SD-card soak, measure daily bytes written before/after.
- Exit: retention O(1 day); no inline flush stall > staleness budget.

### PR 1.2 Async offloading + hot path (2.1, 2.3)
- Argon2 spawn_blocking+semaphore; ~25 sync Storage calls off workers;
  1-Wire, GPIO (gpioset -t / libgpiod), VE.Direct persistent reader,
  /proc scan, nmcli/tailscale/vcgencmd/tar off workers; alerts lock
  released before HTTP.
- statvfs cache; HistoryPoint ring; WS serialize once Arc<str>; ArcSwap
  config; shared http_client; graceful SIGTERM join + WAL checkpoint +
  watchdog close; tz refresh.
- Stream backup/OTA (no 9x/256MiB RAM), atomic ota-state, ReaderStream.
- Release profile opt-level 3/lto thin for Linux; z only ESP32.
- Tests: login burst CPU/RAM, SIGTERM flush, backup 50MB DB on 512MB
  cgroup, OTA corrupt/power-cut state.
- Hardware gate: Pi 4 idle CPU <5%, Pi Zero 2 W backup/OTA.
- Note: AGS/load-shed GPIO changes bench-gated, writes stay default-off.

### PR 1.3 Modbus HAL (2.4)
- Exception vs transport error, backoff/circuit-breaker, tcflush,
  settings_blocks coalescing, scan via BusArbitrator, detection
  short-circuit, MQTT change-dedup fanout.
- Tests: simulator exception keeps socket, reconnect storm bounded,
  scan collision test.
- Hardware gate: live RX-12K/Sunon scan still owed; simulator gates merge.

### PR 1.4 Web kiosk + egui responsiveness (2.5, 2.6)
- Web lazy routes, $state.raw, Uplot single-init, Settings fetch dedup
  (13→), pause polls setup/kiosk/logged-out/hidden, animation repaint,
  subscription/camera leaks, draft-clobber protection.
- egui background ureq Agent, no voice spin/10Hz static repaint, reap
  aplay, clean quit children, trapezoid chart fill, per-frame alloc cuts.
- Tests: bundle chunk sizes, request count opening Settings, kiosk idle
  CPU, screenshots 390/800/1280, egui render under Xvfb.
- Hardware gate: Pi Chromium kiosk + touchscreen idle CPU.

Phase 1 exit: zero blocking calls on Tokio workers (audit grep list),
Pi4 idle <5%, Settings requests counted, bundle split measured.

## Phase 2 — Modularity / dead code

Depends on Phase 0/1 touching same monoliths first (split after behaviour
fixes, pure-move PRs, no behaviour change mixed in).

### PR 2.1 Edge decomposition (3.1 edge, 3.2.1)
- auth.rs 4,890 → auth/{crypto,rate_limit,network,sessions,passwords,
  devices,totp,tailnet,google,middleware,cors}+handlers; sub-structs.
- config.rs 2,053 split + container serde(default), delete ~500 LOC
  boilerplate, drift test serde vs Default.
- poller SharedState→state.rs sub-states+FromRef; ota.rs, modbus.rs,
  storage/lib.rs splits; offgrid Profile Studio out; ecosystem split;
  tests.rs→domain modules; providers.rs core→sys.
- Exit: no edge file >800 LOC; cargo test count unchanged/growing.

### PR 2.2 Web + touchscreen (3.1 web/egui, 3.2.2, 3.2.3)
- Settings.svelte 3,044 → shell+primitives+8 lazy groups; App.svelte
  1,801 → rune stores/shell/views; SetupWizard steps+state machine;
  app.css split; api/types by domain, consider ts-rs/specta codegen.
- layout.rs 2,158 split, WidgetKind enum, precompiled bindings.
- DECISIONS for Kiel: pi-native retire vs shared client crate;
  mobile/src wire-as-plugins vs delete to Capacitor shell;
  egui fallback views vs layout-only (missing Sign-in/TOTP/Add Device
  flows must land in active UI before deleting fallback).
- Exit: no web/egui file >800 LOC; screenshots unchanged behaviour.

### PR 2.3 ESP32 shared + hardware perf (2.7, 3.2.4)
- common-ui/common-net extraction (~9,000 LOC dedup).
- Modbus off touch loop (task+double-buffer), S3 bounce buffer +
  double-buffer eval, P4 touch scaling, Slint stack trim by high-water,
  rsa→mbedTLS, idle OTA stack.
- Tests: five-image firmware build, host tests, size headroom report.
- Hardware gate: CrowPanel/P4 touch latency, tearing, stack marks —
  unverified until panels in hand; Kiel has no P4.

Phase 2 exit: no source file >800 LOC outside generated/fixtures;
duplication diffs (settings.rs, theme.rs) gone.

## Phase 3 — CI/deps/docs (start gates early, finish last)

Note: svelte-check gate pulled into 0.3; clippy/fmt can start as
non-blocking report in Phase 0, enforce -D warnings only after cleanup.

### PR 3.1 CI gates (3.3.2)
- clippy -D warnings, fmt --check, web tests, chrome --check, xanbus,
  egui check, firmware common host tests, mobile tests (if kept),
  voice/mcp-server on PRs, remove audit `|| true` (with allowlist process).
- Constraint: development builds VM/desktop, CI final only per Kiel —
  gates must also run locally via one script.

### PR 3.2 Dependencies (3.3.1)
- Prune 13 unused, tokio minimal features, unify TLS/RustCrypto/nix/
  base64/bitflags, single AEAD, serde_yaml→ng/yml migration.
- Dependabot branches: see branch status; merge order/conflicts there.
- Tests: cargo tree duplicates depth1 clean-ish, binary size, audit.

### PR 3.3 Versions/docs/tests (3.3.3)
- Align versions 0.1.4 (egui/pi-native/mobile), fix hardcoded lavapipe
  paths, regenerate source-map, tests for alerts/sim/oscli, sim register
  map refresh (cli/simulator scorecard).

Phase 3 exit: CI+local gate script green, zero clippy/svelte-check,
versions aligned, source-map current.

## Sequencing rules

- One PR slice at a time per subsystem; Kiel merges, next slice queued.
- Pure-move refactors never mixed with behaviour fixes.
- Every phase: regression test named for the finding it closes.
- Hardware claims stay UNVERIFIED until bench/Pi/panel checks listed.
- Generator/write paths stay locked/default-off throughout.
