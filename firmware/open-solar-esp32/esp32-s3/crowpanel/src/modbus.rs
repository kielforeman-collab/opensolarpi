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
//! Until the Phase 3 scan runs, every poll is a read-only probe and the
//! UI stays on demo data. That is the correct behaviour, not a bug.
//!
//! VERIFY (Phase 3 scan): slave ids, baud rate, and every register
//! address below are placeholders. The scan records the real map in the
//! repo first; only then does `poll_live` map readings into the model.

use open_solar_esp32_model as m;

/// Modbus function codes we use (read-only).
pub const FC_READ_HOLDING: u8 = 0x03;
pub const FC_READ_INPUT: u8 = 0x04;

/// Slave id of the RX-12K inverter on the shared bus.
/// VERIFY — convention from the build schematic; the Phase 3 scan
/// confirms it (probe tries 1 first, then falls back to a full scan).
pub const SLAVE_INVERTER: u8 = 1;
/// Slave id of the BMS master pack (Pack 1) on the shared bus.
/// VERIFY — same caveat.
pub const SLAVE_BMS: u8 = 2;

/// Baud rate for the shared bus. VERIFY — the RX-12K and the BMS must
/// agree; if they do not, they cannot share a bus (see module docs).
pub const BUS_BAUD: u32 = 9600;

/// UART1 pins to the isolated RS485 module (Elecrow wiki).
pub const UART_TX_GPIO: i32 = 43;
pub const UART_RX_GPIO: i32 = 44;
/// Direction pin for modules that need one (auto-direction modules
/// need none — pass `None` for `de` in that case).
pub const UART_DE_GPIO: i32 = 38;

/// A Modbus transaction failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModbusError {
    /// No response within the timeout (nothing wired, or wrong slave id).
    Timeout,
    /// Response CRC did not match.
    BadCrc,
    /// Response was too short / malformed.
    BadFrame,
    /// UART error.
    Uart,
}

/// Build a read-registers request frame: [slave][fc][addr hi][addr lo]
/// [count hi][count lo][crc lo][crc hi]. Pure — unit-tested on host.
pub fn build_read_frame(slave: u8, fc: u8, addr: u16, count: u16) -> [u8; 8] {
    let mut f = [0u8; 8];
    f[0] = slave;
    f[1] = fc;
    f[2] = (addr >> 8) as u8;
    f[3] = (addr & 0xff) as u8;
    f[4] = (count >> 8) as u8;
    f[5] = (count & 0xff) as u8;
    let crc = m::crc16_modbus(&f[..6]);
    f[6] = (crc & 0xff) as u8;
    f[7] = (crc >> 8) as u8;
    f
}

/// Parse a read-registers response frame (full frame incl. slave id and
/// CRC) into register values. Pure — unit-tested on host.
/// Expects `frame` to hold exactly one complete response.
pub fn parse_read_response(
    frame: &[u8],
    expect_slave: u8,
    expect_fc: u8,
    count: u16,
) -> Result<Vec<u16>, ModbusError> {
    if frame.len() < 5 {
        return Err(ModbusError::BadFrame);
    }
    if frame[0] != expect_slave || frame[1] != expect_fc {
        return Err(ModbusError::BadFrame);
    }
    let crc = m::crc16_modbus(&frame[..frame.len() - 2]);
    let got = frame[frame.len() - 2] as u16 | ((frame[frame.len() - 1] as u16) << 8);
    if got != crc {
        return Err(ModbusError::BadCrc);
    }
    let bytes = frame[2] as usize;
    if bytes != count as usize * 2 || frame.len() != 3 + bytes + 2 {
        return Err(ModbusError::BadFrame);
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        out.push(((frame[3 + i * 2] as u16) << 8) | (frame[4 + i * 2] as u16));
    }
    Ok(out)
}

/// The shared bus (ESP32-S3 only): UART1 plus an optional DE/RE pin.
///
/// `verified` stays false until the Phase 3 scan records the register
/// map in the repo and it is compiled in. While false, `poll_live`
/// refuses to map anything — the UI stays on demo data.
#[cfg(target_os = "espidf")]
pub struct SharedBus<'d> {
    uart: esp_idf_hal::uart::UartDriver<'d>,
    de_re: Option<esp_idf_hal::gpio::PinDriver<'d, esp_idf_hal::gpio::Output>>,
    /// Set to true only by the Phase 3 scan.
    pub verified: bool,
    /// Instant of the last successful read on this bus.
    pub last_ok: Option<std::time::Instant>,
}

