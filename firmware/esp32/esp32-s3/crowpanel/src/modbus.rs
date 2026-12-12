//! Modbus RTU master over the single shared RS485 bus (CrowPanel).
//!
//! One bus, two slaves (the schematic's Basic build): the RX-12K inverter
//! and the BMS master pack hang on the same two wires, each with its own
//! slave id, and the panel polls them one at a time — ask the inverter,
//! wait for the answer, ask the BMS, loop back. That is the normal
//! Modbus multidrop model; a shared bus only works if both devices run
//! the same baud rate, parity and stop bits, and each has a unique
//! address. If the scan finds different baud rates, the second bus
//! (UART2) is the fallback — the code is structured so a second
//! `SharedBus` is addable without touching the first.
//!
//! The 51.2 V battery track never connects to this board; only the
//! isolated A/B signals cross the barrier. Nothing here writes to the
//! inverter or packs until a live scan has proven the register mapping
//! safe (PLAN.md §4) — there is no write function at all in this crate.
//! The bus feeds the common gateway (`Gateway::step` in main.rs,
//! Phase 4): one poll per bus per step, round-robin, slave id per call.
//! Until the scan runs, every poll is a read-only probe and the UI
//! shows stale ("—") readings. That is the correct behaviour, not a bug.
//!
//! VERIFY (Phase 3 scan): slave ids, baud rate, and every register
//! address below are placeholders. The scan records the real map in the
//! repo first; only then do the gateway's decoded values mean anything.

#[cfg(target_os = "espidf")]
use open_solar_esp32_common::modbus as common;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::modbus::{ModbusError, UartIo};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::scanner::{Bus, ScanTransport};

/// Slave id of the RX-12K inverter on the shared bus lives in the
/// brand module: `open_solar_esp32_common::inverters::ruixu::SLAVE_ID`
/// (placeholder from the build schematic — the Phase 3 scan confirms
/// it; the probe tries it first, then falls back to a full scan).
/// Slave id of the BMS master pack (Pack 1) on the shared bus.
/// VERIFY — same caveat.
pub const SLAVE_BMS: u8 = 2;

/// Default baud for the shared bus when neither selected brand
/// publishes RTU settings. The bus is created at the plan's agreed
/// baud (`PollPlan::shared_baud`) and reconfigured live on brand
/// change (`SharedBus::set_baud`) — no reboot. VERIFY — the RX-12K
/// and the BMS must agree; if they do not, they cannot share a bus
/// (see module docs).
pub const BUS_BAUD: u32 = 9600;

/// UART1 pins to the isolated RS485 module (Elecrow wiki).
pub const UART_TX_GPIO: i32 = 43;
pub const UART_RX_GPIO: i32 = 44;
/// Direction pin for modules that need one (auto-direction modules
/// need none — pass `None` for `de` in that case).
pub const UART_DE_GPIO: i32 = 38;

/// The shared bus (ESP32-S3 only): UART1 plus an optional DE/RE pin.
///
/// `verified` stays false until the Phase 3 scan records the register
/// map in the repo and it is compiled in. While false, the gateway
/// decodes nothing — the UI shows stale ("—") readings.
#[cfg(target_os = "espidf")]
pub struct SharedBus<'d> {
    uart: esp_idf_hal::uart::UartDriver<'d>,
    de_re: Option<esp_idf_hal::gpio::PinDriver<'d, esp_idf_hal::gpio::Output>>,
    /// Set to true only by the Phase 3 scan.
    pub verified: bool,
    /// Instant of the last successful read on this bus.
    pub last_ok: Option<std::time::Instant>,
    /// Baud the UART currently runs at. Tracked so a brand change can
    /// reconfigure live (`set_baud`) instead of waiting for reboot.
    pub baud: u32,
}

#[cfg(target_os = "espidf")]
impl<'d> SharedBus<'d> {
    pub fn new<U: esp_idf_hal::uart::Uart + 'd>(
        uart: U,
        tx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        rx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        de: Option<esp_idf_svc::hal::gpio::AnyIOPin<'d>>,
        baud: u32,
    ) -> Result<Self, ModbusError> {
        use esp_idf_hal::gpio::PinDriver;
        use esp_idf_hal::uart::config::Config;
        use esp_idf_hal::units::Hertz;

        let config = Config::new().baudrate(Hertz(baud));
        let driver = esp_idf_hal::uart::UartDriver::new(
            uart,
            tx,
            rx,
            None::<esp_idf_svc::hal::gpio::AnyIOPin>,
            None::<esp_idf_svc::hal::gpio::AnyIOPin>,
            &config,
        )
        .map_err(|_| ModbusError::Uart)?;
        let mut de_re = match de {
            Some(pin) => {
                let mut d = PinDriver::output(pin).map_err(|_| ModbusError::Uart)?;
                d.set_low().map_err(|_| ModbusError::Uart)?; // receive mode
                Some(d)
            }
            None => None, // auto-direction module: nothing to drive
        };
        let _ = &mut de_re;
        Ok(Self {
            uart: driver,
            de_re,
            verified: false,
            last_ok: None,
            baud,
        })
    }

    /// Reconfigure the UART to a new baud live (brand change to a
    /// different-baud device — no reboot). Call only between
    /// transactions, never mid-poll: the main loop owns this bus,
    /// so calling from its brand-change path quiesces polling by
    /// construction. DE drops to receive, any partial frame clocked
    /// in at the old baud is discarded, and `last_ok` clears so the
    /// link reads honestly dead until the new device answers. On
    /// error the tracked baud is left unchanged.
    pub fn set_baud(&mut self, baud: u32) -> Result<(), ModbusError> {
        if baud == self.baud {
            return Ok(());
        }
        if let Some(de) = &mut self.de_re {
            de.set_low().map_err(|_| ModbusError::Uart)?;
        }
        self.uart
            .change_baudrate(esp_idf_hal::units::Hertz(baud))
            .map_err(|_| ModbusError::Uart)?;
        let _ = self.uart.clear_rx();
        self.baud = baud;
        self.last_ok = None;
        Ok(())
    }

    /// Read `count` input/holding registers starting at `addr` from
    /// `slave`. Returns the register values (big-endian u16s).
    /// The transaction core lives in common (`UartIo` below adapts this
    /// bus to it); only the `last_ok` bookkeeping stays here.
    pub fn read_registers(
        &mut self,
        slave: u8,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError> {
        let n = common::read_registers(self, slave, fc, addr, count, out)?;
        self.last_ok = Some(std::time::Instant::now());
        Ok(n)
    }
}

/// Adapt this bus to the common Modbus transaction core: raw UART
/// reads/writes plus the optional DE/RE direction pin (a no-op for
/// auto-direction modules).
#[cfg(target_os = "espidf")]
impl<'d> UartIo for SharedBus<'d> {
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
        if let Some(de) = &mut self.de_re {
            if high { de.set_high() } else { de.set_low() }.map_err(|_| ModbusError::Uart)?;
        }
        Ok(())
    }
}

/// The gateway and the boot scanner read through this `SharedBus`:
/// one `read` per bus, the slave id selecting the device on the shared
/// wires. `Bus` only picks which device the gateway thinks it is
/// polling — both buses ride the same UART here, so the two `read`
/// arms are identical by design. A `Timeout` (no answer) is a dead
/// bus, not a crash — the poll loop keeps stepping and the UI shows
/// stale readings.
#[cfg(target_os = "espidf")]
impl<'d> ScanTransport for SharedBus<'d> {
    fn read(
        &mut self,
        _bus: Bus,
        slave: u8,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError> {
        self.read_registers(slave, fc, addr, count, out)
    }
}
