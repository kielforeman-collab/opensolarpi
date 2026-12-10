# OpenSolarPi — Source Map

> Surveyed 2026-12-10 from the VM clone `~/workspace/opensolarpi`, main head
> `cfb9451` (merge of PR #73, gateway wiring). Every folder listed below was
> checked to exist; counts were counted, not guessed. Anything marked
> *unverified* was not checked.
>
> **Pending rename note:** the firmware folder is still
> `firmware/open-solar-esp32/` at this head. A rename to `firmware/esp32/` is
> in flight on branch `firmware/rename-esp32` (not merged). All paths below
> use the current on-disk name; mentally substitute `firmware/esp32/` once
> that lands.

## 0. Top level

| Path | What it is |
|---|---|
| `plan.md` | Master architecture & implementation plan (v2.0, decisions locked). §2.1 is the high-level end-to-end topology; §4.2 is the YAML device profiles. |
| `Cargo.toml` / `Cargo.lock` | Root Rust workspace (resolver 2). Members: the 13 `edge/crates/*`, `simulators/opensolar-sim`, `cli/oscli`. `pi-native` is excluded; firmware crates are standalone workspaces of their own. Workspace version `0.1.2`, Apache-2.0. |
| `README.md`, `LICENSE` | Repo readme; Apache-2.0 (edge/drivers/YAML/CLI). Firmware crates are GPL-3.0-only. |
| `edge/` | The Raspberry Pi daemon: Rust crates + YAML device profiles. |
| `firmware/` | ESP32 touchscreen monitor firmware (P4 + S3). Independent of the Pi daemon at runtime. |
| `web/` | Svelte 5 PWA served by the daemon. |
| `mobile/` | Capacitor wrapper (iOS/Android) around the PWA. |
| `pi-native/` | Slint native Pi GUI app. |
| `pi-native-egui/` | egui native Pi GUI app (LCARS layouts + mockup). |
| `cli/` | `oscli` command-line tool. |
| `simulators/` | `opensolar-sim` — host-side hardware simulator for the daemon. |
| `deploy/` | systemd unit, Caddyfile, Mosquitto config, Docker, RPM/DEB build scripts, OTA ML-DSA-87 public key. |
| `install/` | `install-pi.sh` — Pi install script. |
| `os-image/` | pi-gen image stages (`01-install-appliance`). |
| `docs/` | `WIRING.md` (hardware wiring), `backend-setup-ease-plan.md`, `voice-ai-plan.md`. |
| `tools/` | Screenshot helpers (`egui-*.sh`, `web-shots`), `fake-metrics.py`. |
| `.github/workflows/` | Single workflow: `ci-and-release.yml`. |
| `dist/` | Build output — see "Surprises" (stale 0.1.0 .deb tree). |
| `target/` (+ per-crate `target/` dirs) | Cargo build artifacts, regenerable. |

## 1. `edge/` — the Pi daemon

### 1.1 `edge/profiles/` — ⭐ SOURCE OF TRUTH for device profiles

Canonical YAML register maps. **37 YAML files total, counted:**
`batteries/` 22, `inverters/` 14, `meters/` 1 (`shelly_pro_3em_modbus.yaml`).

- `inverters/` — RX-12K (SAJ H2), EG4 12000XP / 18KPV, Deye/SunSynk/Sol-Ark,
  Growatt, GoodWe, Solis, Victron Venus, Voltronic, epever, Midnite Classic,
  SRNE, + SunSpec common. Schneider Conext XW is **uncommitted** (see §5).
- `batteries/` — RUiXU RX-LFP48100 / Lithi2-16, EG4 LL-S, Pylontech, JK/JBD,
  Seplos, + 15 new brands **uncommitted** (see §5): BYD, Canadian Solar EP
  Cube, Canbat, Discover, Eguana, Enphase, Fortress, HubPower/HUBLiON,
  Midnite, Rolls, Sigenergy, SOK, SolarEdge, Victron.
- `meters/` — Shelly Pro 3EM only.

Rules that apply here: read-only unless a profile explicitly supports a write;
never invent a register — unverified maps are honest stubs marked as such.

### 1.2 `edge/crates/` — 13 Rust crates

| Crate | Role | Size |
|---|---|---|
| `opensolar-core` | Daemon core: config, state, profile loading (`profile.rs`) | 10 rs files |
| `opensolar-hal` | Hardware abstraction: bus arbitrator, transports (USB-RS485 / Waveshare TCP / CAN / BLE / sniffer) | 5 |
| `opensolar-drivers` | Declarative YAML Modbus engine + native protocol drivers (`yaml_driver.rs`, `registry.rs`, `write_pipeline.rs`) | 5 |
| `opensolar-storage` | SQLite WAL + Gorilla TSDB, SD-safe | 1 |
| `opensolar-mqtt` | Embedded Mosquitto broker config + Home Assistant discovery | 1 |
| `opensolar-api` | HTTP/WebSocket API (axum) the web UI and GUIs talk to | 11 |
| `opensolar-alerts` | Alert rules and event history | 1 |
| `opensolar-automation` | Automation / load-shedding rules | 3 |
| `opensolar-offgrid` | Off-grid logic (generator AGS, homestead, spot tariff) | 10 |
| `opensolar-plugins` | Plugin host | 4 |
| `opensolar-sys` | System services (OTA, backup, first-boot, Tailscale) | 5 |
| `opensolar-mcp-server` | Read-only MCP server (stdio sidecar) for voice AI | 2 |
| `opensolar-voice` | On-device voice: wake word + Whisper STT + hybrid brain, read-only, fully offline | 14 |

(Crate roles are from names + `plan.md` §2.2; only `opensolar-mcp-server`
and `opensolar-voice` carry a doc comment stating their role in-tree.)

## 2. `firmware/` — ESP32 touchscreen monitor

`firmware/open-solar-esp32/` (rename to `firmware/esp32/` pending).
`PLAN.md` is the implementation plan (review draft, Dec 8, 2026) — note it
still says "no firmware exists yet" in its header; that is stale, the
firmware below is built and running.

| Path | What it is |
|---|---|
| `common/` | Shared library crate used by all three variants: `gateway.rs` (1,022 lines — Modbus gateway + `GatewayView`), `scanner.rs` (622 — read-only Modbus scanner), `modbus.rs` (frame helpers + `UartIo` trait), `fb.rs` (framebuffer), `font.rs`, `dsi.rs` (DSI driver), `touch.rs` (GT911), `cpu.rs`, `demo.rs`, `batteries/` (19 brand `.rs` tables), `inverters/` (4 brand tables: eg4, ruixu, schneider, victron). |
| `common/model/` | Standalone `open-solar-esp32-model` crate — the shared telemetry model (`SystemState`, staleness gating). |
| `profiles/` | ⚠️ **Untracked skeleton, not landed** — see §5. Intended home of the generated profile crate. |
| `esp32-p4/muse/` | Main Slint GUI (ESP32-P4, 10.1" DSI 1280×800). `src/` (main, lib, modbus, network, platform, ui_glue, chirp), `simulator/` (host simulator subcrate, `--live` flag), `ui/`, `assets/`, `build.sh`, `flash.sh`, `sdkconfig.defaults`. |
| `esp32-p4/agc/` | Green wireframe / AGC variant (no Slint, direct-draw). `src/` (main, screens, crow_screens, crow_theme, font, modbus). |
| `esp32-s3/crowpanel/` | Elecrow CrowPanel ESP32-S3 clean-room UI (800×480 RGB). `src/` (main, display, fb, font, screens, theme, modbus), `partitions.csv`. |
| `reference/` | `gui-preview.html` only. |

The three variants share `common/` + `common/model/`; each keeps its own
display driver, font, and UI. The P4 variants talk to two RS485 buses
(inverter UART + pack BMS UART); CrowPanel has one shared bus by design.

## 3. User interfaces

| Path | What it is |
|---|---|
| `web/src/` | Svelte 5 PWA. `App.svelte`, `lib/` — `api.ts`, `connection.ts`, `detection.ts`, `onboarding.ts`, `voice.ts`, `themes/`, 26 components, **20 LCARS layout JSONs** in `lib/layouts/`. Served by the daemon on :8080. |
| `mobile/` | Capacitor app: `src/native-bridge.ts`, `src/onboarding/`, `widgets/` (android/ios). |
| `pi-native/` | Slint native app: `src/` (main, api, settings, sound), `ui/appwindow.slint`. Excluded from the root workspace. |
| `pi-native-egui/` | egui native app: `src/` (main, api, auth, chat, daemon, first_run, layout*, lcars, mockup, settings, sound, warp), `layouts/` — **20 LCARS JSONs**, `assets/` (fonts, Starfleet emblem). |

⚠️ **Layout duplication (verified):** `web/src/lib/layouts/` and
`pi-native-egui/layouts/` hold the same 20 filenames, but only 4 are
byte-identical; the other 16 differ (mostly settings screens + devices), so
the two copies have drifted. No single source of truth for layouts exists.

## 4. How it maps together — data flow

```
Solar hardware (RX-12K inverter, 10× RX-LFP48100 packs, generator)
  │  RS485 Modbus / CAN / BLE (two buses on P4, one shared bus on S3)
  ▼
┌─ edge/profiles/*.yaml ──► opensolar-drivers (YAML Modbus engine)
│     (canonical register maps)      │  opensolar-hal (bus arbitrator)
│                                    ▼
│                          opensolar-core (state, config)
│                             │            │
│              ┌──────────────┴───┐  ┌─────┴────────┐
│              ▼                  ▼  ▼              ▼
│      opensolar-storage   opensolar-mqtt   opensolar-api
│      (SQLite + TSDB)    (HA discovery)   (HTTP/WS)
│                                              │
│              ┌──────────────┬────────────────┼──────────────┐
│              ▼              ▼                ▼              ▼
│         web/ PWA     pi-native (Slint)  pi-native-egui   voice/MCP
│         :8080        (native GUI)       (native GUI)     (read-only)
└─────────────────────────────────────────────────────────────────
ESP32 firmware (separate path, no Pi needed for live readings):
  hardware ──► common/gateway.rs + scanner.rs ──► common/model SystemState
        ──► muse / agc / crowpanel UI on the panel itself
  Firmware .rs tables (common/src/batteries, inverters) are the
  firmware-side copy of the YAML profiles — see §5.
```

Key boundaries:

- **Daemon reads hardware only through the YAML profiles.** Add a device =
  add/tune a YAML file, no Rust change (per `plan.md` §4.2).
- **Firmware reads hardware directly** through `gateway.rs`/`scanner.rs`
  (PR #72 + PR #73); it does not depend on the Pi being up. It shows `—`
  for unreadable/stale data (>5 s) instead of demo data.
- **Generator Start/Stop is LOCKED** in firmware (`GEN_CONTROL_VERIFIED`
  false) until a live Modbus scan verifies the register link. No write path
  exists in the gateway.
- **Voice is read-only and fully offline** (Needle + Whisper + Piper,
  "hey jarvis"); the old cloud brain was deleted in PR #60.

## 5. Source-of-truth status — what is landed vs in progress

| Claim | Status |
|---|---|
| `edge/profiles/*.yaml` is canonical for the **daemon** | ✅ Landed, in use by `opensolar-drivers`. |
| Firmware `.rs` tables generated from YAML | 🟡 **In progress, NOT landed.** `firmware/open-solar-esp32/profiles/` exists only as an **untracked** skeleton: a single `Cargo.toml` whose description says `build.rs` generates the Rust tables from `edge/profiles/` — but no `build.rs` and no `src/` files exist yet. The hand-maintained tables in `common/src/batteries/` (19 brands) and `common/src/inverters/` (4 brands) are still what the firmware compiles. |
| Phase 2 shared-profiles work | 🟡 **Uncommitted working tree** on branch `firmware/shared-profiles` (byte-identical to `firmware/connect-gateway-ui` at `bd079c5` — zero commits of its own). Uncommitted changes in this clone: 20 modified YAML files + 17 new untracked YAML files (15 batteries, 2 inverters incl. Schneider + SunSpec common) + 4 modified edge crate files (`profile.rs`, `registry.rs`, `write_pipeline.rs`, `yaml_driver.rs`). Do not treat any of this as landed. |
| Folder rename `open-solar-esp32` → `esp32` | 🟡 In flight on `firmware/rename-esp32`, not merged. |
| Gateway wiring (PR #73, main `cfb9451`) | ✅ Landed. |
| Battery profiles / scanner / gateway (PR #72) | ✅ Landed. |

## 6. Surprises found while surveying

1. **`firmware/open-solar-esp32/profiles/` is a one-file skeleton.**
   Only `Cargo.toml` exists; the `build.rs` its own description promises is
   absent, as is any generated output. Phase 2's generated-tables crate has
   not been written yet, only named.
2. **Layout drift.** `web/src/lib/layouts/` vs `pi-native-egui/layouts/`:
   same 20 filenames, only 4 byte-identical, 16 differ. Two copies of the
   same screens are being maintained separately.
3. **Stale `dist/` output.** `dist/opensolarpi_0.1.0_amd64/` is a built
   `.deb` tree (DEBIAN/etc) for version 0.1.0 while the workspace is at
   0.1.2 — old build output left in the tree.
4. **`plan.md` §10.1 still describes the old .deb packaging** although RPM
   ships now (known stale note, also flagged in earlier audits).
5. **Firmware `PLAN.md` header is stale** — it says "no firmware exists
   yet", but all three variants are built and running.
6. **Build-artifact directories live in the tree** (`target/` at root and
   inside `common/`, `common/model/`, `muse/`, `agc/`, `crowpanel/`,
   `pi-native/`, `pi-native-egui/`) — regenerable, but they bulk up the
   checkout.
7. **`firmware/reference/` holds a single file** (`gui-preview.html`) —
   thin for a "reference" folder; *unverified* whether more was expected.
8. **License split is easy to miss:** edge/daemon code is Apache-2.0, but
   the firmware crates (`common/model`, `profiles`, and the variant crates)
   are GPL-3.0-only.
