//! RGB LCD driver for the Elecrow CrowPanel 7.0 (800x480, RGB565).
//!
//! Uses the IDF `esp_lcd` RGB panel driver directly (no safe wrapper
//! exists in esp-idf-hal). The renderer draws into a PSRAM framebuffer;
//! this module pushes it to the panel with `esp_lcd_panel_draw_bitmap`
//! whenever the UI re-renders.
//!
//! # Where every number comes from
//!
//! No register value or timing number here is guessed — each one traces
//! to a document, listed here and in the crate README ("Display
//! register traceability").
//!
//! Documents:
//! - [EK9716B] Fitipower EK9716B datasheet Rev 1.6, 2020-05-19.
//!   The panel's chip is EK9716B**D3**; the BD3-specific datasheet is
//!   NOT freely available, so the B datasheet is the closest public
//!   doc — flagged wherever a value depends on it. It covers the same
//!   800RGBx480 dual-gate configuration (§4.2/§4.3: DBGATE=1, MASL=1,
//!   MASLOC=X, CAS=0).
//! - [TRM] ESP32-S3 Technical Reference Manual v1.8, Chapter 29
//!   "LCD and Camera Controller (LCD_CAM)".
//! - [IDF] ESP-IDF v5.5.5 `components/esp_lcd/rgb/esp_lcd_panel_rgb.c`
//!   and `components/hal/esp32s3/include/hal/lcd_ll.h` — the driver
//!   that turns the config struct below into LCD_CAM registers.
//! - [WIKI] Elecrow CrowPanel 7.0 wiki LGFX config — the vendor's
//!   proven-working configuration on this exact module.
//! - [LGFX] LovyanGFX `Bus_RGB` (esp32s3) init code — how the wiki
//!   config values land in LCD_CAM registers. LGFX programs the
//!   registers directly with the same formulas IDF uses
//!   (`lcd_ctrl.lcd_hb_front = hbp + hsw - 1`, etc.), so the wiki
//!   values and the IDF values below produce identical register state.
//!
//! Timing (all from [WIKI], checked against [EK9716B] §6.6.1 Tables
//! 16–17, 800×480 dual-gate, typical):
//! - h_res 800, v_res 480; hsync pulse 48 / back 40 / front 40;
//!   vsync pulse 31 / back 13 / front 1; PCLK 15 MHz.
//! - Horizontal total 48+40+800+40 = 928 = Table 16 `th` typ 928.
//! - Vertical total 31+13+480+1 = 525 = Table 17 `tv` typ 525.
//! - Horizontal `thb+thpw` = 40+48 = 88 = the datasheet's fixed 88.
//!
//! Known deviations from [EK9716B], kept deliberately (see README):
//! 1. VSYNC porch rotation: the datasheet's typical triple is pulse 1
//!    / back 31 / front 13; the wiki's is front 1 / pulse 31 / back
//!    13 — the same three numbers in a different order, identical
//!    totals (525). Kept the wiki's because it is proven on this
//!    module, and the chip runs in DE mode (MODE pin pulled high, R0
//!    MODE=1 default), where the TCON derives its internal VS/HS from
//!    DEN (§6.5 Fig 14), so the VSYNC pulse distribution does not
//!    position the image. If the image is shifted vertically on first
//!    bring-up, try the datasheet triple (1/31/13).
//! 2. PCLK 15 MHz is below the B datasheet's 20 MHz minimum operating
//!    frequency (§2) and 28.2–46.5 MHz fclk range (Table 16) —
//!    Elecrow's own Arduino example runs 15 MHz (their PlatformIO
//!    lesson runs 24 MHz). At 15 MHz the frame rate is
//!    15e6/(928×525) ≈ 30.8 fps, plenty for this UI. Raise toward
//!    24/29.2 MHz if the panel misbehaves.
//!
//! Sync polarities (verified, not defaults):
//! - HSYNC/VSYNC active LOW: [EK9716B] §4 pin description — "HSD:
//!   Horizontal Sync input. Negative polarity." / "VSD: Vertical Sync
//!   input. Negative polarity." IDF flags hsync_idle_low=0 /
//!   vsync_idle_low=0 give LCD_CAM idle_pol=1 (idle high), i.e.
//!   active-low pulses. NOTE: [LGFX] programs idle_pol=0 (active
//!   high) for this panel and still works — in DE mode the syncs are
//!   secondary to DEN, so either polarity works; the datasheet value
//!   is kept. Flip the two flags if the image is torn.
//! - DE active HIGH: [EK9716B] §4 — "DEN: Data Input Enable. Active
//!   High ... under DE Mode. Normally pull low." IDF de_idle_high=0.
//! - PCLK: [EK9716B] §4 CLKIN "Default falling edge" (CLKPOL=0
//!   default, "Normally pull low"); [LGFX] sets
//!   lcd_clock.ck_out_edge = pclk_idle_high = 0 and ck_idle_edge = 0.
//!   IDF pclk_active_neg=0 / pclk_idle_high=0 produce the identical
//!   register bits.
//!
//! Clock source: LCD_CLK_SRC_PLL240M ([TRM] Reg 29.1 CLK_SEL=2 is
//! PLL_D2_CLK, 240 MHz; [LGFX] uses clk_sel=2). 240 MHz / 16 = exactly
//! 15 MHz PCLK. 16-bit bus: [TRM] §29.4 note caps PCLK at 40 MHz.
//!
//! No EK9716 init sequence is sent, by hardware design, not by
//! omission: the chip's only user registers are R0/R1 ([EK9716B]
//! §5.2–5.3; all other registers are test registers, "to write test
//! register was not allowed"), their power-on defaults are already the
//! working values (R0: MODE=1 DE mode, RES=00 800×480, SHLR=1,
//! UPDN=0, STBYB=1, GRB=1; R1: NBWB=1, SCI_ON=0 pin control, HFRC=1,
//! DITHB=1, BIST=0), and the 3-wire pins (CSB/SCL/SDA, §5.1 16-bit
//! format) are not routed to the S3 on this module — the chip is
//! configured by its strapped pins (MODE pulled high → DE mode, §4).
//! If the panel stays dark, check backlight GPIO2 and the module's own
//! power/reset circuit (RSTB is RC-reset on-module, §4) before
//! suspecting an init sequence.
//!
//! Data-bit order: data_gpio_nums[0] = B0, the RGB565 low bit, as in
//! the [WIKI] LGFX pin list (pin_d0..d15 = B0..B4, G0..G5, R0..R4).
//! If colours are swapped, the order is wrong — safe to flip.

