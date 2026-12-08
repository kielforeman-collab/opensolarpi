//! Modbus RTU master over the isolated RS485 channels (PLAN.md §5).
//!
//! Two UARTs, one per channel, each with a DE/RE direction GPIO:
//!   - Channel A (UART1): RX-12K inverter (registers TBD by the Phase 3 scan).
//!   - Channel B (UART2): battery-pack bus via Pack 1 master (BMS registers
//!     TBD by the Phase 3 scan).
//!
//! The 51.2 V battery track never connects to this board; only the isolated
//! A/B signals cross the barrier. Nothing here writes to the inverter or
//! packs until a live scan has proven the register mapping safe (§4) —
//! `write_holding_register` exists but refuses to run while `verified` is
//! false, and the generator Start/Stop stays locked until then (§7).
//!
//! Until the scan runs, every read returns `Err(LinkDown)` and the UI shows
//! stale ("—") readings. That is the correct behaviour, not a bug.

use esp_idf_hal::gpio::{Output, PinDriver};
use esp_idf_hal::peripheral::Peripheral;
use esp_idf_hal::uart::{config::Config, Uart, UartDriver};
use esp_idf_hal::units::Hertz;
use esp_idf_svc::hal::gpio::AnyIOPin;

use open_solar_esp32_model as m;

use std::time::{Duration, Instant};

/// Modbus function codes we use.
pub const FC_READ_HOLDING: u8 = 0x03;
pub const FC_READ_INPUT: u8 = 0x04;
pub const FC_WRITE_SINGLE: u8 = 0x06;

/// A Modbus slave that has not answered (or has not been scanned yet).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModbusError {
    /// No response within the timeout (nothing wired, or wrong slave id).
    Timeout,
    /// Response CRC did not match.
    BadCrc,
    /// Response was too short / malformed.
    BadFrame,
    /// The bus is busy (another transaction in flight).
    Busy,
    /// Write refused: the register mapping is not verified (PLAN.md §4).
    NotVerified,
    /// UART error.
    Uart,
}

impl From<esp_idf_hal::sys::EspError> for ModbusError {
    fn from(_: esp_idf_hal::sys::EspError) -> Self {
        ModbusError::Uart
    }
}

/// One RS485 channel: a UART plus a DE/RE direction pin.
pub struct Rs485Channel<'d> {
    uart: UartDriver<'d>,
    de_re: PinDriver<'d, AnyIOPin, Output>,
    /// Set to true only by the Phase 3 scan, once the register mapping for
    /// this channel is recorded in the repo and compiled in.
    pub verified: bool,
    /// Slave id to talk to (inverter: TBD by scan; packs: Pack 1 master).
    pub slave_id: u8,
    /// Instant of the last successful read on this channel. Drives
    /// `Modbus::link_live` and the fail-safe generator re-lock (PLAN.md §7).
    pub last_ok: Option<Instant>,
}

