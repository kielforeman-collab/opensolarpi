# OpenSolarPi ESP32 — AGC variant

Static phosphor-green wireframe UI on black. A separate binary from the
muse build (`open-solar-esp32`): own crate, own `.bin`, code kept tight.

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
  no shared mutex, so the muse tap deadlock cannot occur here.

## What it shares with muse

Only the model crate (`../muse/model`): `SystemState`, sample data,
Modbus CRC, touch transitions. No muse UI code, no Slint, no muse
hardware modules — the DSI driver (`src/display.rs`), CPU meter/temp
(`src/cpu.rs`) and touch driver (`src/touch.rs`) are small local modules
adapted from the muse equivalents.

## Build

```bash
./build.sh        # ESP target -> dist/open-solar-esp32-agc.bin
./flash.sh        # flash over USB-C
cargo run --release   # host: renders all 8 screens + menu to out/*.ppm
cargo test            # host unit tests (font, framebuffer, screens, demo)
```

Host rendering is the visual verification path: convert the PPMs to PNG
and check each screen fits with no clipped draws (the renderer asserts
this per screen).

## Status / what remains

- Demo ticker drives the values until live Modbus data flows (Phase 3);
  the render path does not care where the numbers came from. No SAMPLE
  DATA badge is ever drawn.
- Touch is DISABLED by default (pins unverified, PLAN.md Q1) — same
  policy as muse. Menu/card taps work once `Touch::new` is wired with
  confirmed pins (SDA/SCL, 0x5D vs 0x14).
- Sound toggle is in-memory only (no NVS persistence yet).
- Network screen shows config from the model; no live link detection yet.
- Generator Start/Stop stays LOCKED until a live Modbus scan verifies
  the link (same rule as muse).
- Panel timing is UNVERIFIED (PLAN.md Q1) — same placeholders as muse.
