//! MIPI-DSI display driver for the P4's DSI panel (RGB565).
//!
//! Uses the IDF `esp_lcd` DSI/DPI driver directly (no safe wrapper exists
//! in esp-idf-hal). The caller owns the framebuffer (Slint's PSRAM buffer
//! in slint, the direct-draw `Fb` in agc); this module pushes it to the
//! panel with `esp_lcd_panel_draw_bitmap`.
//!
//! The panel size is a parameter (`DsiConfig`), not a compile-time
//! constant: 1280x800 is the 10.1-inch panel, 800x480 the 7-inch one.
//! The pixel type is generic too — slint pushes Slint `Rgb565Pixel`,
//! agc pushes plain `u16`; both are 2-byte RGB565.
//!
//! **Panel timing is UNVERIFIED (PLAN.md Q1).** The porch / clock values
//! below are placeholders computed for a generic panel; the real values
//! come from the Waveshare panel datasheet and must be confirmed before
//! first flash. Wrong timing shows up as a shifted / torn image, not as
//! a crash — it is safe to try.

use esp_idf_hal::sys::EspError;
use esp_idf_svc::sys::esp;

/// DSI bus id (the P4 has one DSI controller).
pub const DSI_BUS_ID: i32 = 0;
/// DSI data lanes (the board's 22-pin FPC is wired 2-lane).
pub const DSI_LANES: u8 = 2;
/// Lane bit rate (Mbps). 500 is the IDF example default for 2-lane 720p+.
/// (The DPI pixel clock below is 76 MHz; the DSI link must carry
/// 1280*800*16 bits * 60 fps ≈ 983 Mbps, i.e. ~500 Mbps/lane on 2 lanes.)
pub const DSI_LANE_MBPS: f32 = 500.0;

/// Panel configuration. The porches are the generic-panel placeholders
/// (PLAN.md Q1); only size and pixel clock vary by panel.
#[derive(Debug, Clone, Copy)]
pub struct DsiConfig {
    /// Panel width in pixels.
    pub width: usize,
    /// Panel height in pixels.
    pub height: usize,
    /// Pixel clock (MHz). UNVERIFIED — from the panel datasheet once known.
    pub dpi_clock_mhz: f32,
}

impl DsiConfig {
    /// 10.1-inch panel, 1280x800@60 with the porch values below.
    /// UNVERIFIED — generic 1280x800 panel timing.
    pub const fn p4_1280x800() -> Self {
        Self {
            width: 1280,
            height: 800,
            dpi_clock_mhz: 76.0,
        }
    }

    /// 7-inch panel, 800x480. UNVERIFIED placeholder until the panel
    /// datasheet is confirmed.
    pub const fn p4_800x480() -> Self {
        Self {
            width: 800,
            height: 480,
            dpi_clock_mhz: 33.0,
        }
    }
}

/// Video timing. UNVERIFIED placeholders (generic panel).
fn timing(cfg: &DsiConfig) -> esp_idf_svc::sys::esp_lcd_video_timing_t {
    esp_idf_svc::sys::esp_lcd_video_timing_t {
        h_size: cfg.width as u32,
        v_size: cfg.height as u32,
        hsync_pulse_width: 40,
        hsync_back_porch: 140,
        hsync_front_porch: 40,
        vsync_pulse_width: 5,
        vsync_back_porch: 20,
        vsync_front_porch: 20,
    }
}

pub struct Display {
    panel: esp_idf_svc::sys::esp_lcd_panel_handle_t,
    pub width: usize,
    pub height: usize,
}

