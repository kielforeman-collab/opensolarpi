//! MIPI-DSI display driver for the 10.1-inch DSI panel (1280x800, RGB565).
//!
//! Uses the IDF `esp_lcd` DSI/DPI driver directly (no safe wrapper exists
//! in esp-idf-hal). Slint renders into a PSRAM framebuffer; this module
//! pushes it to the panel with `esp_lcd_panel_draw_bitmap` whenever Slint
//! reports a redraw.
//!
//! **Panel timing is UNVERIFIED (PLAN.md Q1).** The porch / clock values
//! below are placeholders computed for a generic 1280x800@60 panel
//! (76 MHz pixel clock); the real values come from the Waveshare panel
//! datasheet and must be confirmed before first flash. Wrong timing shows
//! up as a shifted / torn image, not as a crash — it is safe to try.
//! The reset and backlight GPIOs are likewise unknown for this board:
//! `RESET_GPIO` / `BACKLIGHT_GPIO` are -1 (skipped) until confirmed.

use esp_idf_hal::sys::EspError;
use esp_idf_svc::sys::esp;
use slint::platform::software_renderer::Rgb565Pixel;

use open_solar_esp32_model as m;

/// DSI bus id (the P4 has one DSI controller).
pub const DSI_BUS_ID: i32 = 0;
/// DSI data lanes (the board's 22-pin FPC is wired 2-lane).
pub const DSI_LANES: u8 = 2;
/// Lane bit rate (Mbps). 500 is the IDF example default for 2-lane 720p+.
/// (The DPI pixel clock below is 76 MHz; the DSI link must carry
/// 1280*800*16 bits * 60 fps ≈ 983 Mbps, i.e. ~500 Mbps/lane on 2 lanes.)
pub const DSI_LANE_MBPS: f32 = 500.0;

/// Pixel clock (MHz) for 1280x800@60 with the porch values below.
/// UNVERIFIED — from the panel datasheet once known.
pub const DPI_CLOCK_MHZ: f32 = 76.0;

/// Video timing. UNVERIFIED placeholders (generic 1280x800 panel).
pub const TIMING: esp_idf_svc::sys::esp_lcd_video_timing_t = esp_idf_svc::sys::esp_lcd_video_timing_t {
    h_size: m::SCREEN_W_LARGE as u32,
    v_size: m::SCREEN_H_LARGE as u32,
    hsync_pulse_width: 40,
    hsync_back_porch: 140,
    hsync_front_porch: 40,
    vsync_pulse_width: 5,
    vsync_back_porch: 20,
    vsync_front_porch: 20,
};

/// Panel reset GPIO. -1 = unknown / not wired (skip the reset pulse).
pub const RESET_GPIO: i32 = -1;
/// Backlight GPIO. -1 = unknown / panel handles it (skip).
pub const BACKLIGHT_GPIO: i32 = -1;

pub struct Display {
    panel: esp_idf_svc::sys::esp_lcd_panel_handle_t,
    pub width: usize,
    pub height: usize,
}

impl Display {
    pub fn new() -> Result<Self, EspError> {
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
                dpi_clk_src: esp_idf_svc::sys::soc_periph_mipi_dsi_dpi_clk_src_t_MIPI_DSI_DPI_CLK_SRC_DEFAULT,
                dpi_clock_freq_mhz: DPI_CLOCK_MHZ,
                pixel_format: esp_idf_svc::sys::lcd_color_rgb_pixel_format_t_LCD_COLOR_PIXEL_FORMAT_RGB565,
                in_color_format: esp_idf_svc::sys::lcd_color_format_t_LCD_COLOR_FMT_RGB565,
                out_color_format: esp_idf_svc::sys::lcd_color_format_t_LCD_COLOR_FMT_RGB565,
                num_fbs: 1,
                video_timing: TIMING,
                flags: Default::default(),
            };
            let mut panel: esp_idf_svc::sys::esp_lcd_panel_handle_t = std::ptr::null_mut();
            esp!(esp_idf_svc::sys::esp_lcd_new_panel_dpi(bus, &panel_config, &mut panel))?;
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
                log::info!("display: disp_on_off unsupported ({:?}) — DPI panel is always on", disp);
            }

            log::info!(
                "display: DSI panel up ({}x{}, {} MHz pixel clock, timing UNVERIFIED)",
                m::SCREEN_W_LARGE,
                m::SCREEN_H_LARGE,
                DPI_CLOCK_MHZ
            );
            Ok(Self {
                panel,
                width: m::SCREEN_W_LARGE as usize,
                height: m::SCREEN_H_LARGE as usize,
            })
        }
    }

    /// Push a full RGB565 framebuffer to the panel.
    pub fn push(&self, fb: &[Rgb565Pixel]) -> Result<(), EspError> {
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
    pub fn push_band(&self, fb: &[Rgb565Pixel], y0: usize, y1: usize) -> Result<(), EspError> {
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
