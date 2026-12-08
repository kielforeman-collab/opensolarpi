//! Touch input: GT911 capacitive touch controller over I2C.
//!
//! Adapted from `muse/src/touch.rs` — same protocol, same UNVERIFIED
//! wiring caveat (PLAN.md Q1): pins and address come from the Waveshare
//! docs, not from the board schematic. `Touch::disabled()` is the safe
//! default: the UI renders, taps do nothing. Enable with `Touch::new`
//! once the SDA/SCL pins and 0x5D-vs-0x14 strapping are confirmed against
//! the real board. A wrong I2C config fails safe (no link, no touch),
//! never a crash.
//!
//! GT911 protocol: status register 0x814E bit 7 = data ready, low nibble
//! = touch count; point 1 at 0x814F; write 0 to 0x814E to clear.

use esp_idf_hal::i2c::{I2cConfig, I2cDriver};
use esp_idf_hal::units::Hertz;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::i2c::I2c as HalI2c;

/// I2C pins for the touch controller. -1 = unknown (touch disabled).
pub const TOUCH_SDA_GPIO: i32 = -1;
pub const TOUCH_SCL_GPIO: i32 = -1;
/// GT911 I2C address: 0x5D (default) or 0x14 (alternate).
pub const TOUCH_ADDR: u8 = 0x5D;
/// Touch panel resolution (the GT911 reports in these units).
pub const TOUCH_W: f32 = 1280.0;
pub const TOUCH_H: f32 = 800.0;

const REG_STATUS: [u8; 2] = [0x81, 0x4E];
const REG_POINT1: [u8; 2] = [0x81, 0x4F];

pub struct Touch<'d> {
    i2c: Option<I2cDriver<'d>>,
    addr: u8,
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
            pressed: false,
            last_x: 0.0,
            last_y: 0.0,
        }
    }

    pub fn new<I: HalI2c + 'd>(
        i2c: I,
        sda: AnyIOPin<'d>,
        scl: AnyIOPin<'d>,
        addr: u8,
    ) -> Result<Self, esp_idf_hal::sys::EspError> {
        let config = I2cConfig::new().baudrate(Hertz(400_000));
        let driver = I2cDriver::new(i2c, sda, scl, &config)?;
        log::info!("touch: GT911 on I2C addr 0x{:02x}", addr);
        Ok(Self {
            i2c: Some(driver),
            addr,
            pressed: false,
            last_x: 0.0,
            last_y: 0.0,
        })
    }

    /// Poll once. Returns `Some((x, y, pressed))` in display pixels when
    /// the press state changed, else `None`. Call every event-loop pass.
    /// Same semantics as muse's proven poll (Dec 8 tap test): a lift shows
    /// up as an empty status after the last point.
    pub fn poll(&mut self) -> Option<(f32, f32, bool)> {
        let i2c = self.i2c.as_mut()?;
        let mut status = [0u8; 1];
        if i2c.write_read(self.addr, &REG_STATUS, &mut status, 100).is_err() {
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
        if i2c.write_read(self.addr, &REG_POINT1, &mut buf, 100).is_err() {
            return None;
        }
        let x_raw = (buf[1] as u16 | ((buf[2] as u16) << 8)) as f32;
        let y_raw = (buf[3] as u16 | ((buf[4] as u16) << 8)) as f32;
        // Scale from the touch IC's coordinate range to display pixels.
        let x = (x_raw / TOUCH_W * 1280.0).clamp(0.0, 1279.0);
        let y = (y_raw / TOUCH_H * 800.0).clamp(0.0, 799.0);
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