impl Display {
    pub fn new(cfg: DsiConfig) -> Result<Self, EspError> {
        unsafe {
            let bus_config = esp_idf_svc::sys::esp_lcd_dsi_bus_config_t {
                bus_id: DSI_BUS_ID,
                num_data_lanes: DSI_LANES,
                // NOTE (Dec 8, 2026): DEFAULT (XTAL), NOT DEFAULT_LEGACY. The DSI PHY
                // PLL-ref clock mux is silicon-revision dependent: on rev 1.x it only
                // accepts PLL_F20M / RC_FAST / PLL_F25M (DEFAULT_LEGACY = PLL_F20M),
                // but on rev 3.x it only accepts XTAL / APLL / CPLL / SPLL / MPLL and
                // its default case calls abort(). This firmware is built for rev 3.x
                // (sdkconfig REV_MIN_301), so passing DEFAULT_LEGACY made
                // esp_lcd_new_dsi_bus abort inside _mipi_dsi_ll_set_phy_pllref_clock_source.
                // If the build ever retargets rev 1.x, this must go back to LEGACY
                // (or 0, letting the driver pick per revision).
                phy_clk_src: esp_idf_svc::sys::soc_periph_mipi_dsi_phy_pllref_clk_src_t_MIPI_DSI_PHY_PLLREF_CLK_SRC_DEFAULT,
                lane_bit_rate_mbps: DSI_LANE_MBPS,
                flags: Default::default(),
            };
            let mut bus: esp_idf_svc::sys::esp_lcd_dsi_bus_handle_t = std::ptr::null_mut();
            esp!(esp_idf_svc::sys::esp_lcd_new_dsi_bus(&bus_config, &mut bus))?;

            let panel_config = esp_idf_svc::sys::esp_lcd_dpi_panel_config_t {
                virtual_channel: 0,
                dpi_clk_src:
                    esp_idf_svc::sys::soc_periph_mipi_dsi_dpi_clk_src_t_MIPI_DSI_DPI_CLK_SRC_DEFAULT,
                dpi_clock_freq_mhz: cfg.dpi_clock_mhz,
                pixel_format:
                    esp_idf_svc::sys::lcd_color_rgb_pixel_format_t_LCD_COLOR_PIXEL_FORMAT_RGB565,
                in_color_format: esp_idf_svc::sys::lcd_color_format_t_LCD_COLOR_FMT_RGB565,
                out_color_format: esp_idf_svc::sys::lcd_color_format_t_LCD_COLOR_FMT_RGB565,
                num_fbs: 1,
                video_timing: timing(&cfg),
                flags: Default::default(),
            };
            let mut panel: esp_idf_svc::sys::esp_lcd_panel_handle_t = std::ptr::null_mut();
            esp!(esp_idf_svc::sys::esp_lcd_new_panel_dpi(
                bus,
                &panel_config,
                &mut panel
            ))?;
            // No panel_reset: a DPI panel has no reset op in ESP-IDF, and
            // esp_lcd_panel_reset returns ESP_ERR_NOT_SUPPORTED (262),
            // which used to abort init here and leave the UI headless.
            esp!(esp_idf_svc::sys::esp_lcd_panel_init(panel))?;
            // NOTE (Dec 8, 2026): same story for disp_on_off — a DPI panel has no
            // display on/off op, so esp_lcd_panel_disp_on_off returns
            // ESP_ERR_NOT_SUPPORTED (262) and the `?` above used to fail all of
            // Display::new, leaving the UI headless (in esp-emu AND, almost
            // certainly, on real hardware — a DPI panel is always on). Ignore
            // the error: the panel is up after panel_init.
            let disp = esp_idf_svc::sys::esp_lcd_panel_disp_on_off(panel, true);
            if disp != esp_idf_svc::sys::ESP_OK {
                log::info!(
                    "display: disp_on_off unsupported ({:?}) — DPI panel is always on",
                    disp
                );
            }

            log::info!(
                "display: DSI panel up ({}x{}, {} MHz pixel clock, timing UNVERIFIED)",
                cfg.width,
                cfg.height,
                cfg.dpi_clock_mhz
            );
            Ok(Self {
                panel,
                width: cfg.width,
                height: cfg.height,
            })
        }
    }

    /// Push a full RGB565 framebuffer to the panel.
    pub fn push<P>(&self, fb: &[P]) -> Result<(), EspError> {
        debug_assert_eq!(fb.len(), self.width * self.height);
        unsafe {
            esp!(esp_idf_svc::sys::esp_lcd_panel_draw_bitmap(
                self.panel,
                0,
                0,
                self.width as i32,
                self.height as i32,
                fb.as_ptr() as *const core::ffi::c_void,
            ))?;
        }
        Ok(())
    }

    /// Push one full-width band of the framebuffer to the panel — rows
    /// `y0..y1` of a `width`-stride buffer.
    ///
    /// This is the partial-rendering companion to `push`: with
    /// `ReusedBuffer` Slint reports the dirty region it just repainted,
    /// and only that band needs to reach the panel. The band spans the
    /// full width, so its pixels are contiguous rows in the framebuffer
    /// — which is exactly what the DPI driver's `draw_bitmap` assumes
    /// ("the user draw buffer should be 1D array, and contiguous in
    /// memory, no stride"). A sub-rectangle at x > 0 would read the wrong
    /// pixels; push the bounding box as a full-width band instead.
    pub fn push_band<P>(&self, fb: &[P], y0: usize, y1: usize) -> Result<(), EspError> {
        debug_assert!(y0 < y1 && y1 <= self.height);
        debug_assert_eq!(fb.len(), self.width * self.height);
        unsafe {
            esp!(esp_idf_svc::sys::esp_lcd_panel_draw_bitmap(
                self.panel,
                0,
                y0 as i32,
                self.width as i32,
                y1 as i32,
                fb.as_ptr().add(y0 * self.width) as *const core::ffi::c_void,
            ))?;
        }
        Ok(())
    }
}
