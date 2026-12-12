//! Modbus RTU master over the isolated RS485 channels (PLAN.md §5).
//!
//! Two UARTs, one per channel, each with a DE/RE direction GPIO:
//!   - Channel A (UART1): RX-12K inverter (brand facts in
//!     `open_solar_esp32_common::inverters::ruixu`; registers TBD
//!     by the Phase 3 scan).
//!   - Channel B (UART2): battery-pack bus via Pack 1 master (BMS registers
//!     TBD by the Phase 3 scan).
//!
//! The 51.2 V battery track never connects to this board; only the isolated
//! A/B signals cross the barrier. Nothing here writes to the inverter or
//! packs until a live scan has proven the register mapping safe (§4) —
//! `write_holding_register` exists but refuses to run while `verified` is
//! false, and the generator Start/Stop stays locked until then (§7).
//!
//! The channels feed the common gateway (`Gateway::step` in the poll
//! thread in main.rs, Phase 4): one poll per bus per step, round-robin.
//! Until the scan runs, every read returns `Err(LinkDown)` and the UI shows
//! stale ("—") readings. That is the correct behaviour, not a bug.

use esp_idf_hal::gpio::{Output, PinDriver};
use esp_idf_hal::uart::{config::Config, Uart, UartDriver};
use esp_idf_hal::units::Hertz;
use esp_idf_svc::hal::gpio::AnyIOPin;

use open_solar_esp32_common::modbus as common;
use open_solar_esp32_common::modbus::{
    ModbusError, UartIo, FC_READ_HOLDING, FC_READ_INPUT, FC_WRITE_SINGLE,
};
use open_solar_esp32_common::scanner::{Bus, ScanTransport};
use open_solar_esp32_model as m;

use std::time::{Duration, Instant};

/// RS485 UART pins (PLAN.md Q1 — UNVERIFIED placeholders). Set them
/// from the board schematic once the isolated RS485 transceivers are
/// wired. `main.rs` opens exactly these pins and logs them at boot, so
/// a wrong pin fails safe (no link, stale readings), never a crash.
pub const UART1_TX_GPIO: u8 = 4;
pub const UART1_RX_GPIO: u8 = 5;
pub const UART1_DE_GPIO: u8 = 6;
pub const UART2_TX_GPIO: u8 = 9;
pub const UART2_RX_GPIO: u8 = 10;
pub const UART2_DE_GPIO: u8 = 11;

/// Slave id of the Pack 1 BMS master on the pack bus (crowpanel's
/// `SLAVE_BMS`). VERIFY against the install — the boot scan confirms
/// whether the master answers at this id.
pub const SLAVE_PACK_MASTER: u8 = 2;

/// One RS485 channel: a UART plus a DE/RE direction pin.
pub struct Rs485Channel<'d> {
    uart: UartDriver<'d>,
    de_re: PinDriver<'d, Output>,
    /// Set to true only by the Phase 3 scan, once the register mapping for
    /// this channel is recorded in the repo and compiled in.
    pub verified: bool,
    /// Slave id to talk to (inverter: TBD by scan; packs: Pack 1 master).
    pub slave_id: u8,
    /// Instant of the last successful read on this channel. Drives
    /// `Modbus::link_live` and the fail-safe generator re-lock (PLAN.md §7).
    pub last_ok: Option<Instant>,
    /// Baud the UART currently runs at. Tracked so a brand change can
    /// reconfigure live (`set_baud`) instead of waiting for reboot.
    pub baud: u32,
}

