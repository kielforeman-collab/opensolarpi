# OpenSolarPi ESP32 — CrowPanel variant

Clean-room best-practices UI for the **Elecrow CrowPanel 7.0 Basic
(DIS08070H)** — ESP32-S3, 800×480 RGB TFT, GT911 touch. Direct
framebuffer drawing in Rust, no Slint, no LVGL, no Python, no C
firmware. Separate binary from the `slint/` and `agc/` builds: own
crate, own `Cargo.toml`, own `.bin`. The only shared code is the model
crate (`../slint/model`: state, sample data, Modbus CRC, touch
transitions).

Implements the `crowpanel-clean-room-display-mockup` web artifact
(inspected Dec 8, 2026) exactly as specified: Flow-only home screen,
Charging, Battery detail (10 packs, 5 per page), Battery history,
Generator, a hamburger drawer, a persistent status strip, four bottom
tabs, and Light (default) / Dark / E-ink themes.

## Hardware

- **Panel:** Elecrow CrowPanel 7.0 Basic, module DIS08070H (retailer
  SKU DIS08070H-1). ESP32-S3-WROOM-1-N4R8, dual-core LX7 240 MHz,
  4 MB flash, 8 MB PSRAM, 512 KB SRAM.
- **Display:** 7.0-inch 800×480 TFT LCD, TN panel, RGB interface.
  Driver ICs EK9716BD3 + EK73002ACGB. PCLK 15 MHz; hsync front 40 /
  pulse 48 / back 40; vsync front 1 / pulse 31 / back 13. Every
  display register value and timing number traces to a document —
  see "Display register traceability" below.
- **RGB pins (Elecrow wiki LGFX config):** B0–B4 GPIO15,7,6,5,4;
  G0–G5 GPIO9,46,3,8,16,1; R0–R4 GPIO14,21,47,48,45; HSYNC 39,
  VSYNC 40, PCLK 0, DE 41. Backlight GPIO2.
- **Touch:** GT911, SDA GPIO19, SCL GPIO20, address 0x5D default
  (0x14 probed as fallback).
- **Modbus:** UART1 TX GPIO43 / RX GPIO44 to an isolated RS485 module;
  direction pin GPIO38 if the module needs one (auto-direction modules
  need none). One shared bus first: inverter (slave 1) + BMS master
  pack (slave 2), same baud/parity, polled one at a time.
- **Power:** 5 V 2 A over USB-C. **Never connect the 51.2 V battery
  directly** — the isolated buck converter is outside this firmware's
  scope (see the build schematic artifact
  `crowpanel-7-inch-build-schematic`).

## Display register traceability

Kiel's rule for the display driver: no register value or timing
number is guessed. Every value in `src/display.rs` traces to one of
these documents:

- **[EK9716B]** Fitipower EK9716B datasheet, Rev 1.6, 2020-05-19 —
  <https://admin.osptek.com/uploads/EK_9716_B_DS_rev1_6_20200519_9748858a54.pdf>.
  The panel's chip is EK9716B**D3**; the BD3-specific datasheet is
  **not freely available**, so the B datasheet is the closest public
  document. It covers the same 800RGB×480 dual-gate configuration
  (§4.2/§4.3: DBGATE=1, MASL=1, MASLOC=X, CAS=0). Any value that
  depends on the B datasheet alone is flagged below.
- **[TRM]** ESP32-S3 Technical Reference Manual v1.8, Chapter 29
  "LCD and Camera Controller (LCD_CAM)" —
  <https://www.espressif.com/documentation/esp32-s3_technical_reference_manual_en.pdf>.
- **[IDF]** ESP-IDF v5.5.5: `components/esp_lcd/rgb/esp_lcd_panel_rgb.c`
  (`rgb_panel_init` maps the config struct to registers) and
  `components/hal/esp32s3/include/hal/lcd_ll.h`
  (`lcd_ll_set_horizontal/vertical_timing`, `lcd_ll_set_idle_level`,
  `lcd_ll_set_pixel_clock_edge`).
