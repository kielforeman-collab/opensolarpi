//! MIPI-DSI display driver for the DSI panel (1280x800 default,
//! 800x480 with the `panel-800x480` feature, RGB565).
//!
//! Adapted from `muse/src/display.rs` (same init sequence, same
//! UNVERIFIED panel timing placeholders from PLAN.md Q1). The only
//! difference: this driver pushes plain `u16` RGB565 pixels — the AGC
//! renderer draws straight into the framebuffer, so there is no Slint
//! pixel type involved.

use esp_idf_hal::sys::EspError;
use esp_idf_svc::sys::esp;

use open_solar_esp32_model as m;

/// DSI bus id (the P4 has one DSI controller).
pub const DSI_BUS_ID: i32 = 0;
/// DSI data lanes (the board's 22-pin FPC is wired 2-lane).
pub const DSI_LANES: u8 = 2;
/// Lane bit rate (Mbps).
pub const DSI_LANE_MBPS: f32 = 500.0;

/// Panel size: 1280x800 default (10.1-inch panel); the
/// `panel-800x480` cargo feature selects the 7-inch 800x480 panel.
/// The renderer lays out from the framebuffer size, so the same screens
/// code drives either panel.
#[cfg(feature = "panel-800x480")]
pub const PANEL_W: usize = 800;
#[cfg(feature = "panel-800x480")]
pub const PANEL_H: usize = 480;
#[cfg(not(feature = "panel-800x480"))]
pub const PANEL_W: usize = 1280;
#[cfg(not(feature = "panel-800x480"))]
pub const PANEL_H: usize = 800;

/// Pixel clock (MHz). UNVERIFIED placeholders (generic panel timing).
#[cfg(feature = "panel-800x480")]
pub const DPI_CLOCK_MHZ: f32 = 33.0;
#[cfg(not(feature = "panel-800x480"))]
pub const DPI_CLOCK_MHZ: f32 = 76.0;

/// Video timing. UNVERIFIED placeholders (generic panel).
pub const TIMING: esp_idf_svc::sys::esp_lcd_video_timing_t = esp_idf_svc::sys::esp_lcd_video_timing_t {
    h_size: PANEL_W as u32,
    v_size: PANEL_H as u32,
    hsync_pulse_width: 40,
    hsync_back_porch: 140,
    hsync_front_porch: 40,
    vsync_pulse_width: 5,
    vsync_back_porch: 20,
    vsync_front_porch: 20,
};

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
                // DEFAULT (XTAL), NOT DEFAULT_LEGACY — see muse/src/display.rs
                // for the rev-3.x PLL-ref clock note.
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
            esp!(esp_idf_svc::sys::esp_lcd_panel_init(panel))?;
            // DPI panels have no disp_on_off op (returns 262) — the panel
            // is always on after init; ignore the error.
            let disp = esp_idf_svc::sys::esp_lcd_panel_disp_on_off(panel, true);
            if disp != esp_idf_svc::sys::ESP_OK {
                log::info!("display: disp_on_off unsupported ({:?}) — DPI panel is always on", disp);
            }

            log::info!(
                "display: DSI panel up ({}x{}, {} MHz pixel clock, timing UNVERIFIED)",
                PANEL_W,
                PANEL_H,
                DPI_CLOCK_MHZ
            );
            Ok(Self {
                panel,
                width: PANEL_W,
                height: PANEL_H,
            })
        }
    }

    /// Push a full RGB565 framebuffer to the panel.
    pub fn push(&self, fb: &[u16]) -> Result<(), EspError> {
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

    /// Push one full-width band of the framebuffer — rows `y0..y1` of a
    /// `width`-stride buffer. Same contract as muse's `push_band`: the
    /// DPI driver needs contiguous rows, so bands always span full width.
    pub fn push_band(&self, fb: &[u16], y0: usize, y1: usize) -> Result<(), EspError> {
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
