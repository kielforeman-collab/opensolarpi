# OpenSolarPi — Source Map

> Surveyed 2026-12-10 from the VM clone `~/workspace/opensolarpi`, main head
> `cfb9451` (merge of PR #73, gateway wiring). Every folder listed below was
> checked to exist; counts were counted, not guessed. Anything marked
> *unverified* was not checked.
>
> **Rename landed:** the firmware folder was renamed from
> `firmware/open-solar-esp32/` to `firmware/esp32/` in PR #75 (main
> `2d5f4b8`). All paths below use the new name. Crate/package names
> (`open-solar-esp32-*`) were not renamed and still carry the old prefix.

> **Refreshed 2026-12-10** to main head `d957109` (merge of PR #80):
> Phase 2 shared profiles landed (PR #77, main `a4a56b4`); the profiles
> crate is now tracked; crate counts re-checked; the stale `.deb` packaging
> notes and the firmware `PLAN.md` header are fixed in the same pass.
> Layout drift re-verified: still 4 of 20 identical.
>
> **Refreshed again 2026-12-11** for PR #81 (documented register maps,
> main `1c23ab8`): Sunon 12 profile + Deye firmware table added, gateway
> decoding landed, generator question closed on paper (dry-contact relay,
> no Modbus register). Counts below re-checked against that tree.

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
| `docs/` | `WIRING.md` (hardware wiring), `auth.md` (passwordless owner auth, CNSA 2.0), `backend-setup-ease-plan.md`, `voice-ai-plan.md`, `source-map.md` (this file). |
| `tools/` | Screenshot helpers (`egui-*.sh`, `web-shots`), `fake-metrics.py`. |
| `layouts/` | `shared-nav.json` — single source of truth for the LCARS nav button-group in all 20 layout screens; `generate-nav.mjs` stamps it into both layout homes (`--check` fails on stale copies). |
| `.github/workflows/` | Single workflow: `ci-and-release.yml`. |
| `dist/` | Build output (**gitignored**, regenerable) — Fedora RPMs, Pi image tarballs, `.deb` trees. |
| `target/` (+ per-crate `target/` dirs) | Cargo build artifacts, regenerable. |

## 1. `edge/` — the Pi daemon

### 1.1 `edge/profiles/` — ⭐ SOURCE OF TRUTH for device profiles

Canonical YAML register maps. **39 YAML files total, counted:**
`batteries/` 23, `inverters/` 15, `meters/` 1 (`shelly_pro_3em_modbus.yaml`).

- `inverters/` — RX-12K (SAJ H2), EG4 12000XP / 18KPV, Deye/SunSynk/Sol-Ark,
  Growatt, GoodWe, Solis, Victron Venus, Voltronic, epever, Midnite Classic,
  SRNE, + SunSpec common. Schneider Conext XW landed in PR #77; RUiXU
  Sunon 12 (Deye SG01LP1 proxy, flagged inferred) landed in PR #81.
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
| `opensolar-core` | Daemon core: config, state, profile loading (`profile.rs`) | 10 rs files |
| `opensolar-hal` | Hardware abstraction: bus arbitrator, transports (USB-RS485 / Waveshare TCP / CAN / BLE / sniffer) | 5 |
| `opensolar-drivers` | Declarative YAML Modbus engine + native protocol drivers (`yaml_driver.rs`, `registry.rs`, `write_pipeline.rs`) | 5 |
| `opensolar-storage` | SQLite WAL + Gorilla TSDB, SD-safe | 1 |
| `opensolar-mqtt` | Embedded Mosquitto broker config + Home Assistant discovery | 1 |
| `opensolar-api` | HTTP/WebSocket API (axum) the web UI and GUIs talk to | 19 |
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

`firmware/esp32/`.
`PLAN.md` is the implementation plan (review draft, Dec 8, 2026; header
updated Dec 10, 2026) — the firmware below is built and running.

| Path | What it is |
|---|---|
| `common/` | Shared library crate used by all three variants: `gateway.rs` (1,252 lines — Modbus gateway + `GatewayView`, decodes solar / per-string PV / load / AC / inverter temp since PR #81), `scanner.rs` (627 — read-only Modbus scanner), `modbus.rs` (frame helpers + `UartIo` trait), `fb.rs` (framebuffer), `font.rs`, `dsi.rs` (DSI driver), `touch.rs` (GT911), `cpu.rs`, `demo.rs`, `selection.rs` (brand picker: installed inverter/battery registry keys, NVS-persisted, default ruixu/ruixu), `batteries/` (20 brand modules — models/quirks/docs only; tables generated, see `profiles/`), `inverters/` (5 brand modules: deye, eg4, ruixu, schneider, victron). |
| `common/model/` | Standalone `open-solar-esp32-model` crate — the shared telemetry model (`SystemState`, staleness gating). |
| `profiles/` | ✅ **Generated profile crate.** `build.rs` generates the panel register tables, profiles, support levels, charge tables and the battery + inverter picker registries (`panel_battery_order` / `panel_inverter_order`) from `edge/profiles/*.yaml` (the `panel_*` firmware fields declare where the panel view differs from the daemon's). `common` re-exports them; no hand-maintained tables remain. |
| `esp32-p4/muse/` | Main Slint GUI (ESP32-P4, 10.1" DSI 1280×800). `src/` (main, lib, modbus, network, platform, ui_glue, chirp), `simulator/` (host simulator subcrate, `--live` flag), `ui/`, `assets/`, `build.sh`, `flash.sh`, `sdkconfig.defaults`. |
| `esp32-p4/agc/` | Green wireframe / AGC variant (no Slint, direct-draw). `src/` (main, screens, crow_screens, crow_theme, font, modbus). |
| `esp32-s3/crowpanel/` | Elecrow CrowPanel ESP32-S3 clean-room UI (800×480 RGB). `src/` (main, display, fb, font, screens, theme, modbus), `partitions.csv`. Also the 480×320 small-panel target (`--features panel-480x320`): `screens_small.rs` essentials layout + `display_small.rs` SPI ILI9488-class driver, board SKU/pinout UNVERIFIED; `build.sh` builds both S3 images. |
| `reference/` | `gui-preview.html` only. |

The three variants share `common/` + `common/model/`; each keeps its own
display driver, font, and UI. The P4 variants talk to two RS485 buses
(inverter UART + pack BMS UART); CrowPanel has one shared bus by design.

## 3. User interfaces

| Path | What it is |
|---|---|
| `web/src/` | Svelte 5 PWA. `App.svelte`, `lib/` — `api.ts`, `connection.ts`, `detection.ts`, `onboarding.ts`, `voice.ts`, `themes/` (Default light / Dark + LCARS family; switcher in Settings only), 28 components, **20 LCARS layout JSONs** in `lib/layouts/` — dev-only preview behind `?layout=1` (no sidebar toggle; renderer + JSONs dynamically imported, out of the initial bundle). Served by the daemon on :8080. Settings is 8 groups in setup order (System, Devices, Power, Safety, Alerts, Connections, Display & Voice, Security — `lib/settingsGroups.ts`); grid-tied time-of-use editing is `TariffEditor.svelte` under Power → Grid-Tied, US 1:1 net metering dropped (backend field retained). First boot (`lib/firstBoot.ts` step logic, `FirstBootShell.svelte` clean-room shell with Picard LCARS toggle): `/setup` QR pair screen (no admin-password or Tailscale panels) → wizard Pair → Secure (OS/hotspot defaults, device-token authorised) → Wi-Fi only when SoftAP/no network → Install app → Tailscale (skippable, honest account copy) → inverter/battery detection → generator yes/no only → confirm → live; claim code/QR rotate every 10 minutes while unclaimed (daemon `setup.rs`). Mobile (≤900px, `lib/mobileNav.ts`): bottom bar with Overview/Energy/Devices/Controls + hamburger drawer holding the full menu and the lock/notifications/admin rows, one-row title bar with no chat/voice icon, Overview as Flow/Battery/System/Log swipe pages; desktop keeps the sidebar, embedded screens have no bottom bar. |
| `mobile/` | Capacitor app: `src/native-bridge.ts`, `src/onboarding/`, `widgets/` (android/ios). |
| `pi-native/` | Slint native app: `src/` (main, api, settings, sound), `ui/appwindow.slint`. Excluded from the root workspace. |
| `pi-native-egui/` | egui native app: `src/` (main, api, app_core, auth, chat, daemon, first_run, layout*, lcars, lcars_widgets, mockup, sample, settings, settings_view, sound, views, warp), `layouts/` — **20 LCARS JSONs**, `assets/` (fonts, Starfleet emblem). |

⚠️ **Layout duplication:** `web/src/lib/layouts/` and
`pi-native-egui/layouts/` hold the same 20 filenames as two copies of the
same screens. All 20 are byte-identical (reconciled Dec 11, 2026 — 15
settings files differed only by a formatting artifact in the web copy, and
the web devices screen was missing the CPU USE row the egui copy had). A
test in `pi-native-egui/src/layout.rs`
(`web_layout_copies_match_embedded`) fails if they drift apart again. Edit
both copies, or neither. No single source of truth for whole layouts
exists yet — but the nav button-group inside every screen does have one:
`layouts/shared-nav.json`, stamped into all 40 files by
`layouts/generate-nav.mjs` (Dec 11, 2026). To change nav: edit
`layouts/shared-nav.json`, run `node layouts/generate-nav.mjs`, commit
the result. Never hand-edit a stamped nav copy — the egui
(`nav_matches_shared_definition`) and web (`layout-nav.test.mjs`) suites
fail on stale copies. Nav labels are routing keys (web
`LayoutRenderer.svelte`, egui `layout_render.rs` map label → view), so a
rename updates those maps too. ESP firmware does not consume these
layouts; its drawer/nav is independent direct-draw Rust.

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
| Folder rename `open-solar-esp32` → `esp32` | ✅ Landed (PR #75, main `2d5f4b8`). |
| Gateway wiring (PR #73, main `cfb9451`) | ✅ Landed. |
| Battery profiles / scanner / gateway (PR #72) | ✅ Landed. |

## 6. Surprises found while surveying

1. **Panel view ≠ daemon view, declared in YAML.** The daemon polls some
   batteries directly (EG4 LL-S, Pylontech: `unverified_map` + metrics)
   while the panel reads them via the paired inverter; Enphase/SolarEdge
   are `via_inverter` for the daemon but `documented` SunSpec on the
   panel. The `panel_*` firmware fields carry both statements — check
   them before assuming `support:` is what the panel compiles.
2. **Layout duplication.** `web/src/lib/layouts/` vs
   `pi-native-egui/layouts/`: same 20 filenames, all 20 byte-identical
   since the Dec 11, 2026 reconciliation, guarded by the
   `web_layout_copies_match_embedded` test. Two copies of the same screens
   are still being maintained separately — a single source of truth for
   whole layouts does not exist yet. The nav button-group inside each
   screen is the exception: generated from `layouts/shared-nav.json` by
   `layouts/generate-nav.mjs`, with stale-copy checks in both test
   suites.
3. **Build-artifact directories live in the tree** (`target/` at root and
   inside `common/`, `common/model/`, `muse/`, `agc/`, `crowpanel/`,
   `pi-native/`, `pi-native-egui/`) — regenerable, but they bulk up the
   checkout.
4. **`firmware/reference/` holds a single file** (`gui-preview.html`) —
   thin for a "reference" folder; *unverified* whether more was expected.
5. **License split is easy to miss:** edge/daemon code is Apache-2.0, but
   the firmware crates (`common/model`, `profiles`, and the variant crates)
   are GPL-3.0-only.
