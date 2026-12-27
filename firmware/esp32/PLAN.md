# OpenSolarPi ESP32 — Implementation Plan (REVIEW DRAFT)

**Status:** Draft for review, Dec 8, 2026 — **updated Dec 10, 2026:** the
firmware this plan describes now exists and runs. Three variants build, pass
host tests, and boot in the emulator: `slint` (P4 Slint), `agc` (P4 wireframe),
and `crowpanel` (S3). No hardware is in hand yet, so nothing in this plan has
been tested on the real board or display, and the live Modbus scan / register
verification is still open.

**What this is:** a single-purpose touchscreen monitor for the OpenSolarPi solar
setup. It reads the RUiXU RX-12K inverter and the 10-pack battery bus over two
galvanically isolated RS485 channels and shows the system on a 10.1-inch panel.
It does not replace the Pi daemon; it is a wall/panel display for it. It talks
to the inverter and battery bus directly — it does not depend on the Pi being up
to show live readings (network features such as OTA are the exception; see §9).

**Naming:** Kiel named this "open solar ESP32" and asked for that as the
subfolder name in the repo. This plan lives at
`firmware/esp32/PLAN.md`. There was no `firmware/` directory in the
repo before this — top-level component dirs are `edge/`, `web/`, `cli/`,
`pi-native/`, `pi-native-egui/`, `simulators/`, etc. — so this creates a new
top-level `firmware/` directory for firmware projects, with this project as its
first subfolder. The other plans (`docs/voice-ai-plan.md`,
`docs/backend-setup-ease-plan.md`) live in `docs/` because they describe work
inside existing code; this one seeds a new code location, so it lives with the
code it will describe.

**How to read the honesty markers in this document:**
- **Decided** — Kiel decided it on the Dec 7, 2026 call, or it follows from a
  decision he made.
- **Estimate** — a number given as a target, not a measurement. Nothing here has
  been measured on hardware.
- **Unverified** — a claim from web research or from a conversation, not checked
  against the actual board, display, or hardware. Every unverified claim is
  listed again in §10 as an open question with who resolves it.
- **Assumption** — something this plan had to assume to be writable. Assumptions
  are listed again in §11 for Kiel/Gemini to confirm or correct.

## 1. Goals and non-goals

### Goals
1. A panel that shows solar, battery, inverter, home load, and generator state
   at a glance, readable from across a room, matching the preview Kiel reviewed
   (`light-monitor-gui-preview`, "OpenSolarPi ESP32") in layout and behaviour.
2. Fixed layout, no scrolling, on a 1280×800 landscape panel, degrading
   gracefully to essentials-only at 640×480.
3. Generator start/stop available on the panel, but **locked until the Modbus
   link and register mapping are verified by a live scan** (§7).
4. Tight code: low memory, fast boot, no wasted work. Kiel's words: "make sure
   you write tight code."
5. Hardwired only. Ethernet + PoE. No Wi-Fi, no Bluetooth — the chosen board
   has no radio anyway.
6. Install is "flash and go" (Kiel, Dec 8): the repo ships a prebuilt `.bin`
   plus a one-command flash script (`espflash`), so installing the firmware
   needs NO ESP-IDF download and no toolchain — just the file, a USB cable,
   and one command. Rebuilding from source is a separate path: one setup
   script fetches the pinned ESP-IDF v5.5.x + Rust toolchain automatically.
   ESP-IDF itself is NOT vendored in the repo (far too big); only the exact
   version is pinned.

### Non-goals
- This is not the Pi daemon, not a replacement for it, and not a web app. No
  browser, no Linux, no desktop OS on the panel.
- No cloud anything. No accounts, no telemetry out.
- No battery/inverter control beyond generator start/stop and the auto-start
  thresholds in §7. No settings writes to the inverter until a Modbus scan
  proves the registers exist and are safe to write.
- No hardware ordering. Kiel buys the board and display himself; this plan
  assumes nothing about delivery dates.

### Head-to-head arrangement (Kiel, Dec 8)
- This plan is the **shared brief**. Both implementations build from this
  exact document — same hardware, same toolchain, same layout rules, same
  constraints.
- Wintermute (Muse) implements it in `slint/` (the folder was `muse/`
  during the Dec 8 race; renamed to `slint` Dec 12, Kiel). Gemini takes this same plan
  and implements it in `gemini/`. Neither touches the other's folder, and
  neither touches anything outside `firmware/esp32/`.
- **No cheating.** Neither implementation may look in the other's folder —
  no reading, copying, or peeking at the other one's code until Kiel
  compares them.
- Both must match the GUI exactly per `reference/gui-preview.html` and §6,
  and both must meet the "flash and go" install goal (goal 6 above).
- Kiel compares the two when both are done. Tightest code wins: smallest
  memory footprint, fastest boot, cleanest structure, fewest workarounds —
  while meeting the spec.

## 2. Hardware

### Decided
- **Board:** Waveshare ESP32-P4 ETH PoE high-performance development board.
  Kiel's pick, Dec 7, 2026: "I like the wave share ESP32 P4 ETH POE high
  performance development board on Amazon for $40.99. With free Prime
  shipping." Kiel buys it.
- **Display:** Waveshare 10.1-inch MIPI-DSI capacitive touch display,
  800×1280 portrait, used as 1280×800 landscape. Kiel buys it.
- **System it monitors:** RUiXU RX-12K inverter (SAJ H2), 10 × RX-LFP48100
  packs, 51.2 kWh bank, 1,000 Ah at 51.2 V, stand-alone off-grid, generator
  backup. Terminology: "generator", never "sub generator".

