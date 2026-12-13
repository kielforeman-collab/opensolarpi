# OpenSolarPi ESP32 — AGC variant

Static phosphor-green wireframe UI on black. A separate binary from the
slint build (`open-solar-esp32-slint`): own crate, own `.bin`, code kept tight.

## What it is

- **Style:** phosphor green `#33FF66` on pure black, 2 px green outlines,
  square corners, no filled panels. Bars are outlined tracks with a solid
  green level fill; charts are line-only. **Fully static — no animations
  anywhere** (no Cylon, no sweep, no crawl).
- **Screens:** Power Flow, Battery, Solar, Generator, Home Load, Inverter,
  Network, Settings — all present, values updating on a 1 s tick.
- **Title bar:** no sample-data badge, SYSTEM NOMINAL pill on the right,
  CPU temp readout (`CPU 42° 24%`), grid pylon centred over the inverter
  column. Layout defects from the Dec 8 preview are fixed in the build:
  the title bar cannot overflow (pills are measured and right-aligned),
  the pylon clears SYSTEM NOMINAL, and the Flow screen fits 1280x800.
- **Renderer:** no Slint. The UI draws straight into a PSRAM RGB565
  framebuffer (`src/fb.rs`, `src/screens.rs`) with a hand-built 5x7 font
  (`src/font.rs`). The main loop is single-threaded and owns all state —
  no shared mutex, so the slint tap deadlock cannot occur here.

## What it shares with slint

Only the model crate (`../slint/model`): `SystemState`, sample data,
Modbus CRC, touch transitions. No slint UI code, no Slint, no slint
hardware modules — the DSI driver (`src/display.rs`), CPU meter/temp
(`src/cpu.rs`) and touch driver (`src/touch.rs`) are small local modules
adapted from the slint equivalents.

## Second UI: clean-room CrowPanel UI

The S3 CrowPanel clean-room UI (`../../esp32-s3/crowpanel/`) is ported into this
crate as a second UI option (`src/crow_screens.rs`, theme in
`src/crow_theme.rs`). It is NOT a replacement: the wireframe UI above
stays intact and is still the boot default.

- **Style:** Light theme by default (dark ink on a pale panel); Dark
  and E-ink switchable from the drawer. Flow-only home screen,
  hamburger-drawer navigation only (no bottom tab bar on embedded
  panels — that bar is mobile-web-only), Battery detail with 10 packs
  on 2 pages of 5.
- **Switching:** the AGC menu's ninth row ("CLEAN-ROOM UI") switches
  into it; the Crow drawer's seventh row ("AGC UI") switches back.
- **Networking (Dec 12):** Ethernet only (P4 has no Wi-Fi radio) +
  MQTT publishing + OTA check/install, configured on the NETWORK
  screen (ETHERNET | MQTT | UPDATE tabs + keyboard, `src/network.rs`)
  reachable from both UIs — wireframe menu/Settings NETWORK row,
  Crow drawer NETWORK row with link state. DHCP/static edits apply
  on reboot; MQTT/OTA apply live. UNVERIFIED on hardware.
- **Scaling:** the Crow layout is hardcoded 800x480. It draws in
  800x480 *logical* coordinates through a `CrowFb` scaling wrapper —
  identity at 800x480, uniform 1.6x (vertically centred) at 1280x800,
  with font scales mapped the same way (2 -> 3, 3 -> 5, 4 -> 6, 5 -> 8,
  8 -> 13). Hit-testing maps physical taps back to logical coordinates.
- **P4 differences from S3:** the drawer has a third theme button,
  E-INK — on S3 the theme is fixed by an outside switch, on P4 there
  is no such switch so all three themes are switchable in the GUI, in
  every theme. The flow dots crawl on a 200 ms cadence (E-ink has no
  animation). Generator Start/Stop stays LOCKED on its own screen,
  same as the wireframe UI — no write path anywhere.
- **What was reused vs rewritten:** theme, demo helpers, font glyphs
  (plus the ▲ ▼ ✓ markers) and the framebuffer primitives live in the
  shared `common` crate; the screens module is the S3 source adapted
  to draw through `CrowFb`; the scaling wrapper, mode switching and
  the sixth drawer row are new.

## Build

```bash
./build.sh        # ESP target -> dist/open-solar-esp32-agc.bin
./flash.sh        # flash over USB-C
cargo run --release --target x86_64-unknown-linux-gnu   # host: renders both UIs to out/*.ppm
cargo test --target x86_64-unknown-linux-gnu            # host unit tests (font, framebuffer, screens, demo)
```

The `--target` matters: `.cargo/config.toml` defaults the build to
the ESP target, so a bare `cargo test` / `cargo run` builds firmware
instead of the host harness. Host rendering is the visual verification
path: convert the PPMs to PNG and check each screen fits with no
clipped draws (the renderer asserts this per screen, for both UIs,
both sizes, all three Crow themes).

## Status / what remains

- Demo ticker drives the values until live Modbus data flows (Phase 3);
  the render path does not care where the numbers came from. No SAMPLE
  DATA badge is ever drawn.
- Touch is DISABLED by default (pins unverified, PLAN.md Q1) — same
  policy as slint. Menu/card taps work once `Touch::new` is wired with
  confirmed pins (SDA/SCL, 0x5D vs 0x14).
- Sound toggle is in-memory only (no NVS persistence yet).
- Networking wired (above) but UNVERIFIED on hardware; RMII pins/PHY
  are placeholders (PLAN.md Q1), so the link may never come up until
  they are set from the board schematic — the panel runs offline
  meanwhile.
- Generator Start/Stop stays LOCKED until a live Modbus scan verifies
  the link (same rule as slint).
- Panel timing is UNVERIFIED (PLAN.md Q1) — same placeholders as slint.