use esp_idf_hal::gpio::{Output, PinDriver};
use esp_idf_hal::sys::EspError;
use esp_idf_svc::sys::esp;

use std::ffi::c_void;
/// Panel resolution (Elecrow CrowPanel 7.0).
pub const PANEL_W: usize = 800;
/// Panel height.
pub const PANEL_H: usize = 480;

/// Pixel clock (Hz) from the Elecrow wiki LGFX config.
pub const PCLK_HZ: u32 = 15_000_000;

/// RGB data pins, LSB-first (RGB565 bit order): B0-B4, G0-G5, R0-R4.
/// From the [WIKI] LGFX config (pin_d0..d15). If colours come out
/// swapped on first bring-up, this order is the suspect — safe to flip.
pub const DATA_GPIO_NUMS: [i32; 16] = [15, 7, 6, 5, 4, 9, 46, 3, 8, 16, 1, 14, 21, 47, 48, 45];
/// HSYNC GPIO (wiki).
pub const HSYNC_GPIO: i32 = 39;
/// VSYNC GPIO (wiki).
pub const VSYNC_GPIO: i32 = 40;
/// PCLK GPIO (wiki).
pub const PCLK_GPIO: i32 = 0;
/// DE (data enable) GPIO (wiki).
pub const DE_GPIO: i32 = 41;
/// Backlight GPIO (wiki).
pub const BACKLIGHT_GPIO: i32 = 2;