### Board facts (from web research — unverified against the exact unit)
- ESP32-P4NRW32, dual-core RISC-V up to 360 MHz, plus a low-power RISC-V core.
- 32 MB PSRAM in package, 32 MB NOR flash, 768 KB HP L2 SRAM.
- 100 Mbps RJ45 Ethernet; PoE module included on PoE variants; power by USB
  Type-C or PoE.
- Display interface: 2-lane MIPI-DSI, 22-pin, 0.5 mm pitch; DSI displays
  5–10.1 inches.
- MIPI-CSI camera interface, USB 2.0 OTG HS, TF card slot, microphone/speaker
  interface, 2×20 headers exposing roughly 27–28 GPIOs depending on variant.
- No Wi-Fi/Bluetooth on the base board (a separate WIFI6 variant uses an
  ESP32-C6 co-processor; Kiel's board was not verified to be that variant, and
  the plan does not want the radio anyway).

### Electrical safety rule (decided, non-negotiable)
- The 51.2 V battery track **never connects to the monitor**. Only galvanically
  isolated RS485 A/B signals cross the barrier: one isolated channel to the
  inverter, one isolated channel to the pack bus. The monitor is powered by
  PoE / USB-C only.
- Two RS485 transceivers with isolation (e.g. isolated RS485 modules) are
  required hardware, in addition to the board and display. **Unverified:**
  exact transceiver part and wiring — the physical schematic artifact
  (`lite-monitor-physical-hardware-schematic`) is ESP32-S3/Wi-Fi based and
  predates this board; it must be redrawn for the ESP32-P4 + DSI + PoE +
  isolated RS485 before it is used for this build. Kiel's schematic/build
  request is on hold pending his go-ahead (see §11).

### Hardware verification checklist (do before writing pin-specific code)
- [ ] Exact board SKU/variant confirmed from the Waveshare listing or the
      board itself. Candidates seen in research (unverified):
      ESP32-P4-POE-ETH-KIT-B (SKU 32090), ESP32-P4-POE-ETH-NH (SKU 34247).
      Do not assume either one.
- [ ] Exact display SKU, touch controller, and backlight/control wiring
      confirmed. (Touch controller identity was never verified.)
- [ ] Chip revision on the board read out (see §10: firmware for P4 rev ≥ v3.0
      is reportedly not binary-compatible with older samples).
- [ ] DSI panel confirmed MIPI-DSI, not parallel RGB — an RGB panel will not
      plug into this board.
- [ ] Isolated RS485 transceiver parts picked and their wiring confirmed.
- [ ] Speaker present for the tap chirp (§6)? The board has a speaker
      interface; whether a speaker is fitted on the dev board is unverified.
      If no speaker, the chirp is dropped or needs an added part (decision,
      §11).

### Small panel target: 480×320 ESP32-S3 (Dec 11, 2026)

Kiel directed making the cheap ~4-inch ESP32-S3 capacitive-touch
480×320 IPS class (~$29 Alibaba class) a real firmware target. The
purpose-built renders were approved the same day; the layout is now
native code, not a render:

- **Where:** the CrowPanel crate, `--features panel-480x320`.
  `src/screens_small.rs` is the essentials layout (battery SoC hero +
  solar/home/generator rows, detail behind the hamburger drawer, no
  bottom tab bar, five pack rows/page with 150×56 PREV/NEXT pills,
  DEVICES brand rows with honesty tags, generator locked). Same
  model/gateway/atlas/themes as the 800×480 build — no data-path
  change. `build.sh` builds both S3 images
  (`open-solar-esp32-crowpanel.bin`,
  `open-solar-esp32-smallpanel-480x320.bin`), so
  `./build.sh --firmware` covers it.
- **Driver UNVERIFIED:** no exact board SKU named yet.
  `src/display_small.rs` is the only board-specific piece: SPI
  ILI9488-class (the most common documented option for this panel
  class; ST7796/RGB boards would swap this one module), placeholder
  pinout SCLK 12 / MOSI 11 / CS 10 / DC 9 / RST 8 / BL 2, MADCTL
  landscape 0x28, 20 MHz SPI. Touch assumes GT911 on GPIO19/20
  (FT6236-class is the other common option). **Confirm SKU,
  controller, pinout, orientation/BGR, and touch before flashing.**
  Nothing has run on hardware.

## 3. Toolchain decision

### Decided: ESP-IDF v5.5.x + std Rust + Slint

Kiel approved this stack on the Dec 7, 2026 call after a pros/cons rundown:
"ESP IDF and Slint, I guess. You think that's the best choice?" — "Good."

- **ESP-IDF v5.5.x** (pin the exact patch release when the project is created;
  research pointed at v5.5.5, July 2026 — **unverified** against what is
  current when the build starts). ESP-IDF is Espressif's official C framework:
  FreeRTOS kernel plus first-party drivers (Ethernet, MIPI-DSI via `esp_lcd`,
  UART/RS485, OTA, NVS settings storage) and the TCP/IP stack.
- **std Rust** on top (`esp-idf-hal` / `esp-idf-svc` crates), target
  `riscv32imafc-esp-espidf` (Tier 3: nightly + `-Zbuild-std` + `ldproxy`).
  Application code is Rust; the framework underneath is C.
- **Slint** for the UI, as an ESP-IDF component (v1.17.1 in research).
  Declarative `.slint` markup, Rust-first, software renderer with partial
  redraw. Slint is already used in OpenSolarPi's Pi app (`pi-native`), so UI
  thinking and the LCARS-esque design language carry over.