#[cfg(target_os = "espidf")]
impl<'d> SharedBus<'d> {
    pub fn new<U: esp_idf_hal::uart::Uart + 'd>(
        uart: U,
        tx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        rx: esp_idf_svc::hal::gpio::AnyIOPin<'d>,
        de: Option<esp_idf_svc::hal::gpio::AnyIOPin<'d>>,
    ) -> Result<Self, ModbusError> {
        use esp_idf_hal::gpio::PinDriver;
        use esp_idf_hal::uart::config::Config;
        use esp_idf_hal::units::Hertz;

        let config = Config::new().baudrate(Hertz(BUS_BAUD));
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
        })
    }

    /// One Modbus RTU transaction: send the frame, wait for the response.
    /// `request` is the PDU without slave id / CRC; `response` is filled
    /// with the response PDU (function + data). Returns the PDU length.
    fn transact(
        &mut self,
        slave: u8,
        request: &[u8],
        response: &mut [u8],
        timeout: std::time::Duration,
    ) -> Result<usize, ModbusError> {
        // Flush any stale bytes first.
        let mut junk = [0u8; 64];
        while let Ok(n) = self.uart.read(&mut junk, 1) {
            if n == 0 {
                break;
            }
        }
        // Build the frame: [slave][pdu][crc lo][crc hi].
        let mut frame = [0u8; 264];
        frame[0] = slave;
        frame[1..1 + request.len()].copy_from_slice(request);
        let crc = m::crc16_modbus(&frame[..1 + request.len()]);
        frame[1 + request.len()] = (crc & 0xff) as u8;
        frame[2 + request.len()] = (crc >> 8) as u8;
        let len = request.len() + 3;

        // Transmit: DE high, write, wait for the TX FIFO to drain, DE low.
        if let Some(de) = &mut self.de_re {
            de.set_high().map_err(|_| ModbusError::Uart)?;
        }
        self.uart
            .write(&frame[..len])
            .map_err(|_| ModbusError::Uart)?;
        self.uart
            .wait_tx_done(timeout.as_millis() as u32)
            .map_err(|_| ModbusError::Uart)?;
        if let Some(de) = &mut self.de_re {
            de.set_low().map_err(|_| ModbusError::Uart)?;
        }

        // Receive: slave id + PDU + CRC.
        let mut n = 0usize;
        let deadline = std::time::Instant::now() + timeout;
        while n < response.len() + 3 {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() {
                return Err(ModbusError::Timeout);
            }
            match self.uart.read(
                &mut response[n..],
                remain.min(std::time::Duration::from_millis(50)).as_millis() as u32,
            ) {
                Ok(0) => continue,
                Ok(mm) => n += mm,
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
        if n < 5 || response[0] != slave {
            return Err(ModbusError::BadFrame);
        }
        let crc = m::crc16_modbus(&response[..n - 2]);
        if response[n - 2] as u16 | ((response[n - 1] as u16) << 8) != crc {
            return Err(ModbusError::BadCrc);
        }
        let pdu_len = n - 3;
        response.copy_within(1..1 + pdu_len, 0);
        Ok(pdu_len)
    }

    /// Read `count` input/holding registers starting at `addr` from
    /// `slave`. Returns the register values (big-endian u16s).
    pub fn read_registers(
        &mut self,
        slave: u8,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError> {
        let req = [
            fc,
            (addr >> 8) as u8,
            (addr & 0xff) as u8,
            (count >> 8) as u8,
            (count & 0xff) as u8,
        ];
        let mut resp = [0u8; 256];
        let n = self.transact(
            slave,
            &req,
            &mut resp,
            std::time::Duration::from_millis(500),
        )?;
        if n < 2 || resp[0] != fc {
            return Err(ModbusError::BadFrame);
        }
        let bytes = resp[1] as usize;
        let got = (bytes / 2).min(out.len()).min(count as usize);
        for i in 0..got {
            out[i] = ((resp[2 + i * 2] as u16) << 8) | (resp[3 + i * 2] as u16);
        }
        self.last_ok = Some(std::time::Instant::now());
        Ok(got)
    }

    /// Probe which slaves answer on the shared bus: read one input
    /// register (address 0) from each id in `slave_ids`. Read-only and
    /// harmless — the Phase 3 entry point. Returns the answering ids.
    /// The caller logs the result; answering does NOT make the link
    /// live for the UI (the register map is still unverified).
    pub fn probe_slaves(&mut self, slave_ids: std::ops::RangeInclusive<u8>) -> Vec<u8> {
        let mut found = Vec::new();
        let mut regs = [0u16; 1];
        for id in slave_ids {
            match self.read_registers(id, FC_READ_INPUT, 0, 1, &mut regs) {
                Ok(_) => {
                    log::info!("modbus: slave {} answers", id);
                    found.push(id);
                }
                Err(ModbusError::Timeout) => {}
                Err(e) => log::debug!("modbus: slave {} -> {:?}", id, e),
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_frame_has_correct_crc() {
        // Known vector: slave 1, FC 03, addr 0x0000, count 1.
        // CRC-16/Modbus of 01 03 00 00 00 01 is 0x0A84, transmitted
        // low byte first: 84 0A.
        let f = build_read_frame(1, FC_READ_HOLDING, 0x0000, 1);
        assert_eq!(f, [0x01, 0x03, 0x00, 0x00, 0x00, 0x01, 0x84, 0x0A]);
    }

    #[test]
    fn parse_response_round_trips() {
        let req = build_read_frame(SLAVE_INVERTER, FC_READ_INPUT, 0, 2);
        assert_eq!(req[0], SLAVE_INVERTER);
        // Fake a response: slave 1, FC 04, 4 bytes, regs 0x1234 0x5678.
        let mut resp = vec![0x01, 0x04, 0x04, 0x12, 0x34, 0x56, 0x78];
        let crc = m::crc16_modbus(&resp);
        resp.push((crc & 0xff) as u8);
        resp.push((crc >> 8) as u8);
        let regs = parse_read_response(&resp, 1, FC_READ_INPUT, 2).unwrap();
        assert_eq!(regs, vec![0x1234, 0x5678]);
    }

    #[test]
    fn parse_response_rejects_bad_crc_and_wrong_slave() {
        let mut resp = vec![0x01, 0x04, 0x02, 0x00, 0x01, 0x00, 0x00];
        // Corrupt the CRC.
        resp[5] ^= 0xff;
        assert_eq!(
            parse_read_response(&resp, 1, FC_READ_INPUT, 1),
            Err(ModbusError::BadCrc)
        );
        // Correct CRC, wrong slave.
        let mut resp = vec![0x02, 0x04, 0x02, 0x00, 0x01];
        let crc = m::crc16_modbus(&resp);
        resp.push((crc & 0xff) as u8);
        resp.push((crc >> 8) as u8);
        assert_eq!(
            parse_read_response(&resp, 1, FC_READ_INPUT, 1),
            Err(ModbusError::BadFrame)
        );
    }
}