impl<'d> Rs485Channel<'d> {
    pub fn new<U: Uart + 'd>(
        uart: U,
        tx: AnyIOPin<'d>,
        rx: AnyIOPin<'d>,
        de_re: AnyIOPin<'d>,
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
            baud: baud.0,
        })
    }

    /// Reconfigure the UART to a new baud live (brand change to a
    /// different-baud device — no reboot). Call only between
    /// transactions, never mid-poll: the poll thread owns this
    /// channel, so calling from its brand-change path quiesces
    /// polling by construction. DE drops to receive, any partial
    /// frame clocked in at the old baud is discarded, and `last_ok`
    /// clears so the link reads honestly dead until the new device
    /// answers. On error the tracked baud is left unchanged.
    pub fn set_baud(&mut self, baud: u32) -> Result<(), ModbusError> {
        if baud == self.baud {
            return Ok(());
        }
        self.de_re.set_low()?;
        self.uart
            .change_baudrate(Hertz(baud))
            .map_err(|_| ModbusError::Uart)?;
        let _ = self.uart.clear_rx();
        self.baud = baud;
        self.last_ok = None;
        Ok(())
    }

    /// Read `count` input/holding registers starting at `addr`.
    /// Returns the register values (big-endian u16s).
    /// The transaction core lives in common (`UartIo` below adapts this
    /// channel to it); only the `last_ok` bookkeeping stays here.
    pub fn read_registers(
        &mut self,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError> {
        let n = common::read_registers(self, self.slave_id, fc, addr, count, out)?;
        self.last_ok = Some(Instant::now());
        Ok(n)
    }

    /// Write one holding register. Refused while the mapping is unverified.
    pub fn write_register(&mut self, addr: u16, value: u16) -> Result<(), ModbusError> {
        if !self.verified {
            log::warn!(
                "modbus: write to 0x{:04x} refused — mapping not verified",
                addr
            );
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
        let n = common::transact(
            self,
            self.slave_id,
            &req,
            &mut resp,
            Duration::from_millis(500),
        )?;
        if n != 5 || resp[0] != FC_WRITE_SINGLE {
            return Err(ModbusError::BadFrame);
        }
        Ok(())
    }
}

/// Adapt this channel to the common Modbus transaction core: raw UART
/// reads/writes plus the mandatory DE/RE direction pin.
impl<'d> UartIo for Rs485Channel<'d> {
    fn read(&mut self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, ModbusError> {
        self.uart
            .read(buf, timeout_ms)
            .map_err(|_| ModbusError::Uart)
    }

    fn write(&mut self, buf: &[u8]) -> Result<usize, ModbusError> {
        self.uart.write(buf).map_err(|_| ModbusError::Uart)
    }

    fn wait_tx_done(&mut self, timeout_ms: u32) -> Result<(), ModbusError> {
        self.uart
            .wait_tx_done(timeout_ms)
            .map_err(|_| ModbusError::Uart)
    }

    fn set_de(&mut self, high: bool) -> Result<(), ModbusError> {
        if high {
            self.de_re.set_high()
        } else {
            self.de_re.set_low()
        }
        .map_err(|_| ModbusError::Uart)
    }
}

/// The two channels. UART numbers / pins are placeholders (PLAN.md Q1):
/// set them from the board schematic once the isolated RS485 transceivers
/// are wired. Until then the tasks report "no link" and the UI stays stale.
pub struct Modbus {
    pub inverter: Option<Rs485Channel<'static>>,
    pub packs: Option<Rs485Channel<'static>>,
}

/// The gateway and the boot scanner read through this `Modbus`: one
/// `read` per bus, the slave id set per call. A missing channel
/// answers `Timeout` — a dead bus, not a crash — so the poll loop
/// keeps stepping the other bus and the UI shows stale readings.
impl ScanTransport for Modbus {
    fn read(
        &mut self,
        bus: Bus,
        slave: u8,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError> {
        let ch = match bus {
            Bus::Inverter => self.inverter.as_mut(),
            Bus::Packs => self.packs.as_mut(),
        };
        let Some(ch) = ch else {
            return Err(ModbusError::Timeout);
        };
        ch.slave_id = slave;
        ch.read_registers(fc, addr, count, out)
    }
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
    /// the poll thread keeps `last_ok` fresh, so this is false exactly
    /// when the bus is dead — the safe answer.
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