### Why this stack (pros)
- It is the only combination where every pillar — Ethernet, MIPI-DSI display,
  RS485/UART, OTA, and the GUI — is released and proven on the P4 today.
- FreeRTOS itself is small. The kernel is about 5–10 KB of flash; the
  scheduler takes roughly 250 bytes of RAM; each task adds about 64 bytes plus
  its own stack. Budget for this firmware: **~20–30 KB of RAM for the kernel
  plus a handful of tasks** (estimate). Against 768 KB internal SRAM and 32 MB
  PSRAM, that is a rounding error. The framebuffer alone is ~2 MB (see §5).
- The bigger cost is ESP-IDF as a whole, not FreeRTOS: a minimal IDF app is a
  couple of hundred KB of flash and tens of KB of DRAM before application code
  runs (estimate — the exact figure depends on which drivers are enabled).
  Kiel's response on the call: "tens of kilobytes is nothing."
- What that buys: every driver already written and tested by Espressif.
  Bare metal would mean writing or porting Ethernet, DSI, RS485, and OTA
  drivers by hand.
- Espressif demoed Rust + Slint on the P4 at 55 fps using the PPA pixel
  accelerator. P4 users of the Slint ESP-IDF component exist.
- The P4 has no radio, so there are no closed Wi-Fi/Bluetooth blobs anywhere
  in this stack — the IDF layer is all-source (Apache-2.0) plus mask ROM.
  That matters to Kiel's open-firmware preference.

### Cons and honest caveats
- **Rust on top of a big C framework.** The application is Rust, but it
  inherits ESP-IDF's behaviours, limitations, and bugs. A bug in a C driver is
  a C bug; Rust's safety guarantees stop at the FFI boundary.
- **Slint licence.** Slint is GPLv3, and the royalty-free licence excludes
  embedded systems — shipping this on the panel under the free licence means
  GPLv3 obligations (source disclosure) unless a commercial licence is bought.
  Decision needed (§11). This project is open-source (OpenSolarPi is public),
  so GPLv3 is likely acceptable, but it is Kiel's call, not an assumption.
- **Secure boot.** ECDSA secure boot is broken at the ROM level on all
  shipping P4 silicon (advisory AR2026-006, July 2026): invalid signatures are
  accepted, no software fix. Use **RSA-3072** for secure boot / OTA signing
  instead (also faster: ~15 ms vs ~61 ms per research). Decision needed (§11).
- **Tier 3 Rust target.** The ESP-IDF Rust target needs nightly Rust,
  `-Zbuild-std`, and `ldproxy`. The build is more fragile than a stable-Rust
  build; pin the toolchain in `rust-toolchain.toml` and record the exact
  versions that build.

### Alternatives considered and why not

| Option | What it is | Why not (for this project, now) |
|---|---|---|
| esp-hal bare metal (no_std) + Embassy | Pure Rust HAL, no C, no RTOS; async tasks on one stack; tightest, fastest boot; P4 is RISC-V so plain stable Rust works | As of Aug 2026 research, P4 support was main-branch only — no crates.io release included it; first P4-capable release milestoned ~Aug 25, 2026. Support targeted chip rev v3.x while the Waveshare board ships rev v1.3 silicon (excluded). MIPI-DSI driver partial with no PPA acceleration; no ADC/LEDC/RMT/MCPWM/camera/ULP; PSRAM stub. API-unstable, example-free. Revisit if esp-hal P4 support matures and the board's rev is supported — but do not start here. |
| LVGL (C) | Most widely used embedded GUI; first-class C on P4 (EV BSP: LVGL 9.4, ~64 fps); huge widget set; MIT licence | First-class in C only. Rust bindings `lvgl` 0.6.2 are stuck at LVGL 8.3, unmaintained since 2023. A newer `lvgl-rust-sys` 0.3.1 tracks LVGL 9.6, but it is raw unsafe FFI with a safe wrapper still young — and C-callback ownership traps (use-after-free) have been demonstrated in wrappers of this kind. Using LVGL means writing the UI in C or fighting bindings; it breaks the all-Rust application plan. |
| embedded-graphics (pure Rust) | Tiny pure-Rust drawing library, no_std; a P4 DSI backend exists with PPA acceleration | It is a drawing library, not a UI framework: no widgets, no layout, no touch handling. Every button, slider, and screen would be hand-rolled. Best as a rendering layer under something else, not as the UI stack for six screens. |
| Slint on bare metal (esp-hal) | Slint's no_std MCU backend | Board support for the no_std Rust backend is ESP32-S3-only in the docs; on the P4, Slint goes through the ESP-IDF component. So this is the IDF route anyway. |

### Sources for the claims above
- ESP32-P4 Rust ecosystem research, Aug 17, 2026 (agent-produced report):
  https://github.com/intnsity/notyas/blob/HEAD/docs/archive/research/rust-esp32p4.md
- Slint embedded docs (ESP32 section, ESP-IDF component, P4 notes):
  https://docs.slint.dev/latest/docs/slint/guide/platforms/embedded/
- Slint ESP-IDF troubleshooting (MIPI-DSI default, panel types):
  https://docs.slint.dev/latest/docs/cpp/mcu/esp-idf/troubleshoot/
- FreeRTOS memory FAQ (kernel ~5–10 KB flash, ~236 bytes scheduler RAM,
  ~64 bytes per task + stack):
  http://www.openrtos.org/FAQMem.html
