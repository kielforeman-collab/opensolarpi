//! SPI LCD driver for the 480x320 small panel (ESP32-S3) — UNVERIFIED.
//!
//! Kiel has not named an exact board SKU yet (Dec 11 2026): the target
//! is the cheap ~4-inch ESP32-S3 capacitive-touch 480x320 IPS class.
//! Panels in that class are typically SPI ILI9488 / ST7796 or RGB.
//! This module is the ONLY board-specific piece of the small-panel
//! build: it picks the most common documented option (ILI9488 over
//! SPI, RGB565, landscape MADCTL) so the target compiles and the UI
//! is real, and every board-specific value below is marked
//! UNVERIFIED. Confirm the exact SKU, controller, pinout, MADCTL
//! orientation/BGR order, and touch controller (GT911 assumed in
//! main.rs; FT6236-class parts are also common) before flashing —
//! see PLAN.md. Nothing here has run on hardware.
//!
//! Interface matches the CrowPanel RGB driver (`Display::push` of a
//! full RGB565 frame) so main.rs swaps drivers by feature flag only.
//! A full frame is 480x320x2 = 300 KB; at the conservative 20 MHz
//! SPI clock below that is ~120 ms per push, fine for this UI's
//! render-on-change loop (no animation crawl on the small panel).

use esp_idf_hal::gpio::{AnyIOPin, Output, PinDriver};
use esp_idf_hal::spi::config::{Config, DriverConfig};
use esp_idf_hal::spi::{SpiDeviceDriver, SpiDriver};
use esp_idf_hal::sys::EspError;
use esp_idf_hal::units::Hertz;

/// Panel resolution (480x320 landscape).
pub const PANEL_W: usize = 480;
/// Panel height.
pub const PANEL_H: usize = 320;

/// SPI clock. UNVERIFIED for the eventual board; 20 MHz is within
/// the ILI9488's documented write timing and conservative for
/// module wiring. Raise only after a live check.
pub const SPI_HZ: u32 = 20_000_000;

// UNVERIFIED pinout (placeholder for the panel class, to be replaced
// with the named board's documented wiring): SCLK GPIO12, MOSI
// GPIO11, CS GPIO10, DC GPIO9, RST GPIO8, backlight GPIO2. main.rs
// passes these pins in; they are recorded here so the assumption
// lives in one place.

pub struct Display<'d> {
    spi: SpiDeviceDriver<'d, &'static SpiDriver<'d>>,
    dc: PinDriver<'d, Output>,
    _rst: PinDriver<'d, Output>,
    _backlight: PinDriver<'d, Output>,
}

impl<'d> Display<'d> {
    /// Initialise the panel. All pins UNVERIFIED (see module docs).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        spi: esp_idf_hal::spi::SPI2<'d>,
        sclk: AnyIOPin<'d>,
        mosi: AnyIOPin<'d>,
        cs: AnyIOPin<'d>,
        dc: AnyIOPin<'d>,
        rst: AnyIOPin<'d>,
        backlight: AnyIOPin<'d>,
    ) -> Result<Self, EspError> {
        let driver = SpiDriver::new(spi, sclk, mosi, None::<AnyIOPin>, &DriverConfig::new())?;
        // The device borrows the bus driver; leak it for the life of
        // the program (the display never shuts down), same pattern
        // as other always-on IDF drivers in this tree.
        let driver: &'static SpiDriver<'d> = Box::leak(Box::new(driver));
        let config = Config::new().baudrate(Hertz(SPI_HZ));
        let spi = SpiDeviceDriver::new(driver, Some(cs), &config)?;
        let mut dc = PinDriver::output(dc)?;
        let mut rst = PinDriver::output(rst)?;
        let mut bl = PinDriver::output(backlight)?;

        // Hardware reset pulse (ILI9488 datasheet timing, generic).
        rst.set_low()?;
        std::thread::sleep(std::time::Duration::from_millis(10));
        rst.set_high()?;
        std::thread::sleep(std::time::Duration::from_millis(120));

        let mut d = Self {
            spi,
            dc,
            _rst: rst,
            _backlight: bl,
        };
        d.init_panel()?;
        d._backlight.set_high()?;
        log::warn!(
            "smallpanel: ILI9488 SPI driver is UNVERIFIED (no board SKU named yet) — see PLAN.md"
        );
        Ok(d)
    }

    fn cmd(&mut self, cmd: u8, data: &[u8]) -> Result<(), EspError> {
        self.dc.set_low()?;
        self.spi.write(&[cmd])?;
        if !data.is_empty() {
            self.dc.set_high()?;
            self.spi.write(data)?;
        }
        Ok(())
    }

    /// Minimal ILI9488 init: sleep out, 16 bpp, landscape, display
    /// on. Gamma/power vendor sequences are deliberately NOT copied
    /// from any module's example — if the eventual board needs them
    /// for correct colour, add them from its documentation then.
    /// MADCTL 0x28 (MV+MX) is the common landscape value; the BGR
    /// bit (0x08) may need flipping if red/blue swap on hardware.
    fn init_panel(&mut self) -> Result<(), EspError> {
        self.cmd(0x01, &[])?; // SWRESET
        std::thread::sleep(std::time::Duration::from_millis(120));
        self.cmd(0x11, &[])?; // SLPOUT
        std::thread::sleep(std::time::Duration::from_millis(120));
        self.cmd(0x3A, &[0x55])?; // COLMOD: 16 bpp RGB565
        self.cmd(0x36, &[0x28])?; // MADCTL: landscape (UNVERIFIED)
        self.cmd(0x21, &[])?; // INVON (IPS panels typically need it)
        self.cmd(0x29, &[])?; // DISPON
        Ok(())
    }

    /// Push one full RGB565 frame (480x320, row-major).
    pub fn push(&mut self, buf: &[u16]) -> Result<(), EspError> {
        debug_assert_eq!(buf.len(), PANEL_W * PANEL_H);
        // Column/row window = full frame, then RAMWR + pixel stream
        // big-endian (ILI9488 expects MSB first for RGB565).
        self.cmd(
            0x2A,
            &[
                0,
                0,
                (PANEL_W as u16 - 1).to_be_bytes()[0],
                (PANEL_W as u16 - 1).to_be_bytes()[1],
            ],
        )?;
        self.cmd(
            0x2B,
            &[
                0,
                0,
                (PANEL_H as u16 - 1).to_be_bytes()[0],
                (PANEL_H as u16 - 1).to_be_bytes()[1],
            ],
        )?;
        self.dc.set_low()?;
        self.spi.write(&[0x2C])?;
        self.dc.set_high()?;
        let mut chunk = [0u8; 4096];
        for px in buf.chunks(2048) {
            for (i, p) in px.iter().enumerate() {
                chunk[i * 2] = (p >> 8) as u8;
                chunk[i * 2 + 1] = *p as u8;
            }
            self.spi.write(&chunk[..px.len() * 2])?;
        }
        Ok(())
    }
}