impl<'d> Rs485Channel<'d> {
    pub fn new<U: Uart + Peripheral<P = U> + 'd>(
        uart: U,
        tx: AnyIOPin,
        rx: AnyIOPin,
        de_re: AnyIOPin,
        baud: Hertz,
    ) -> Result<Self, ModbusError> {
        let config = Config::new().baudrate(baud);
        let driver = UartDriver::new(uart, tx, rx, None::<AnyIOPin>, None::<AnyIOPin>, &config)?;
        let mut de_re = PinDriver::output(de_re)?;
        de_re.set_low()?; // receive mode
        Ok(Self {
            uart: driver,
            de_re,
            verified: false,
            slave_id: 1,
            last_ok: None,
        })
    }

    /// One Modbus RTU transaction: send the frame, wait for the response.
    /// `request` is the PDU without slave id / CRC; `response` is filled
    /// with the response PDU (function + data). Returns the response length.
    fn transact(&mut self, request: &[u8], response: &mut [u8], timeout: Duration) -> Result<usize, ModbusError> {
        // Flush any stale bytes first.
        let mut junk = [0u8; 64];
        while let Ok(n) = self.uart.read(&mut junk, Duration::from_millis(1)) {
            if n == 0 {
                break;
            }
        }
        // Build the frame: [slave][pdu][crc lo][crc hi].
        let mut frame = [0u8; 264];
        frame[0] = self.slave_id;
        frame[1..1 + request.len()].copy_from_slice(request);
        let crc = m::crc16_modbus(&frame[..1 + request.len()]);
        frame[1 + request.len()] = (crc & 0xff) as u8;
        frame[2 + request.len()] = (crc >> 8) as u8;
        let len = request.len() + 3;

        // Transmit: DE high, write, wait for the TX FIFO to drain, DE low.
        self.de_re.set_high()?;
        self.uart.write(&frame[..len])?;
        self.uart.wait_tx_done(timeout)?;
        self.de_re.set_low()?;

        // Receive: slave id + PDU + CRC. 3.5-char gap is handled by the
        // slave; we just wait for the full frame with a deadline.
        let mut n = 0usize;
        let deadline = std::time::Instant::now() + timeout;
        while n < response.len() + 3 {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() {
                return Err(ModbusError::Timeout);
            }
            match self.uart.read(&mut response[n..], remain.min(Duration::from_millis(50))) {
                Ok(0) => continue,
                Ok(m) => n += m,
                Err(_) => return Err(ModbusError::Uart),
            }
            // A complete frame ends with the CRC; once we have at least
            // 5 bytes and the byte count matches the PDU length, stop.
            if n >= 5 {
                let pdu_len = response[2] as usize;
                if response[1] == FC_READ_HOLDING || response[1] == FC_READ_INPUT {
                    if n >= 3 + pdu_len + 2 {
                        break;
                    }
                } else if n >= 8 {
                    break;
                }
            }
        }
        if n < 5 || response[0] != self.slave_id {
            return Err(ModbusError::BadFrame);
        }
        let crc = m::crc16_modbus(&response[..n - 2]);
        if response[n - 2] as u16 | ((response[n - 1] as u16) << 8) != crc {
            return Err(ModbusError::BadCrc);
        }
        // Copy the PDU (without slave id / CRC) to the front of `response`
        // and return its length.
        let pdu_len = n - 3;
        response.copy_within(1..1 + pdu_len, 0);
        Ok(pdu_len)
    }

    /// Read `count` input/holding registers starting at `addr`.
    /// Returns the register values (big-endian u16s).
    pub fn read_registers(&mut self, fc: u8, addr: u16, count: u16, out: &mut [u16]) -> Result<usize, ModbusError> {
        let req = [
            fc,
            (addr >> 8) as u8,
            (addr & 0xff) as u8,
            (count >> 8) as u8,
            (count & 0xff) as u8,
        ];
        let mut resp = [0u8; 256];
        let n = self.transact(&req, &mut resp, Duration::from_millis(500))?;
        if n < 2 || resp[0] != fc {
            return Err(ModbusError::BadFrame);
        }
        let bytes = resp[1] as usize;
        let got = (bytes / 2).min(out.len()).min(count as usize);
        for i in 0..got {
            out[i] = ((resp[2 + i * 2] as u16) << 8) | (resp[3 + i * 2] as u16);
        }
        self.last_ok = Some(Instant::now());
        Ok(got)
    }

    /// Write one holding register. Refused while the mapping is unverified.
    pub fn write_register(&mut self, addr: u16, value: u16) -> Result<(), ModbusError> {
        if !self.verified {
            log::warn!("modbus: write to 0x{:04x} refused — mapping not verified", addr);
            return Err(ModbusError::NotVerified);
        }
        let req = [
            FC_WRITE_SINGLE,
            (addr >> 8) as u8,
            (addr & 0xff) as u8,
            (value >> 8) as u8,
            (value & 0xff) as u8,
        ];
        let mut resp = [0u8; 256];
        let n = self.transact(&req, &mut resp, Duration::from_millis(500))?;
        if n != 5 || resp[0] != FC_WRITE_SINGLE {
            return Err(ModbusError::BadFrame);
        }
        Ok(())
    }
}

/// The two channels. UART numbers / pins are placeholders (PLAN.md Q1):
/// set them from the board schematic once the isolated RS485 transceivers
/// are wired. Until then the tasks report "no link" and the UI stays stale.
pub struct Modbus {
    pub inverter: Option<Rs485Channel<'static>>,
    pub packs: Option<Rs485Channel<'static>>,
}

impl Modbus {
    pub fn unconfigured() -> Self {
        Self {
            inverter: None,
            packs: None,
        }
    }

    /// True while a channel is actively communicating: a channel exists
    /// and its last good read is within the staleness window. This is the
    /// live-link half of the fail-safe generator re-lock (PLAN.md §7);
    /// until the Phase 3 poll tasks exist it is always false, which is
    /// the safe answer.
    pub fn link_live(&self) -> bool {
        let now = Instant::now();
        let window = Duration::from_millis(m::STALE_AFTER_MS);
        [&self.inverter, &self.packs].iter().any(|ch| match ch {
            Some(c) => match c.last_ok {
                Some(t) => now.duration_since(t) <= window,
                None => false,
            },
            None => false,
        })
    }
}

/// Phase 3 scan (PLAN.md): probe slave ids 1..=247 on a channel, reading
/// one register, and record which ids answer. Runs once, on demand, from
/// the housekeeping task. Writes its results to the log; the register map
/// it finds is recorded in the repo by hand before any control is enabled.
pub fn scan_channel(ch: &mut Rs485Channel, slave_ids: std::ops::RangeInclusive<u8>) -> Vec<u8> {
    let mut found = Vec::new();
    let mut regs = [0u16; 1];
    for id in slave_ids {
        ch.slave_id = id;
        match ch.read_registers(FC_READ_INPUT, 0, 1, &mut regs) {
            Ok(_) => {
                log::info!("modbus scan: slave {} answers", id);
                found.push(id);
            }
            Err(ModbusError::Timeout) => {}
            Err(e) => log::debug!("modbus scan: slave {} -> {:?}", id, e),
        }
    }
    found
}
// NOTE: the CRC-16 known-vector test moved to the model crate
// (`model::crc16_modbus`) so `cargo test` covers it — the firmware bin
// sets `harness = false` and its tests never run.