- Espressif Rust+Slint P4 demo at 55 fps (Embedded World 2025) and P4 GUI
  coverage: https://www.electromaker.io/blog/article/inside-the-esp32-p4-usb-gui-and-rust-support

All of these are research findings as of the dates shown, not tests run by
this project. Re-verify the version numbers (IDF, Slint component, esp-idf-*
crates) when the project is created — they will have moved.

## 4. Architecture

### Task layout (FreeRTOS tasks; stack sizes to be tuned by measurement)
- **UI task** — runs the Slint event loop and renders. Highest priority for
  responsiveness; rendering is partial-redraw (only changed regions).
- **Modbus poll task (inverter)** — polls the RX-12K over isolated RS485 #1
  on a fixed interval (interval TBD in implementation; 1 s is a reasonable
  starting assumption — **assumption**, confirm in review).
- **Modbus poll task (pack bus)** — polls the master pack over isolated
  RS485 #2; per-pack SOC/voltage/temperature/cycles.
- **Network task** — Ethernet link management, DHCP client or static config,
  OTA check/apply when implemented (§9).
- **Input task** — touch events into Slint; on-screen keypad handling.
- **Housekeeping** — CPU-meter sampling (FreeRTOS run-time stats), clock,
  staleness watchdog (see below).

### Data flow
```
RX-12K ──isolated RS485 #1──┐
                             ├─→ Modbus poll tasks → shared state (mutex-guarded, timestamped)
RX-LFP48100 bus ──RS485 #2──┘          ↓
                                        Slint UI (6 screens, §6)
                                        ↓
                              Ethernet (PoE) → daemon / OTA (when implemented)
```
- **Staleness rule (carried over from the voice plan's rule):** every reading
  carries a timestamp. If the poller has not updated a value recently, the UI
  shows stale/"—", never a frozen number presented as live. A dead poller must
  never look like a healthy system — this is the same failure mode as the
  telemetry-loss risk already recorded for the main system.
- **No settings are written to the inverter or packs** until the Modbus scan
  (§8, Phase 3) proves the registers exist and are safe. Generator start/stop
  is the only write, and only after the scan (§7).
- **51.2 V isolation:** see §2. The RS485 channels are the only electrical
  path to the power system, and they are isolated.

### Display and touch
- MIPI-DSI 2-lane via `esp_lcd`, driven by the Slint ESP-IDF component.
  Framebuffer in PSRAM (§5). Backlight control via the display's documented
  wiring — **unverified** until the display SKU is confirmed (§2 checklist).
- Touch: capacitive, via the display's touch controller over I2C —
  controller identity **unverified** (§2 checklist). Touch feeds Slint input
  events; the on-screen keypad (§6) is the primary text entry method.
- Fixed resolution: **1280×800 landscape**. No dynamic resizing in firmware.
  The 640×480 mode in §6 is a degraded layout for a smaller panel or a
  fallback, not a second resolution the firmware switches to at runtime —
  confirm in review (§11).

### Networking
- Ethernet 100 Mbps, PoE-powered (P4 variants slint/agc). DHCP **on
  by default**; static IP/mask/gateway/DNS fields on the NETWORK
  screen; on-screen numeric keypad for entry; link status and
  current IP shown. Edits save to NVS and apply on reboot.
- No Wi-Fi, no Bluetooth, no access point on the P4 — nothing to
  configure for radio because there is none. (The S3 CrowPanel
  variant is the exception: Wi-Fi station only, joining the house
  LAN as a client, still no access point.)
- MQTT telemetry publishing and OTA check/install are wired into
  every variant (Dec 12, `MQTT.md` / `OTA.md`), configured on the
  same NETWORK screens. UNVERIFIED on hardware.
- Network settings persist in NVS (ESP-IDF non-volatile storage), along with
  generator thresholds (§7) and theme/sound preferences.

### Settings persistence
- NVS for: network config (DHCP on/off, static IP/mask/gateway/DNS),
  generator auto-start/stop percentages and minimum run hours, sound on/off,
  light/dark theme. Defaults are the preview defaults (§6/§7). No first-boot
  wizard in scope for v1 — "flash and go" apart from these settings, per
  Kiel's direction.
- Brand selection (landed): the installed inverter/battery brands are
  picked in Settings (tap the INVERTER / BATTERY row to cycle the
  generated registry — designed-for brands first, honest stubs after,
  each row showing its support tag) and persist in NVS
  (`inv_brand` / `batt_brand`, namespace `osp32`, all three variants).
  Default ruixu/ruixu, the reference install. Changing a brand rebuilds
  the poll plan, clears readings, and re-probes; slave IDs stay 1/2.
  A stub brand polls one probe slot and decodes nothing; a
  via-inverter battery polls no pack slots; a no-RTU (Modbus TCP)
  inverter shows "—" until a TCP transport exists. UART baud is set
  at channel creation, so a different-baud brand applies fully on
  reboot. Generator stays locked regardless of brand.

### Phase 2.3 shared crates + poll thread (Dec 27, 2026, audit §2.7/§3.2.4)
- **`common-ui`** (`open-solar-esp32-common-ui`): theme palettes (was
  byte-identical in crowpanel + agc; both files are now re-export
  shims, nothing deleted) and panel/touch geometry. The AGC 800x480
  build's hardcoded 1280x800 GT911 scaling is fixed by deriving the
  touch range from the actual panel.
- **`common-net`** (`open-solar-esp32-common-net`): the double-buffered
  snapshot channel. AGC and CrowPanel now poll Modbus on a dedicated
  thread like Slint always did — boot scan, brand re-probe, baud
  switch and every 500 ms bus timeout are off the touch loop; the UI
  applies the newest snapshot and ignores pre-brand-change ones by
  generation tag.
- **S3 display**: SRAM bounce buffers enabled (10 scanlines x2 =
  32 KB); double-buffering kept (dropping a driver framebuffer would
  tear — esp_lcd has no get-framebuffer call). UNVERIFIED on hardware.
- **OTA**: manifest RSA-3072 verify runs through ESP-IDF mbedTLS on
  device (pure-Rust `rsa` is host-only now, pinned by the openssl
  vector tests); the OTA thread spawns lazily on the first
  CHECK/INSTALL tap and exits when its queue drains, so no 16 KB
  stack idles. UNVERIFIED on hardware.
- **Slint main stack stays 192 KB**: construction peaks ~109 KB, so
  the audit's 32-48 KB trim target would fault. The firmware logs the
  real high-water headroom after `MainWindow::new`; trim from that
  number once a P4 reports it (Kiel has no P4).
- **Deferred extraction**: the Crow screens/network/keyboard code in
  crowpanel vs agc has diverged by panel size (hi-res native +
  scaled backport vs essentials layout, per-crate baked font atlases).
  Merging it is a rewrite across three panel sizes with no hardware
  to verify on, not an extraction — it stays split until a panel is
  in hand. The genuinely identical pieces (theme, geometry, poll
  channel) are the ones extracted above; gateway/mqtt/ota/wifi/
  netsettings/fb/font-trait were already shared via `common`.

## 5. Memory budget (targets — estimates, not measurements)

| Item | Target | Where | Notes |
|---|---|---|---|
| Internal SRAM total use | under 512 KB, aiming ~350 KB | 768 KB HP SRAM | Includes FreeRTOS + IDF + app + Slint working set. Measure with `idf.py size` and heap stats; tune if over. |
| Full frame 1280×800 RGB565 | ~2 MB | 32 MB PSRAM | 1280 × 800 × 2 bytes = 2,048,000 bytes. Slint partial redraw means the full frame is the buffer, not per-frame work. |
| Partial draw buffers | ~200 KB (reference figure) | SRAM/PSRAM | Reference figure from the earlier estimate; Slint's actual line/partial buffers to be measured once rendering runs. |
| Firmware image | ~2 MB | 32 MB flash | Leaves ample room for OTA second slot + NVS + assets. |
| Fonts | subset only | flash/PSRAM | Ship only the glyphs the UI needs (digits, uppercase labels, %/kW/V/A units). No full font files. |
| History (24 h home-load graph) | 288 samples, 1 per 5 min | PSRAM (small) | Light in PSRAM; sample data in the preview, real sampling in firmware. |

Rules that protect the budget:
- No images, no heavy graphics. Flat colours, pill shapes, bars — the
  LCARS-esque look is drawn, not bitmap.
- No web stack, no JavaScript engine, no browser on the panel. The preview is
  a web page; the firmware re-implements its layout in Slint, it does not run
  the preview.
- Text rendering: Slint software renderer; avoid rotations/scaling (not
  supported by the software renderer) — the design does not need them.
- Measure early: Phase 1 (desktop simulator) and Phase 2 (first flash) both
  report real heap/SRAM numbers against this table; the table is updated with
  measurements, not left as estimates.

## 6. UI specification

Source of truth for layout and behaviour: the preview artifact
`light-monitor-gui-preview` ("OpenSolarPi ESP32"), reviewed with Kiel on the
Dec 7–8, 2026 call. **The preview is a web page with sample readings; its
numbers are not real data and its pixel sizes do not transfer directly.** What
transfers: the screens, the layout rules, the copy, and the interaction rules
below. The firmware UI is a fresh Slint implementation of that design.

### Screens (six)
1. **Power Flow** (main) — Solar top-left, Generator under it on the left,
   inverter centre, Battery right, Home Load beneath. Tapping a card opens its
   detail screen.
2. **Battery** — full-screen pack view: bank totals plus all 10 RX-LFP48100
   packs in two rows of five, each with SOC, voltage, temperature, cycles.
3. **Solar** — four strings in a 2×2 quadrant grid.
4. **Generator** — standby/auto-start summary, locked Start/Stop (§7).
5. **Home Load** — full-screen 24-hour graph (see below).
6. **Settings** — network + generator thresholds + theme/sound, all inline,
   no submenus.

### Layout rules (all decided on the call)
- Design/scale to **800×600 minimum**; the panel is fixed **1280×800
  landscape**. Below 800×600, extra charts drop out and only essentials show
  (worst case **640×480** — verified clean in the preview; the preview's
  fluid web layout is forgiving when resized, the firmware layout is fixed
  sizes per target, so the 640×480 essentials layout is a separate layout to
  implement, not a resize).
- **No scrolling anywhere.** Every screen fits in one view.
- **Big numbers all one font size and aligned.** Solar kW, battery %, home
  load kW, and generator figure share one size on the main screen.
- **RX-12K is the same size as the battery 78%.** The inverter model name
  uses the shared big-number size.
- **Purple Cylon slider** under RX-12K: same height, same size, and same
  vertical level as the green battery bar.
- **Inverter card order:** "Inverter · Off-grid mode · 12 kW" line on top,
  then one row with **RX-12K left, MPPT right**.
- **Grid pylon icon** in the title bar is a status indicator only (green =
  grid power on, grey = no grid voltage — not a toggle) and sits **centred
  over the inverter column**. It stays visible at 640 px too; there is room
  for it and it must not disappear at small sizes.
- **CPU meter in the title bar** (added Dec 7, 2026): small CPU load readout
  (percentage + small bar), same style as the other title-bar items.
  Mechanism TBD in implementation (FreeRTOS run-time stats is the planned
  source — **assumption**).
- Title bar otherwise: hamburger menu top-left (Power Flow / Battery /
  Settings); "OpenSolarPi ESP32"; clock; "System nominal" with green dot;
  sound toggle pill left of the light/dark pill; light/dark pill far right,
  icon-only, not a circle. Bottom nav removed to save vertical space.
- **TNG-style chirp on button taps** (short synthesized tone, no audio files).
  Firmware equivalent needs a speaker — see §2 checklist. If no speaker is
  fitted, this is dropped or needs an added part (decision, §11).
- Light/dark themes. Black background, flat LCARS colours, pill bars/buttons,
  accent side-bars, uppercase labels — "LCARS-esque", not full LCARS.
- Battery card: 10 pack mini deviation bars in two stacks of five (centre
  nominal/green, left under-voltage/yellow, right over-voltage/red); label
  "Packs · voltage off nominal"; legend "◀ UNDER · NOMINAL · OVER ▶" on its
  own line. Nominal 51.2 V sits right of 78%; bank kWh and live voltage in the
  foot line ("51.2 kWh bank · +3.18 kW charging · 53.1 V" is preview sample
  copy — the format transfers, the numbers do not).
- Home Load: mini 24-hour usage curve above the big kW number; tapping opens
  the full-screen 24-hour graph. Graph rules: **no red peak markers** (Kiel:
  "they look kind of funny there"), **24-hour clock axis** (not AM/PM), no
  duplicate peak label (peak already appears at the top). One sample every
  5 minutes, 288 points.
- Generator card on the main screen: mini graph of last run output; generator
  voltage displayed there (controls live only on the Generator screen — start/
  stop buttons must not be on the main screen: too small a target, and
  dangerous to have out there).
- Solar card: four string bars, total and "Today" line below String 4.
- Settings labels uppercase to match main buttons. Sound moved to the title
  bar. Network controls inline on Settings — no submenu, no tap-through.
- "Tap for…" hint lines removed everywhere; cards still tap through to detail
  screens.

### What the preview does NOT settle
- Exact pixel sizes and font sizes for 1280×800 in Slint (the preview is fluid
  web; firmware is fixed). The builder measures from the preview's proportions
  and Kiel reviews on the panel.
- The lock-explanation visibility quirk found in inspection: at 800×600 the
  preview's CSS hid the generator lock note, leaving greyed-out buttons with
  no visible reason. The firmware must show the lock reason at every size
  (see §7) — do not reproduce that bug.

## 7. Generator control & safety

This is the highest-consequence part of the firmware. The rules are strict
and deliberate.

- **Start/Stop buttons live on the Generator screen only**, never on the main
  screen (Kiel: too small a target on a small touchscreen, and dangerous to
  have start/stop out there).
- **Locked until verified.** Both buttons are disabled with the text "Modbus
  link not verified — controls locked" and the note "Start and stop unlock
  once the Modbus connection to the generator is verified. Until then,
  auto-start at 30% SOC stays in charge." The lock reason must be visible at
  every screen size, including 800×600.
- **Unlock condition (all three required):**
  1. A live Modbus scan has verified the link to the generator/inverter.
  2. The register mapping for generator start/stop is recorded in the repo
     (from the scan, not from an unverified source).
  3. The mapping is put into the firmware and the lock is lifted in code.
  The preview's lock is hard-coded with no unlock path — that is correct for
  a preview. The firmware's unlock is a code change gated on (1) and (2), not
  a settings toggle and not a preview edit.
- **Auto-start sliders:** Start 10–50%, default **30%**; Stop 60–100%,
  default **90%**. **Minimum run: whole hours 1–4, default 1.** ("When you
  start the generator, run it for an hour makes sense." — Kiel.) No maximum
  run time; the stop percentage handles it. (A "15 minute increments" remark
  on the call conflicts with the whole-hours rule and may have been a stale
  render — do not implement 15-minute steps without clarification; see §11.)
- **Unverified — the sharpest open question in this plan:** whether the RX-12K
  even exposes a generator-start relay/setpoint. Repo evidence recorded
  earlier says AGS dry-contact plumbing exists with **no dry-contact enable
  register found anywhere in the repo**. Voice-agent speech on the call
  asserted relay/percentage behaviour, but that is not evidence. This needs a
  live hardware scan or a cited vendor specification (§10). **If the scan
  finds no start capability, the Start/Stop buttons stay locked permanently
  and the generator screen becomes monitor-only** — that is a real possible
  outcome of Phase 3, not a failure of it.
- **Proposal (decision, §11):** a confirm step on Start (and on Stop) — a
  second tap to confirm — because generator start is a physical action with
  fuel, noise, and wear consequences. Not decided on the call; proposed here
  for review.
- **Fail-safe:** if the Modbus link drops after being verified, controls
  re-lock and the UI says so. Auto-start behaviour on link loss is a decision
  (§11): the inverter's own auto-start, if any, is the authority — the panel
  must never present itself as the auto-start controller when it cannot reach
  the inverter. (Whether the panel commands auto-start at all, versus only
  displaying the inverter's own thresholds, depends on what the scan finds.)

## 8. Milestones / phases

Work in order. Do not start a phase until the previous one's exit condition
is met. No phase is "done" on self-report alone — each ends with something
Kiel (or Gemini, reviewing) can check.

- **Phase 0 — Plan review (this document).** Exit: Kiel (and Gemini, if
  asked) approve the stack, the folder, and the open questions in §10/§11, or
  correct them. No code is written in this phase.
- **Phase 1 — Desktop Slint simulator.** Slint UI on desktop (same `.slint`
  files the firmware will use) with sample data, so layout can be iterated
  without hardware. Exit: all six screens render at 1280×800 and 640×480
  with the §6 rules holding; memory numbers from the simulator are recorded
  as estimates, not firmware measurements.
- **Phase 2 — First flash.** ESP-IDF + Rust + Slint skeleton on the real
  board: display up, touch responding, Ethernet link up, Settings screen
  editable, sample data on all screens. Exit: boots from PoE, shows all six
  screens, survives a power cycle with settings intact (NVS). No Modbus yet.
- **Phase 3 — Modbus scan.** A scan tool (on the panel or a laptop over the
  same RS485 wiring) reads the RX-12K and the pack bus and records the real
  register map into the repo. Exit: a register-map document with live-read
  values, and a yes/no answer on generator-start capability. This phase can
  change §7 fundamentally — that is its job.
- **Phase 4 — Live data.** Poll tasks live, staleness rule enforced, all six
  screens on real readings. Exit: readings on the panel match the Pi daemon's
  readings for the same system within polling skew, over a sustained run.
- **Phase 5 — Generator enable (only if Phase 3 says yes).** Register mapping
  in code, lock lifted, Start/Stop working against the real inverter, with
  the confirm step if §11 approves it. Exit: a supervised start and stop from
  the panel, with the lock re-engaging on link loss demonstrated.
- **Phase 6 — Field test.** Panel installed on the real system for a soak
  period (duration Kiel's call). Exit: no crashes, no frozen readings, no
  memory growth over the soak; issues logged and fixed or listed.

## 9. OTA and updates (decided Dec 12, 2026)

Full design: `OTA.md`. Summary:

- **Decided (Kiel, Dec 12, 2026): network OTA served from the Pi
  daemon**, USB `espflash` as fallback. The panel GETs
  `http://{daemon_host}:8080/api/v1/firmware/{variant}/manifest.json`
  then `.../firmware.bin` (variants `slint-p4`, `agc-p4`,
  `crowpanel-s3`, `crowpanel-s3-small`). The daemon host is a panel
  setting (NVS `ota_host`, separate from the MQTT broker host);
  default empty = check unavailable, an honest state.
- **Signing: RSA-3072** PKCS#1 v1.5 SHA-256 over a canonical payload
  (variant, version, size, image SHA-256). ECDSA is forbidden
  (AR2026-006). Secure-boot eFuse enabling remains Kiel's explicit
  yes and is not enabled; verification is application-level. The
  embedded public key is an empty placeholder until Kiel generates
  the release keypair and embeds the DER — until then CHECK reports
  the offered version but INSTALL is refused.
- **Never silent:** explicit CHECK and INSTALL taps in
  Settings → UPDATE; INSTALL only for a signature-verified, strictly
  newer version (no downgrade). Any failure aborts the inactive slot
  and leaves the running firmware untouched.
- **Partitions:** dual OTA slots in every variant (slint/agc 8 MB
  slots on 32 MB flash; crowpanel 1.5 MB slots on 4 MB), custom
  partition table + `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y`. The
  new image confirms itself after a successful boot or the
  bootloader rolls back. NVS is separate and survives OTA.
  **The partition change requires one USB reflash**; OTA works from
  then on.
- **Staging:** all variants wired (Dec 12). slint: Settings →
  UPDATE. CrowPanel: Wi-Fi station + NETWORK screen
  WIFI | MQTT | UPDATE. agc: Ethernet (P4, no Wi-Fi radio) +
  NETWORK screen ETHERNET | MQTT | UPDATE in both UIs; DHCP/static
  edits apply on reboot. OTA thread is `common::ota` everywhere;
  MQTT publishing (`common::mqtt`, see `MQTT.md`) is wired into
  every variant on the same NETWORK screens. All of it UNVERIFIED
  on hardware.
- **Status:** panel half implemented and host-tested (including a
  real openssl RSA-3072 sign/verify vector); daemon serving is a
  separate job. Nothing has run on hardware — see the
  hardware-gated checklist in `OTA.md`.

## 10. Risks & open questions

Each item names who resolves it. Nothing here is assigned to "later" without
an owner.

| # | Question / risk | Who resolves it | Blocks |
|---|---|---|---|
| Q1 | Exact board SKU/variant (candidates ESP32-P4-POE-ETH-KIT-B / -NH — unverified) | Kiel, from the listing / board on arrival | Pin-specific code (§2) |
| Q2 | Exact display SKU, touch controller, backlight wiring | Kiel, from the listing / display on arrival | Touch + backlight code (§4) |
| Q3 | Chip revision on the board (rev ≥ v3.0 firmware reportedly not binary-compatible with older samples) | Read out on arrival | First flash (§8 P2) |
| Q4 | **RX-12K generator-start relay/setpoint capability — CLOSED on paper (2026-12-10).** No Modbus AGS register exists in any document: the RX-12K manual (§5.7, §6.4.7) and the SUNON 12 manual (§5.4.3.2) both describe generator start/stop as a physical GEN dry-contact relay driven by the inverter's own settings menu. Generator Start/Stop stays LOCKED (`GEN_CONTROL_VERIFIED` false); AGS is a settings-menu matter, not a Modbus write. If a future live scan finds a gen-power register, it is read-only. | Vendor manuals (register-map-report.md §3.6, §6.3) | Generator enable (§7, P5). Outcome: monitor-only. |
| Q5 | Modbus register map for RX-12K + pack bus — DOCUMENTED proxy maps wired 2026-12-10 (SAJ H2 proxy for the RX-12K, PACE V1.3 vendor map for the packs, Sumry GES48120 map for the SUNON 12 — identity corrected Dec 13, 2026, replacing the wrong Deye SG01LP1 proxy), all UNVERIFIED — the live scan still has to confirm the maps on hardware (repo-vs-SAJ conflict, PACE-vs-variant question, Sumry addresses; scan table in docs/WIRING.md). | Live scan (§8 P3) | Live data (§8 P4) |
| Q6 | Isolated RS485 transceiver parts + wiring (physical schematic predates this board and is on hold) | Kiel's go-ahead on the schematic redraw, then hardware choice | RS485 bring-up (§8 P2/P3) |
| Q7 | Speaker fitted for the tap chirp? | Check board on arrival (§2) | Chirp (§6) |
| Q8 | Slint licence: GPLv3 obligations acceptable, or commercial licence? | Kiel (§11) | Shipping, not building |
| Q9 | OTA source — **DECIDED Dec 12, 2026:** Pi-daemon-served network OTA, USB fallback (§9, OTA.md). Panel half implemented; daemon serving + hardware verification open. | Kiel (decided); daemon job + hardware | First OTA release |
| Q10 | Confirm step on generator Start/Stop? | Kiel (§11) | Phase 5 |
| Q11 | Minimum run: whole hours 1–4 (decided) vs the "15 minute increments" remark (conflicts, possibly stale render) | Kiel (§11) | Generator screen |
| Q12 | Does the panel command auto-start, or only display the inverter's own thresholds? Depends on Q4/Q5. | Scan results (§8 P3) | §7 fail-safe wording |
| Q13 | Is 640×480 a real second panel target or only a graceful-degradation floor? | Kiel (§11) | §6 layout work |
| Q14 | esp-hal P4 support may have matured since Aug 2026 — should the toolchain be re-checked before Phase 1? | Plan reviewer (Gemini) / builder at Phase 0 exit | Toolchain (§3) |
| Q15 | No hardware in hand — all firmware is untested until it arrives | Kiel (buys it) | Phases 2–6 |

Risks if the answers go the wrong way: wrong display interface (RGB panel
won't plug in); wrong touch controller (no touch until a driver is written);
no generator-start capability (monitor-only generator screen); Slint licence
cost if GPLv3 is unacceptable. None of these is hidden — each is listed here
so the review can catch it before code is written.

## 11. Decisions for Kiel / Gemini to confirm

Explicit list. Please confirm, correct, or reject each one — silence is not
approval for the items marked **needs explicit yes**.

1. **Folder:** `firmware/esp32/` as the project home, creating a
   new top-level `firmware/` directory. Alternative: `docs/` plan + code
   elsewhere. (Proposed here because the plan seeds the code location.)
2. **Toolchain:** ESP-IDF v5.5.x + std Rust + Slint (§3). Includes accepting
   the Rust-on-C-framework trade-off.
3. **Slint licence:** GPLv3 obligations acceptable for this open-source
   project, or a commercial licence to be bought? **Needs explicit yes** for
   whichever it is.
4. **Secure boot / OTA signing:** RSA-3072 (not ECDSA — broken in ROM,
   AR2026-006). **Needs explicit yes.**
5. **OTA source:** Pi-served network OTA + USB fallback — decided Dec 12, 2026 (§9, OTA.md).
6. **Generator confirm step:** second-tap confirm on Start (and Stop)?
   Proposed, not decided.
7. **Minimum run time:** whole hours 1–4, default 1 — and the "15 minute
   increments" remark is discarded as stale unless Kiel says otherwise.
8. **Chirp:** keep the TNG chirp if a speaker is fitted; drop it (or add a
   part) if not?
9. **640×480:** degradation floor only, or a real second panel target?
10. **CPU meter:** total CPU, or per-core? (Planned source: FreeRTOS
    run-time stats.)
11. **Schematic/build hold:** Kiel said "hold" on the hardware schematic and
    build earlier in the call, then authorised the firmware code in
    principle, then asked for this plan before code. This plan assumes the
    hold still applies to the schematic and the physical build, and that
    firmware work starts only after this plan is approved. Correct?
12. **Assumptions I had to make — please correct any that are wrong:**
    - Poll interval starting assumption 1 s (§4).
    - The 800×600 / 640×480 rules from the preview carry into firmware as
      fixed layouts, not resizes (§6).
    - Settings are edited on the panel itself (on-screen keypad), with no
      first-boot wizard in v1 (§4).
    - The panel reads the inverter and pack bus directly and does not depend
      on the Pi daemon for live readings (§1).

## 12. What this plan deliberately does not contain

- No firmware code. No `Cargo.toml`, no `.slint` files, no pin assignments —
  those come after approval, and pin assignments wait for Q1/Q2.
- No schematic. The existing schematic artifact predates this board and the
  schematic request is on hold (§2).
- No prices beyond the $40.99 board Kiel named (display price was never
  verified on the call). No orders — Kiel buys the hardware.
- No measured numbers. Every figure in §5 is a target or an estimate until a
  phase reports a measurement.