- **[WIKI]** Elecrow CrowPanel 7.0 wiki, LGFX config —
  <https://elecrow.com/wiki/esp32-display-702727-intelligent-touch-screen-wi-fi26ble-800480-hmi-display.html>.
  The vendor's proven-working configuration on this exact module.
- **[LGFX]** LovyanGFX `Bus_RGB` (esp32s3) `init()` — programs the
  LCD_CAM registers directly with the same formulas IDF uses, so the
  wiki values and the IDF values in `display.rs` produce identical
  register state.

| Value in `display.rs` | Source |
|---|---|
| h_res 800, v_res 480 | [WIKI] panel config; [EK9716B] §5.3 R0 RES[1:0]=00 = 800×480 (default) |
| hsync pulse 48, back 40, front 40 | [WIKI]; [EK9716B] §6.6.1 Table 16 typ (thpw 48, thb 40, thfp 40); total 48+40+800+40 = 928 = Table 16 `th` typ 928; thb+thpw = 88 = datasheet's fixed 88 |
| vsync pulse 31, back 13, front 1 | [WIKI]; total 31+13+480+1 = 525 = [EK9716B] §6.6.1 Table 17 `tv` typ 525. See deviation 1 below |
| PCLK 15 MHz | [WIKI] `freq_write = 15000000`. See deviation 2 below |
| Clock source PLL240M | [TRM] Reg 29.1 CLK_SEL=2 is PLL_D2_CLK (240 MHz); [LGFX] uses clk_sel=2. 240/16 = exactly 15 MHz |
| HSYNC/VSYNC active low | [EK9716B] §4 pin description: "HSD: Horizontal Sync input. Negative polarity." / "VSD: Vertical Sync input. Negative polarity." IDF flags `hsync_idle_low=0`, `vsync_idle_low=0` → LCD_CAM idle_pol=1 (idle high) |
| DE active high | [EK9716B] §4: "DEN: Data Input Enable. Active High ... under DE Mode. Normally pull low." IDF `de_idle_high=0` |
| PCLK edge / idle | [EK9716B] §4 CLKIN "Default falling edge" (CLKPOL=0 default, "Normally pull low"); [LGFX] sets `lcd_clock.ck_out_edge = pclk_idle_high = 0`, `ck_idle_edge = 0`. IDF `pclk_active_neg=0`, `pclk_idle_high=0` produce the identical register bits |
| Data pins B0–B4/G0–G5/R0–R4, HSYNC 39, VSYNC 40, PCLK 0, DE 41 | [WIKI] LGFX pin list |
| RGB mode, 16-bit data, PSRAM framebuffers, GDMA | [TRM] §29.4.1 steps 4–9 (set `LCD_CAM_LCD_RGB_MODE_EN`, frame-format registers, `LCD_CAM_LCD_UPDATE`, GDMA outlink, `LCD_CAM_LCD_START`); [TRM] §29.6 register summary (LCD_CAM base +0x00 CLOCK, +0x14 USER, +0x18 MISC, +0x1C CTRL, +0x20 CTRL1, +0x24 CTRL2). IDF's `esp_lcd_new_rgb_panel` performs these steps. [TRM] §29.4 note: 16-bit bus → PCLK < 40 MHz (15 MHz ✓); GDMA stream ≈ 23.7 MB/s at 30.8 fps, under the 80 MB/s total |
| No EK9716 init sequence | By hardware design, not omission: the chip's only user registers are R0/R1 ([EK9716B] §5.2–5.3; all others are test registers, "to write test register was not allowed"); their power-on defaults are already the working values (R0: MODE=1 DE mode, RES=00 800×480, SHLR=1, UPDN=0, STBYB=1, GRB=1; R1: NBWB=1, SCI_ON=0 pin control, HFRC=1, DITHB=1, BIST=0); the 3-wire pins (CSB/SCL/SDA, §5.1 16-bit format: address[5:0], W/R, Hi-Z, data[7:0]) are not routed to the S3 on this module. The chip is configured by strapped pins: MODE pulled high → DE mode (§4, "Normally pull high"); RSTB is RC-reset on-module (§4). Power-on sequencing is per [EK9716B] §6.1/§7.4 (VDD rise TPOR ≤ 20 ms, RSTB pulse ≥ 50 µs) and lives on the module, not in firmware |
| No `disp_on_off` call (`disp_gpio_num = -1`) | [IDF] `rgb_panel_disp_on_off` returns `ESP_ERR_NOT_SUPPORTED` when `disp_gpio_num < 0` — calling it failed the whole init (error 262) in the emulator and would fail identically on real hardware. No DISP pin is routed on this module; the panel is enabled by its own power/reset circuit (STBYB=1 default) and the backlight is driven separately via GPIO2 |

