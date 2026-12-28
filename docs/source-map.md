# OpenSolarPi — Source Map

> Regenerated 2026-12-27 (Phase 3.3, audit remediation final) from main
> `aa3aa4a` (merge of PR #164, Phase 3.2). Counts below were counted
> from the tracked tree (`git ls-files`, 784 files at regeneration),
> not guessed. Anything marked *unverified* was not checked, and no
> hardware claim in this file is verified on real hardware — register
> maps remain manual-derived until a live scan.
>
> Earlier surveys (2026-12-10/11, PRs #73–#81) are superseded: the
> Dec 26 architecture/performance audit remediation (Phases 0.1–3.3,
> PRs #152–#164) split the edge/web/ESP32 modules, pruned
> dependencies, and added CI gates; file counts and crate layouts
> below reflect that tree. All components are kept — pi-native
> (Slint), pi-native-egui, and mobile/ (Capacitor) remain in-tree;
> no component was deleted in the remediation.

## 0. Top level

| Path | What it is |
|---|---|
| `plan.md` | Master architecture & implementation plan (v2.0, decisions locked). §2.1 is the high-level end-to-end topology; §4.2 is the YAML device profiles. |
| `Cargo.toml` / `Cargo.lock` | Root Rust workspace (resolver 2). Members: the 13 `edge/crates/*`, `simulators/opensolar-sim`, `cli/oscli`. `pi-native`, `xanbus-scanner`, and `xanbus-emu` are excluded standalone crates; firmware crates are standalone workspaces of their own. Workspace version `0.1.4`, Apache-2.0. Version alignment (Phase 3.3): workspace, `web/`, `pi-native-egui/`, `pi-native/`, and `mobile/` all carry `0.1.4`; firmware/xanbus crates keep their own `0.1.0`. |
| `README.md`, `LICENSE` | Repo readme; Apache-2.0 (edge/drivers/YAML/CLI). Firmware crates are GPL-3.0-only. |
| `edge/` | The Raspberry Pi daemon: Rust crates + YAML device profiles. |
| `firmware/` | ESP32 touchscreen monitor firmware (P4 + S3). Independent of the Pi daemon at runtime. |
| `web/` | Svelte 5 PWA served by the daemon. |
| `mobile/` | Capacitor wrapper (iOS/Android) around the PWA. |
| `pi-native/` | Slint native Pi GUI app. |
| `pi-native-egui/` | egui native Pi GUI app (LCARS layouts + mockup). |
| `cli/` | `oscli` command-line tool. |
| `simulators/` | `opensolar-sim` — host-side hardware simulator for the daemon. |
| `xanbus-scanner/`, `xanbus-emu/` | Standalone Schneider Xanbus capture/decode tool and bench emulator (outside the daemon workspace; layouts UNVERIFIED until live-bus sessions run). |
| `scripts/` | `ci-gates.sh` (local CI gate mirror), `build-common.sh`. |
| `deploy/` | systemd unit, Caddyfile, Mosquitto config, Docker, RPM/DEB build scripts, OTA ML-DSA-87 public key. |
| `install/` | `install-pi.sh` — Pi install script. |
| `os-image/` | pi-gen image stages (`01-install-appliance`). |
| `docs/` | `WIRING.md` (hardware wiring), `auth.md` (passwordless owner auth, CNSA 2.0), `backend-setup-ease-plan.md`, `voice-ai-plan.md`, `xanbus-capture-plan.md`, `ci-audit-allowlist.md` (cargo/npm audit allowlist process), `source-map.md` (this file). |
| `tools/` | Screenshot helpers (`egui-*.sh`, `firstrun-shots.sh`, `web-shots`), `fake-metrics.py`, voice runtime setup/smoke scripts. The egui shot scripts resolve the repo root from their own location and pick lavapipe from `$VK_ICD_FILENAMES`, then `$HOME/tmp-build/lavapipe`, then the system Mesa ICD — no hardcoded home paths (Phase 3.3). |
| `layouts/` | `shared-chrome.json` — single source of truth for the LCARS chrome (config, title bar, elbows, nav, settings sections, SAVE, STATUS strip, footer bar) in all 20 layout screens; `generate-chrome.mjs` stamps it into every screen (`--check` fails on stale copies). |
| `.github/workflows/` | Single workflow: `ci-and-release.yml` (plus `.github/actions/setup-rust` and `dependabot.yml`). `scripts/ci-gates.sh` mirrors every CI gate locally (fmt/clippy/web/mobile/test/xanbus/egui/firmware/audit/build); keep the two in sync. |
| `dist/` | Build output (**gitignored**, regenerable) — Fedora RPMs, Pi image tarballs, `.deb` trees. |
| `target/` (+ per-crate `target/` dirs) | Cargo build artifacts, regenerable. |

## 1. `edge/` — the Pi daemon

### 1.1 `edge/profiles/` — ⭐ SOURCE OF TRUTH for device profiles

Canonical YAML register maps. **39 YAML files total, counted:**
`batteries/` 23, `inverters/` 15, `meters/` 1 (`shelly_pro_3em_modbus.yaml`).

- `inverters/` — RX-12K (SAJ H2), EG4 12000XP / 18KPV, Deye/SunSynk/Sol-Ark,
  Growatt, GoodWe, Solis, Victron Venus, Voltronic, epever, Midnite Classic,
  SRNE, + SunSpec common. Schneider Conext XW landed in PR #77; RUiXU
  Sunon 12 landed in PR #81 as a Deye SG01LP1 proxy; identity corrected
  Dec 13, 2026 — it is a Sumry-family GES48120 (`sunon12_sumry_ges48120.yaml`,
  38 metrics, unverified), and the Deye proxy map is gone.
- `batteries/` — RUiXU RX-LFP48100 / Lithi2-16, EG4 LL-S, Pylontech, JK/JBD,
  Seplos, + 15 brands landed in PR #77: BYD, Canadian Solar EP
  Cube, Canbat, Discover, Eguana, Enphase, Fortress, HubPower/HUBLiON,
  Midnite, Rolls, Sigenergy, SOK, SolarEdge, Victron. Pytes added with
  the profiles codegen (it was the one panel brand with no YAML).
- `meters/` — Shelly Pro 3EM only.

Rules that apply here: read-only unless a profile explicitly supports a write;
never invent a register — unverified maps are honest stubs marked as such.

### 1.2 `edge/crates/` — 13 Rust crates

| Crate | Role | Size |
|---|---|---|
| `opensolar-core` | Daemon core: config, state, profile loading (`profile.rs`) | 23 rs files |
| `opensolar-hal` | Hardware abstraction: bus arbitrator, transports (USB-RS485 / Waveshare TCP / CAN / BLE / sniffer) | 15 rs files |
| `opensolar-drivers` | Declarative YAML Modbus engine + native protocol drivers (`yaml_driver.rs`, `registry.rs`, `write_pipeline.rs`) | 14 rs files |
| `opensolar-storage` | SQLite WAL + Gorilla TSDB, SD-safe | 14 rs files |
| `opensolar-mqtt` | Embedded Mosquitto broker config + Home Assistant discovery | 1 rs files |
| `opensolar-api` | HTTP/WebSocket API (axum) the web UI and GUIs talk to | 76 rs files |
| `opensolar-alerts` | Alert channel dispatch (ntfy/Gotify/Telegram/Discord/webhook) | 1 rs files |
| `opensolar-automation` | Automation / load-shedding rules | 3 rs files |
| `opensolar-offgrid` | Off-grid logic (generator AGS, homestead, spot tariff) | 23 rs files |
| `opensolar-plugins` | Plugin host | 4 rs files |
| `opensolar-sys` | System services (OTA, backup, first-boot, Tailscale) | 21 rs files |
| `opensolar-mcp-server` | Read-only MCP server (stdio sidecar) for voice AI | 3 rs files |
| `opensolar-voice` | On-device voice: wake word + Whisper STT + hybrid brain, read-only, fully offline | 18 rs files |

(Crate roles are from names + `plan.md` §2.2; only `opensolar-mcp-server`
and `opensolar-voice` carry a doc comment stating their role in-tree.)

## 2. `firmware/` — ESP32 touchscreen monitor

`firmware/esp32/`.
`PLAN.md` is the implementation plan (review draft, Dec 8, 2026; header
updated Dec 10, 2026) — the firmware below is built and running.

| Path | What it is |
|---|---|
| `common/` | Shared library crate used by all three variants: `gateway.rs` (1,614 lines — Modbus gateway + `GatewayView`, decodes solar / per-string PV / load / AC / inverter temp since PR #81), `scanner.rs` (627 — read-only Modbus scanner), `modbus.rs` (frame helpers + `UartIo` trait), `fb.rs` (framebuffer), `font.rs`, `dsi.rs` (DSI driver), `touch.rs` (GT911), `cpu.rs`, `demo.rs`, `selection.rs` (brand picker: installed inverter/battery registry keys, NVS-persisted, default ruixu/ruixu), `batteries/` (20 brand modules — models/quirks/docs only; tables generated, see `profiles/`), `inverters/` (5 brand modules: eg4, ruixu, schneider, sunon12, victron). |
| `common-ui/` | Shared panel UI geometry/theme crate (Phase 2.3 split). |
| `common-net/` | Shared panel networking crate (Phase 2.3 split). |
| `common/model/` | Standalone `open-solar-esp32-model` crate — the shared telemetry model (`SystemState`, staleness gating). |
| `profiles/` | ✅ **Generated profile crate.** `build.rs` generates the panel register tables, profiles, support levels, charge tables and the battery + inverter picker registries (`panel_battery_order` / `panel_inverter_order`) from `edge/profiles/*.yaml` (the `panel_*` firmware fields declare where the panel view differs from the daemon's). `common` re-exports them; no hand-maintained tables remain. |
| `esp32-p4/slint/` | Main Slint GUI (ESP32-P4, 10.1" DSI 1280×800). `src/` (main, lib, actions (830 lines), modbus, platform, ui_glue, chirp), `simulator/` (host simulator subcrate, `--live` flag), `ui/`, `assets/`, `build.sh`, `flash.sh`, `sdkconfig.defaults`. |
| `esp32-p4/agc/` | Green wireframe / AGC variant (no Slint, direct-draw). `src/` (main, screens, crow_screens, crow_hires, crow_theme, font, modbus, network). |
| `esp32-s3/crowpanel/` | Elecrow CrowPanel ESP32-S3 clean-room UI (800×480 RGB). `src/` (main, display, fb, font, screens, theme, modbus, network), `partitions.csv`. Also the 480×320 small-panel target (`--features panel-480x320`): `screens_small.rs` essentials layout + `display_small.rs` SPI ILI9488-class driver, board SKU/pinout UNVERIFIED; `build.sh` builds both S3 images. |
| `reference/` | `gui-preview.html` only. |

The three variants share `common/` + `common/model/`; each keeps its own
display driver, font, and UI. The P4 variants talk to two RS485 buses
(inverter UART + pack BMS UART); CrowPanel has one shared bus by design.

## 3. User interfaces

| Path | What it is |
|---|---|
| `web/src/` | Svelte 5 PWA. `App.svelte`, `lib/` — `api.ts`, `connection.ts`, `detection.ts`, `onboarding.ts`, `voice.ts`, `themes/` (Default light / Dark + LCARS family; switcher in Settings only), 54 Svelte components. Served by the daemon on :8080. Settings is 8 groups in setup order (System, Devices, Power, Safety, Alerts, Connections, Display & Voice, Security — `lib/settingsGroups.ts`); grid-tied time-of-use editing is `TariffEditor.svelte` under Power → Grid-Tied, US 1:1 net metering dropped (backend field retained). First boot (`lib/firstBoot.ts` step logic, `FirstBootShell.svelte` clean-room shell with Picard LCARS toggle): `/setup` QR pair screen (no admin-password or Tailscale panels) → wizard Pair → Secure (OS/hotspot defaults, device-token authorised) → Wi-Fi only when SoftAP/no network → Install app → Tailscale (skippable, honest account copy) → inverter/battery detection → generator yes/no only → confirm → live; claim code/QR rotate every 10 minutes while unclaimed (daemon `setup.rs`). Mobile (≤900px, `lib/mobileNav.ts`): bottom bar with Overview/Energy/Devices/Controls + hamburger drawer holding the full menu and the lock/notifications/admin rows, one-row title bar with no chat/voice icon, Overview as Flow/Battery/System/Log swipe pages; desktop keeps the sidebar, embedded screens have no bottom bar. |
| `mobile/` | Capacitor app (kept, Phase 3.3 version `0.1.4`): `src/native-bridge.ts`, `src/onboarding/` (with vitest suites), `widgets/` (android/ios). |
| `pi-native/` | Slint native app (kept; version `0.1.4`): `src/` (main, api, settings, sound), `ui/appwindow.slint`. Excluded from the root workspace. |
| `pi-native-egui/` | egui native app (version `0.1.4`): `src/` (56 rs files after the Phase 2.2 split), `layouts/` — **20 LCARS JSONs**, `assets/` (fonts, Starfleet emblem). |

**Layouts:** the 20 LCARS screens live only in
`pi-native-egui/layouts/` (embedded in the Pi GUI). The web app carried
a second copy for its dev-only layout preview until Dec 12, 2026, when
the web layout renderer and its JSON copies were deleted — the shipped
web app never used them. The chrome inside each screen — grid config,
title bar, elbows, nav button-group, settings sections list, SAVE
button, STATUS strip, hardware footer bar — has a single source of
truth: `layouts/shared-chrome.json`, stamped into all 20 files by
`layouts/generate-chrome.mjs` (nav Dec 11, 2026; all chrome Dec 12).
To change chrome: edit `layouts/shared-chrome.json`, run
`node layouts/generate-chrome.mjs`, commit the result. Never hand-edit
a stamped chrome copy — the egui (`chrome_matches_shared_definition`)
and web (`layout-chrome.test.mjs`) suites fail on stale copies. Nav
and section labels are routing keys (egui `layout_render.rs` maps
label → view), so a rename updates that map too. ESP firmware does not consume these layouts; its drawer/nav is
independent direct-draw Rust.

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
        ──► slint / agc / crowpanel UI on the panel itself
  Firmware tables are generated from the same YAML profiles by
  firmware/esp32/profiles/build.rs — see §5.
```

Key boundaries:

- **Daemon reads hardware only through the YAML profiles.** Add a device =
  add/tune a YAML file, no Rust change (per `plan.md` §4.2).
- **Firmware reads hardware directly** through `gateway.rs`/`scanner.rs`
  (PR #72 + PR #73); it does not depend on the Pi being up. It shows `—`
  for unreadable/stale data (>5 s) instead of demo data.
- **Generator Start/Stop is LOCKED** in firmware (`GEN_CONTROL_VERIFIED`
  false). Closed on paper in PR #81: no generator register exists over
  Modbus on the RX-12K or Sunon 12 — start/stop is a physical GEN
  dry-contact relay driven by the inverter's own settings menu. No write
  path exists in the gateway.
- **Voice is read-only and fully offline** (Needle + Whisper + Piper,
  "hey jarvis"); the old cloud brain was deleted in PR #60.

## 5. Source-of-truth status — what is landed vs in progress

| Claim | Status |
|---|---|
| `edge/profiles/*.yaml` is canonical for the **daemon** | ✅ Landed, in use by `opensolar-drivers`. |
| Firmware `.rs` tables generated from YAML | ✅ **Landed.** `firmware/esp32/profiles/build.rs` generates the panel tables/profiles/charge tables from `edge/profiles/`; `common` brand modules keep only models/quirks/docs. Parity with the hand-maintained tables was proven by a byte-identical canonical dump (6,399 lines) before the switch. Panel-vs-daemon differences are declared in the YAML `panel_*` firmware fields. |
| Phase 2 shared-profiles work | ✅ **Landed (PR #77, main `a4a56b4`; codegen completed after).** YAML is canonical for daemon and firmware: 39 files (23 batteries, 15 inverters, 1 meter), all tracked. |
| Folder rename `open-solar-esp32-slint` → `esp32` | ✅ Landed (PR #75, main `2d5f4b8`). |
| Gateway wiring (PR #73, main `cfb9451`) | ✅ Landed. |
| Battery profiles / scanner / gateway (PR #72) | ✅ Landed. |
| Audit remediation Phases 0.1–3.2 (PRs #152–#164) | ✅ Landed on main `aa3aa4a`. Phase 3.3 (this refresh) aligns versions, de-hardcodes lavapipe paths, regenerates this map, adds alerts/sim/oscli tests, and refreshes the simulator register maps against the YAML profiles. |
| Simulator register maps | ✅ `simulators/opensolar-sim` writes only profile `field` addresses/scales (RX-12K SAJ, Sunon 12 Sumry, EG4 Luxpower, Lithi2-16 BMS); unit tests pin the addresses. Still a simulator — hardware unverified. |
| Held Dependabot majors | ⏸ #130/#131/#133 (release actions) stay held until they can be tested on a tag build. |

## 6. Surprises found while surveying

1. **Panel view ≠ daemon view, declared in YAML.** The daemon polls some
   batteries directly (EG4 LL-S, Pylontech: `unverified_map` + metrics)
   while the panel reads them via the paired inverter; Enphase/SolarEdge
   are `via_inverter` for the daemon but `documented` SunSpec on the
   panel. The `panel_*` firmware fields carry both statements — check
   them before assuming `support:` is what the panel compiles.
2. **Layouts have one home.** `pi-native-egui/layouts/` holds the 20
   LCARS screens; the web copy and renderer were deleted Dec 12, 2026.
   The chrome inside each screen is generated from
   `layouts/shared-chrome.json` by `layouts/generate-chrome.mjs`, with
   stale-copy checks in both test suites.
3. **Build-artifact directories live in the tree** (`target/` at root and
   inside `common/`, `common/model/`, `slint/`, `agc/`, `crowpanel/`,
   `pi-native/`, `pi-native-egui/`) — regenerable, but they bulk up the
   checkout.
4. **`firmware/reference/` holds a single file** (`gui-preview.html`) —
   thin for a "reference" folder; *unverified* whether more was expected.
5. **License split is easy to miss:** edge/daemon code is Apache-2.0, but
   the firmware crates (`common/model`, `profiles`, and the variant crates)
   are GPL-3.0-only.
