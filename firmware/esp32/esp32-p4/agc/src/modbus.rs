//! Modbus RTU master over the isolated RS485 channels (PLAN.md §5).
//!
//! Twin of the slint channel (`../../esp32-p4/slint/src/modbus.rs`):
//! two UARTs, one per channel, each with a DE/RE direction GPIO:
//!   - Channel A (UART1): RX-12K inverter (brand facts in
//!     `open_solar_esp32_common::inverters::ruixu`; registers TBD
//!     by the Phase 3 scan).
//!   - Channel B (UART2): battery-pack bus via Pack 1 master (BMS registers
//!     TBD by the Phase 3 scan).
//!
//! The AGC binary never writes — there is no `write_register` here at
//! all (slint keeps one behind its `verified` gate; this variant has no
//! write path). The generator Start/Stop stays locked until a live scan
//! has proven the register mapping safe (PLAN.md §7).
//!
//! The channels feed the common gateway (`Gateway::step` in main.rs,
//! Phase 4): one poll per bus per step, round-robin. Until the scan
//! runs, every read returns `Err(LinkDown)` and the UI shows stale
//! ("—") readings. That is the correct behaviour, not a bug.
//!
//! TODO (follow-up): the channel struct is a copy of slint's — move
//! `Rs485Channel` into `open-solar-esp32-common` so both P4 variants
//! share one implementation. Deferred because the move would touch
//! ESP-only code that cannot be host-verified.

#[cfg(target_os = "espidf")]
use open_solar_esp32_common::modbus as common;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::modbus::ModbusError;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::modbus::UartIo;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::scanner::{Bus, ScanTransport};
#[cfg(target_os = "espidf")]
use open_solar_esp32_model as m;

#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

/// RS485 UART pins (PLAN.md Q1 — UNVERIFIED placeholders). Set them
/// from the board schematic once the isolated RS485 transceivers are
/// wired. `main.rs` opens exactly these pins and logs them at boot, so
/// a wrong pin fails safe (no link, stale readings), never a crash.
/// Same pins as the slint variant — the two binaries never run at once.
#[cfg(target_os = "espidf")]
pub const UART1_TX_GPIO: u8 = 4;
#[cfg(target_os = "espidf")]
pub const UART1_RX_GPIO: u8 = 5;
#[cfg(target_os = "espidf")]
pub const UART1_DE_GPIO: u8 = 6;
#[cfg(target_os = "espidf")]
pub const UART2_TX_GPIO: u8 = 9;
#[cfg(target_os = "espidf")]
pub const UART2_RX_GPIO: u8 = 10;
#[cfg(target_os = "espidf")]
pub const UART2_DE_GPIO: u8 = 11;

/// Slave id of the Pack 1 BMS master on the pack bus (crowpanel's
/// `SLAVE_BMS`). VERIFY against the install — the boot scan confirms
/// whether the master answers at this id.
#[cfg(target_os = "espidf")]
pub const SLAVE_PACK_MASTER: u8 = 2;

/// One RS485 channel: a UART plus a DE/RE direction pin.
#[cfg(target_os = "espidf")]
pub struct Rs485Channel<'d> {
    uart: esp_idf_hal::uart::UartDriver<'d>,
    de_re: esp_idf_hal::gpio::PinDriver<'d, esp_idf_hal::gpio::Output>,
    /// Slave id to talk to (inverter: TBD by scan; packs: Pack 1 master).
    pub slave_id: u8,
    /// Instant of the last successful read on this channel. Drives
    /// `Modbus::link_live` and the fail-safe generator re-lock (PLAN.md §7).
    pub last_ok: Option<Instant>,
    /// Baud the UART currently runs at. Tracked so a brand change can
    /// reconfigure live (`set_baud`) instead of waiting for reboot.
    pub baud: u32,
}

#[cfg(target_os = "espidf")]
impl<'d> Rs485Channel<'d> {
    pub fn new<U: esp_idf_hal::uart::Uart + 'd>(
        uart: U,
        tx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        rx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        de_re: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        baud: esp_idf_hal::units::Hertz,
    ) -> Result<Self, ModbusError> {
        use esp_idf_hal::gpio::{Output, PinDriver};
        use esp_idf_hal::uart::{config::Config, UartDriver};
        let config = Config::new().baudrate(baud);
        let driver = UartDriver::new(
            uart,
            tx,
            rx,
            None::<esp_idf_svc::hal::gpio::AnyIOPin>,
            None::<esp_idf_svc::hal::gpio::AnyIOPin>,
            &config,
        )?;
        let mut de_re = PinDriver::output(de_re)?;
        de_re.set_low()?; // receive mode
        Ok(Self {
            uart: driver,
            de_re,
            slave_id: 1,
            last_ok: None,
            baud: baud.0,
        })
    }

    /// Reconfigure the UART to a new baud live (brand change to a
    /// different-baud device — no reboot). Call only between
    /// transactions, never mid-poll: the main loop owns this
    /// channel, so calling from its brand-change path quiesces
    /// polling by construction. DE drops to receive, any partial
    /// frame clocked in at the old baud is discarded, and `last_ok`
    /// clears so the link reads honestly dead until the new device
    /// answers. On error the tracked baud is left unchanged.
    pub fn set_baud(&mut self, baud: u32) -> Result<(), ModbusError> {
        if baud == self.baud {
            return Ok(());
        }
        self.de_re.set_low().map_err(|_| ModbusError::Uart)?;
        self.uart
            .change_baudrate(esp_idf_hal::units::Hertz(baud))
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
}

/// Adapt this channel to the common Modbus transaction core: raw UART
/// reads/writes plus the mandatory DE/RE direction pin.
#[cfg(target_os = "espidf")]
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
    #[cfg(target_os = "espidf")]
    pub inverter: Option<Rs485Channel<'static>>,
    #[cfg(target_os = "espidf")]
    pub packs: Option<Rs485Channel<'static>>,
}

impl Modbus {
    pub fn unconfigured() -> Self {
        Self {
            #[cfg(target_os = "espidf")]
            inverter: None,
            #[cfg(target_os = "espidf")]
            packs: None,
        }
    }

    /// True while a channel is actively communicating: a channel exists
    /// and its last good read is within the staleness window. This is the
    /// live-link half of the fail-safe generator re-lock (PLAN.md §7);
    /// the poll loop keeps `last_ok` fresh, so this is false exactly
    /// when the bus is dead — the safe answer.
    #[cfg(target_os = "espidf")]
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

/// The gateway and the boot scanner read through this `Modbus`: one
/// `read` per bus, the slave id set per call. A missing channel
/// answers `Timeout` — a dead bus, not a crash — so the poll loop
/// keeps stepping the other bus and the UI shows stale readings.
#[cfg(target_os = "espidf")]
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
