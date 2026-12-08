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
    pub fn poll(&mut self) -> Option<(f32, f32, bool)> {
        let i2c = self.i2c.as_mut()?;
        let mut status = [0u8; 1];
        if i2c.write_read(self.addr, &REG_STATUS, &mut status, 100).is_err() {
            return None;
        }
        if status[0] & 0x80 == 0 {
            if self.pressed {
                self.pressed = false;
                return Some((self.last_x, self.last_y, false));
            }
            return None;
        }
        let count = status[0] & 0x0F;
        // Clear the buffer either way so the next poll is fresh.
        let _ = i2c.write(self.addr, &REG_STATUS, &[0u8]);
        if count == 0 {
            return None;
        }
        let mut point = [0u8; 8];
        if i2c.write_read(self.addr, &REG_POINT1, &mut point, 100).is_err() {
            return None;
        }
        let x = ((point[1] as u16) << 8 | point[0] as u16) as f32;
        let y = ((point[3] as u16) << 8 | point[2] as u16) as f32;
        // GT911 reports in its own resolution; scale to display pixels.
        let x = x * 1280.0 / TOUCH_W;
        let y = y * 800.0 / TOUCH_H;
        self.pressed = true;
        self.last_x = x;
        self.last_y = y;
        Some((x, y, true))
    }
}