pub struct Display<'d> {
    panel: esp_idf_svc::sys::esp_lcd_panel_handle_t,
    _backlight: PinDriver<'d, Output>,
    pub width: usize,
    pub height: usize,
}

impl<'d> Display<'d> {
    /// `backlight_pin` is GPIO2 from the one `Peripherals::take()` in
    /// main — this module never takes peripherals itself.
    pub fn new(backlight_pin: esp_idf_svc::hal::gpio::AnyIOPin<'d>) -> Result<Self, EspError> {
        // Backlight on (GPIO2, active high per the wiki).
        let mut bl = PinDriver::output(backlight_pin)?;
        bl.set_high()?;

        unsafe {
            // The config struct has an anonymous union field, so it
            // cannot be built with a struct literal — zero it and set
            // the fields one by one. The union stays zeroed, which is
            // the driver default (dma_burst_size 0 = auto).
            let mut timings: esp_idf_svc::sys::esp_lcd_rgb_timing_t = core::mem::zeroed();
            timings.pclk_hz = PCLK_HZ;
            timings.h_res = PANEL_W as u32;
            timings.v_res = PANEL_H as u32;
            // [WIKI] LGFX config; [EK9716B] §6.6.1 Tables 16–17 typ.
            // Horizontal total 48+40+800+40 = 928 = Table 16 th typ.
            timings.hsync_pulse_width = 48;
            timings.hsync_back_porch = 40;
            timings.hsync_front_porch = 40;
            // Vertical total 31+13+480+1 = 525 = Table 17 tv typ.
            // NOTE the datasheet's typical triple is pulse 1 / back 31
            // / front 13 — same three numbers, different order; the
            // wiki's order is kept (proven on this module, DE mode
            // makes VSYNC distribution non-critical). See module docs.
            timings.vsync_pulse_width = 31;
            timings.vsync_back_porch = 13;
            timings.vsync_front_porch = 1;
            // Timing flags, set explicitly (not left as zeroed
            // defaults) so each maps to a documented register bit:
            // - hsync_idle_low=0 / vsync_idle_low=0: IDF programs
            //   LCD_CAM idle_pol = !flag = 1, i.e. syncs idle HIGH,
            //   active-LOW pulses — [EK9716B] §4 "Negative polarity".
            //   (LGFX programs idle_pol=0/active-high and still works
            //   in DE mode; flip these two if the image is torn.)
            // - de_idle_high=0: DE idle LOW, active HIGH —
            //   [EK9716B] §4 DEN "Active High ... under DE Mode".
            // - pclk_active_neg=0 / pclk_idle_high=0: lcd_clock
            //   ck_out_edge=0, ck_idle_edge=0 — identical to [LGFX]
            //   (ck_out_edge = pclk_idle_high = 0).
            timings.flags.set_hsync_idle_low(0);
            timings.flags.set_vsync_idle_low(0);
            timings.flags.set_de_idle_high(0);
            timings.flags.set_pclk_active_neg(0);
            timings.flags.set_pclk_idle_high(0);

            let mut config: esp_idf_svc::sys::esp_lcd_rgb_panel_config_t = core::mem::zeroed();
            // [TRM] Reg 29.1 CLK_SEL=2 is PLL_D2_CLK (240 MHz), the
            // same source [LGFX] uses (clk_sel=2). 240 MHz / 16 =
            // exactly 15 MHz PCLK — no fractional divider needed.
            config.clk_src = esp_idf_svc::sys::soc_periph_lcd_clk_src_t_LCD_CLK_SRC_PLL240M;
            config.timings = timings;
            config.data_width = 16;
            config.bits_per_pixel = 16;
            // ONE driver framebuffer (audit-verification §3.6):
            // draw_bitmap with an external buffer copies straight
            // into the active scanout buffer fbs[cur_fb_index] —
            // there is no VSYNC flip for external buffers in
            // ESP-IDF v5.5, so a second driver framebuffer was
            // 768 KB of PSRAM that was never scanned out. Our own
            // Fb render buffer (main.rs) + this one scanout buffer
            // is the real double buffer; the bounce buffers below
            // (kept) protect scanout from PSRAM bus contention.
            // Tearing behaviour is unchanged from num_fbs=2.
            // UNVERIFIED on hardware/emulator — desktop build owed.
            config.num_fbs = 1;
            // SRAM bounce buffers, 10 scanlines each (the driver allocates
            // two, 32 KB internal SRAM total): LCD DMA scans out of
            // SRAM while the driver refills from the PSRAM
            // framebuffer, so Wi-Fi/flash bursts on
            // the PSRAM bus cannot starve scanout and tear the
            // picture (audit §2.7 — was 0, DMA straight from PSRAM).
            // UNVERIFIED on hardware: if the panel shows artefacts,
            // this is the first knob to bisect (0 restores the old
            // behaviour).
            config.bounce_buffer_size_px = PANEL_W * 10;
            config.hsync_gpio_num = HSYNC_GPIO;
            config.vsync_gpio_num = VSYNC_GPIO;
            config.de_gpio_num = DE_GPIO;
            config.pclk_gpio_num = PCLK_GPIO;
            config.disp_gpio_num = -1; // no DISP pin on this panel
            config.data_gpio_nums = DATA_GPIO_NUMS;
            // Framebuffers MUST live in PSRAM: one 800x480 RGB565 frame
            // is 768 KB and the S3 only has 512 KB of SRAM.
            config.flags.set_fb_in_psram(1);

            let mut panel: esp_idf_svc::sys::esp_lcd_panel_handle_t = std::ptr::null_mut();
            if let Err(e) = esp!(esp_idf_svc::sys::esp_lcd_new_rgb_panel(&config, &mut panel)) {
                log::error!("crowpanel: esp_lcd_new_rgb_panel failed: {:?}", e);
                return Err(e);
            }
            // No reset op on the RGB driver (esp_lcd_panel_reset would
            // return ESP_ERR_NOT_SUPPORTED); init straight away.
            if let Err(e) = esp!(esp_idf_svc::sys::esp_lcd_panel_init(panel)) {
                log::error!("crowpanel: esp_lcd_panel_init failed: {:?}", e);
                return Err(e);
            }
            // No disp_on_off call, deliberately: the RGB driver returns
            // ESP_ERR_NOT_SUPPORTED from disp_on_off when disp_gpio_num
            // is -1 ([IDF] rgb_panel_disp_on_off, "disp_gpio_num < 0"),
            // and this module has no DISP pin routed — the panel is
            // enabled by its own power/reset circuit (RSTB is RC-reset
            // on-module, STBYB=1 by default), and the backlight is
            // driven separately via GPIO2 above. Calling disp_on_off
            // here failed the whole init in the emulator (and would
            // fail identically on real hardware) with error 262.

            Ok(Self {
                panel,
                _backlight: bl,
                width: PANEL_W,
                height: PANEL_H,
            })
        }
    }

    /// Push one full frame to the panel. The driver copies the buffer
    /// into its (single) scanout framebuffer; no VSYNC swap happens
    /// for external buffers (§3.6).
    pub fn push(&self, buf: &[u16]) -> Result<(), EspError> {
        debug_assert_eq!(buf.len(), PANEL_W * PANEL_H);
        unsafe {
            esp!(esp_idf_svc::sys::esp_lcd_panel_draw_bitmap(
                self.panel,
                0,
                0,
                PANEL_W as i32,
                PANEL_H as i32,
                buf.as_ptr() as *const c_void,
            ))?;
        }
        Ok(())
    }
}