### Known deviations from [EK9716B], kept deliberately

1. **VSYNC porch rotation.** The datasheet's typical triple is pulse
   1 / back 31 / front 13; the wiki's is front 1 / pulse 31 / back
   13 — the same three numbers in a different order, identical
   totals (525). The wiki's order is kept because it is proven on
   this module, and the chip runs in DE mode (MODE pin pulled high,
   R0 MODE=1 default), where the TCON derives its internal VS/HS
   from DEN (§6.5 Fig 14), so the VSYNC pulse distribution does not
   position the image. The datasheet's `tvpw+tvb=32H` fixed
   constraint is annotated "When user use SYNC mode" — it binds in
   SYNC mode (MODE=0), not DE mode. If the image is shifted
   vertically on first bring-up, try the datasheet triple (1/31/13).
2. **PCLK 15 MHz is below the B datasheet's 20 MHz minimum** operating
   frequency (§2) and 28.2–46.5 MHz fclk range (Table 16) — Elecrow's
   own Arduino example runs 15 MHz (their PlatformIO lesson runs
   24 MHz). At 15 MHz the frame rate is 15e6/(928×525) ≈ 30.8 fps,
   plenty for this UI. Raise toward 24/29.2 MHz (≈ 49/60 fps) if the
   panel misbehaves.
3. **Sync polarity vs LGFX.** [LGFX] programs `lcd_ctrl2.idle_pol=0`
   (syncs idle LOW, active HIGH) for this panel and works; the
   firmware uses the datasheet value instead (active LOW, idle_pol=1).
   In DE mode the syncs are secondary to DEN, so either polarity
   works in practice — the datasheet value is kept because it traces
   to [EK9716B] §4. Flip `hsync_idle_low`/`vsync_idle_low` to 1 if
   the image is torn.
4. **BD3 vs B.** All [EK9716B] citations are to the B datasheet; the
   BD3 variant's own datasheet was not found freely available. If the
   BD3 deltas ever surface, re-check deviations 1–2 against them.

## What is demo data, what is live

- First flash runs the **demo ticker**: sample values, gently varied,
  and the status strip reads **"DEMO - SAMPLE"** (E-ink:
  "DEMO - STATIC"). Nothing on screen pretends to be a live reading.
- At boot (after the first frame) the firmware does **one read-only
  Modbus probe** of slaves 1–2 (read one input register, address 0).
  The result is logged only. Answering does **not** make the link live
  for the UI — the register map is still unverified.
- **Phase 3 (live data)** replaces the ticker with real Modbus polls
  once the RX-12K / RX-LFP48100 register map is recorded in the repo.
  Until then `SharedBus.verified` is false and no reading is mapped.

## What is locked

- **Generator Start/Stop lives ONLY on the Generator screen and is
  LOCKED.** The button renders disabled with a "LOCKED - NO LIVE
  LINK" note; taps do nothing. There is **no write function anywhere
  in this crate** — no Modbus write, no generator control — until a
  live scan verifies the link and the register mapping (PLAN.md §4/§7).

## Screens

