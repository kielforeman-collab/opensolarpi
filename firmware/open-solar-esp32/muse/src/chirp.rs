//! TNG chirp on button taps (PLAN.md §6) — two sine tones, 1568 Hz for
//! 70 ms then 2093 Hz for 100 ms, exactly the preview's Web Audio chirp.
//!
//! Needs a speaker on the board (PLAN.md §11, open question). The board's
//! speaker output is unverified, so this module is built behind the
//! `SPEAKER_GPIO` constant: -1 (default) means no speaker fitted and every
//! chirp is a no-op (the sound toggle still flips, the UI still shows it).
//! Set `SPEAKER_GPIO` to the LEDC-capable pin once the speaker wiring is
//! confirmed; the chirp then plays through the IDF LEDC driver.
//!
//! A piezo/speaker driven by LEDC at 50% duty sounds close to a sine at
//! these frequencies; a true sine would need the DAC or I2S, which is
//! overkill for a 170 ms chirp.

use esp_idf_hal::ledc::LedcDriver;

/// LEDC-capable GPIO wired to the speaker. -1 = no speaker fitted.
pub const SPEAKER_GPIO: i32 = -1;

pub struct Chirp<'d> {
    driver: Option<LedcDriver<'d>>,
}

impl<'d> Chirp<'d> {
    /// `driver` is a fully configured LEDC driver (timer 0, channel 0,
    /// speaker pin) built by the caller, or `None` when no speaker is
    /// fitted — chirps are then silent no-ops.
    pub fn new(driver: Option<LedcDriver<'d>>) -> Self {
        if driver.is_none() {
            log::info!("chirp: no speaker fitted (SPEAKER_GPIO = -1) — chirps are silent");
        }
        Self { driver }
    }

    /// Play the two-tone chirp (blocking, ~170 ms). No-op without a speaker.
    pub fn chirp(&mut self) {
        let Some(d) = self.driver.as_mut() else {
            return;
        };
        // Tone 1: 1568 Hz, 70 ms.
        if d.set_frequency(1568).is_ok() {
            let _ = d.set_duty(d.get_max_duty() / 2);
            std::thread::sleep(std::time::Duration::from_millis(70));
        }
        // Tone 2: 2093 Hz, 100 ms.
        if d.set_frequency(2093).is_ok() {
            let _ = d.set_duty(d.get_max_duty() / 2);
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = d.set_duty(0);
    }
}
