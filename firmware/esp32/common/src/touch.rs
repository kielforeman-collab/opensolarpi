//! Touch input: GT911 capacitive touch controller over I2C.
//!
//! One driver for every variant — the protocol is the same, only the
//! wiring differs (P4 DSI panel: SDA GPIO7 / SCL GPIO8; CrowPanel:
//! SDA GPIO19 / SCL GPIO20; both 0x5D with 0x14 fallback, both still
//! hardware-unverified against their board's strapping). The wiring
//! lives in a `Gt911Config` the variant crate supplies; `Touch::new`
//! probes both addresses at boot and falls back to `Touch::disabled()`
//! (UI renders, taps do nothing) if neither answers, so a wrong config
//! fails safe, never a crash.
//!
//! GT911 protocol: status register 0x814E bit 7 = data ready, low nibble
//! = touch count; point 1 at 0x814F; write 0 to 0x814E to clear.

use esp_idf_hal::i2c::{I2cConfig, I2cDriver};
use esp_idf_hal::units::Hertz;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::i2c::I2c as HalI2c;

/// GT911 I2C address: 0x5D (default) or 0x14 (alternate strapping).
pub const TOUCH_ADDR: u8 = 0x5D;
/// Alternate GT911 address, probed if 0x5D does not answer.
pub const TOUCH_ADDR_ALT: u8 = 0x14;

/// Board-specific GT911 wiring. The variant crate defines one of these
/// (pins from its board docs, still hardware-unverified) and passes it
/// to `Touch::new`.
#[derive(Debug, Clone, Copy)]
pub struct Gt911Config {
    /// I2C address to try first (0x5D on both boards).
    pub addr: u8,
    /// Alternate address, probed if the first does not answer.
    pub addr_alt: u8,
    /// Touch IC coordinate range (what the GT911 reports in).
    pub touch_w: f32,
    /// Touch IC coordinate range, height.
    pub touch_h: f32,
    /// Display size the coordinates scale to.
    pub display_w: f32,
    /// Display size the coordinates scale to, height.
    pub display_h: f32,
}

const REG_STATUS: [u8; 2] = [0x81, 0x4E];
const REG_POINT1: [u8; 2] = [0x81, 0x4F];

pub struct Touch<'d> {
    i2c: Option<I2cDriver<'d>>,
    addr: u8,
    cfg: Gt911Config,
    pressed: bool,
    last_x: f32,
    last_y: f32,
}

impl<'d> Touch<'d> {
    /// Touch disabled (unverified wiring). Polls always return `None`.
    pub fn disabled() -> Self {
        log::warn!("touch: disabled — SDA/SCL pins unverified (PLAN.md Q1)");
        Self {
            i2c: None,
            addr: TOUCH_ADDR,
            cfg: Gt911Config {
                addr: TOUCH_ADDR,
                addr_alt: TOUCH_ADDR_ALT,
                touch_w: 0.0,
                touch_h: 0.0,
                display_w: 0.0,
                display_h: 0.0,
            },
            pressed: false,
            last_x: 0.0,
            last_y: 0.0,
        }
    }

    /// Construct the driver and probe for the GT911: try the configured
    /// address first, then the alternate (as Waveshare's `bsp_touch_new`
    /// does). A status read that ACKs proves the device is there.
    /// Returns `Err` if neither address answers, so the caller can
    /// fall back to `Touch::disabled()`.
    pub fn new<I: HalI2c + 'd>(
        i2c: I,
        sda: AnyIOPin<'d>,
        scl: AnyIOPin<'d>,
        cfg: Gt911Config,
    ) -> Result<Self, esp_idf_hal::sys::EspError> {
        let config = I2cConfig::new().baudrate(Hertz(400_000));
        let mut driver = I2cDriver::new(i2c, sda, scl, &config)?;
        let mut status = [0u8; 1];
        let addr = if driver
            .write_read(cfg.addr, &REG_STATUS, &mut status, 100)
            .is_ok()
        {
            cfg.addr
        } else if driver
            .write_read(cfg.addr_alt, &REG_STATUS, &mut status, 100)
            .is_ok()
        {
            cfg.addr_alt
        } else {
            return Err(
                esp_idf_hal::sys::EspError::from(esp_idf_svc::sys::ESP_ERR_NOT_FOUND).unwrap(),
            );
        };
        log::info!("touch: GT911 on I2C addr 0x{:02x}", addr);
        Ok(Self {
            i2c: Some(driver),
            addr,
            cfg,
            pressed: false,
            last_x: 0.0,
            last_y: 0.0,
        })
    }

    /// Poll once. Returns `Some((x, y, pressed))` in display pixels when
    /// the press state changed, else `None`. Call every event-loop pass.
    /// A lift shows up as an empty status after the last point.
    pub fn poll(&mut self) -> Option<(f32, f32, bool)> {
        let i2c = self.i2c.as_mut()?;
        let mut status = [0u8; 1];
        if i2c
            .write_read(self.addr, &REG_STATUS, &mut status, 100)
            .is_err()
        {
            return None;
        }
        if status[0] & 0x80 == 0 {
            // No new data. If we were pressed and the buffer is empty,
            // the finger lifted — treat "no data, was pressed" as a
            // release only when the count is 0.
            if self.pressed && status[0] & 0x0F == 0 {
                self.pressed = false;
                return Some((self.last_x, self.last_y, false));
            }
            return None;
        }
        let count = status[0] & 0x0F;
        // Clear the buffer first so the next read is fresh.
        let _ = i2c.write(self.addr, &[REG_STATUS[0], REG_STATUS[1], 0x00], 100);
        if count == 0 {
            if self.pressed {
                self.pressed = false;
                return Some((self.last_x, self.last_y, false));
            }
            return None;
        }
        let mut buf = [0u8; 7];
        if i2c
            .write_read(self.addr, &REG_POINT1, &mut buf, 100)
            .is_err()
        {
            return None;
        }
        let x_raw = (buf[1] as u16 | ((buf[2] as u16) << 8)) as f32;
        let y_raw = (buf[3] as u16 | ((buf[4] as u16) << 8)) as f32;
        // Race guard: the lift can land between the status read above and
        // this point read, in which case the part returns (0,0) for a
        // finger that was really at the last point. A (0,0) read must not
        // clobber last_x/last_y, or the following release fires at (0,0)
        // and misses every tap target (the menu tap hit exactly this).
        // No UI target lives at the extreme corner, so (0,0) is never a
        // real tap. Ignore the stale read; the next poll delivers the
        // release at the last valid point.
        if x_raw == 0.0 && y_raw == 0.0 {
            return None;
        }
        // Scale from the touch IC's coordinate range to display pixels.
        let x =
            (x_raw / self.cfg.touch_w * self.cfg.display_w).clamp(0.0, self.cfg.display_w - 1.0);
        let y =
            (y_raw / self.cfg.touch_h * self.cfg.display_h).clamp(0.0, self.cfg.display_h - 1.0);
        let was_pressed = self.pressed;
        self.pressed = true;
        self.last_x = x;
        self.last_y = y;
        if !was_pressed {
            Some((x, y, true))
        } else {
            // Move while pressed.
            Some((x, y, true))
        }
    }
}