| Screen | Content |
|---|---|
| Flow (home) | Five nodes: Solar, Inverter RX-12K (centre), Home Load, Generator, Battery (SoC largest). Flow lines with crawling dots in colour themes, static arrowheads in E-ink. No Gen Start, no extra controls. |
| Charging (drawer only) | Charge rate, Source (Solar first), Time to full, Stored now. |
| Battery detail | 10 × RX-LFP48100, 5 per page, PREV/NEXT pager, "PAGE n OF 2". |
| Battery history | 06:00–22:00 chart: solar / home / battery-charge curves + legend. |
| Generator | State, Run time, Start/Stop (locked), Quick charge. |
| Drawer (☰) | Flow, Charging, Battery detail, Battery history, Generator + Settings section (Light/Dark only). |

Themes: **Light** (default on load), **Dark**, **E-ink** (pure
black-on-white, 3 px outlines, no colour, no animation, static
arrowheads, "STATIC - FULL REFRESH"). In E-ink the in-display theme
buttons are disabled — the theme is fixed by the outside switch, per
the mockup.

Derived values (not live readings): self-consumed % =
load-today / solar-today; time-to-full = remaining kWh / charge kW;
the History curves are synthesised for the demo day (bell-shaped
solar scaled to `solar_today_kwh`, the model's load curve for home,
a SoC path from the day's net flow). All are replaced by real
recorded history in Phase 3.

## Build

Host (tests + renderer — runs on this VM):

```sh
cargo test
cargo run --release   # renders every screen/theme to out/*.ppm
```

Convert renders to PNG for viewing:

```sh
for f in out/*.ppm; do ffmpeg -y -i "$f" "${f%.ppm}.png" 2>/dev/null; done
```

ESP32-S3 target (desktop build machine, ESP-IDF v5.5.5):

```sh
# One-time: the S3 is Xtensa, so the Espressif Rust fork is required.
espup install
./build.sh   # -> dist/open-solar-esp32-crowpanel.bin (4 MB flash image)
```

Flash over USB-C with `espflash`/`esptool`. The image includes the
project bootloader and the partition table in `partitions.csv`
(single factory app, no OTA slot yet).

## Memory

- One 800×480 RGB565 framebuffer = 768 KB, in PSRAM (the driver
  allocates two more as its double buffer — 2.3 MB of 8 MB PSRAM).
  Nothing big lives in the 512 KB SRAM.
- At 15 MHz PCLK a full frame takes ~26 ms on the bus; the loop only
  re-renders on change, the 1 s tick, or the 200 ms flow-dot step.

## Still unverified (check on first hardware bring-up)

- **RGB image on the real panel** — the timing/polarity values above
  are document-traced and match Elecrow's proven config at the
  register level, but no frame has been shown on the physical panel
  yet. If the image is shifted/torn/wrong-coloured, the flip order is:
  (1) VSYNC triple to the datasheet's 1/31/13 (deviation 1);
  (2) sync-polarity flags to 1 (deviation 3); (3) PCLK toward 24/29.2
  MHz (deviation 2); (4) data-bit order. Wrong values show as a
  shifted/torn image or wrong colours — safe to flip, not a crash.
- **Data-bit order** (LSB-first: B0 = RGB565 bit 0, per the wiki's
  LGFX pin list). If colours are swapped, this is the suspect.
- **GT911 strapping** (0x5D vs 0x14) on the real unit — probed at
  boot, falls back to touch-disabled.
- **Exact unit revision**, second-bus UART pins (if the shared bus
  turns out not to work), and the RX-12K / RX-LFP48100 **register
  map, slave ids, and baud rate** (all placeholders pending the
  Phase 3 live scan).
- **Type legibility at arm's length** on the physical panel (the
  mockup's 56–72 px SoC, 28–40 px kW, ≥16 px labels map to the
  pre-rasterized Inter atlas at scales 8 / 4–5 / 2–3 here —
  `build.rs` bakes it from the subsets in `assets/`, no TTF parsing
  on the S3).
- The ESP-target code in `src/display.rs`, `src/touch.rs`,
  `src/modbus.rs` (UART half) and the `#[cfg(target_os =
  "espidf")]` half of `src/main.rs` has **not been compiled on the
  VM** (no Xtensa target installed) — the desktop build is the check.
