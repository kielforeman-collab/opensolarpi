//! Modbus RTU master over isolated RS485 (PLAN.md §5).
//!
//! The frame layer is shared by every variant: function codes, the
//! request/response frame helpers (pure, host-tested), and the RTU
//! transaction core (`transact` / `read_registers`) over a `UartIo`
//! transport. What stays in the variant crates is the channel shape:
//!
//! - slint: two channels (UART1 inverter, UART2 packs), each with its
//!   own DE/RE pin and slave id, plus the guarded `write_register`.
//! - crowpanel: one shared bus (UART1, two slaves, optional DE pin).
//!
//! The 51.2 V battery track never connects to these boards; only the
//! isolated A/B signals cross the barrier. Nothing here writes to the
//! inverter or packs until a live scan has proven the register mapping
//! safe (§4) — the crowpanel crate has no write function at all, and
//! slint's `write_register` refuses while its channel is unverified.

use open_solar_esp32_model as m;

#[cfg(target_os = "espidf")]
use std::time::Duration;

/// Modbus function codes we use (read-only, except FC_WRITE_SINGLE
/// in slint, which is refused while the mapping is unverified).
pub const FC_READ_HOLDING: u8 = 0x03;
pub const FC_READ_INPUT: u8 = 0x04;
pub const FC_WRITE_SINGLE: u8 = 0x06;

/// A Modbus transaction failure.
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

#[cfg(target_os = "espidf")]
impl From<esp_idf_hal::sys::EspError> for ModbusError {
    fn from(_: esp_idf_hal::sys::EspError) -> Self {
        ModbusError::Uart
    }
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

/// The UART half of a Modbus channel: raw reads/writes plus the DE/RE
/// direction pin. Implemented by each variant's channel struct over its
/// `UartDriver` (+ `PinDriver`, or a no-op `set_de` for auto-direction
/// modules). All errors are already `ModbusError`.
#[cfg(target_os = "espidf")]
pub trait UartIo {
    /// Read up to `buf.len()` bytes, waiting at most `timeout_ms`.
    fn read(&mut self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, ModbusError>;
    /// Write all of `buf`.
    fn write(&mut self, buf: &[u8]) -> Result<usize, ModbusError>;
    /// Wait for the TX FIFO to drain, at most `timeout_ms`.
    fn wait_tx_done(&mut self, timeout_ms: u32) -> Result<(), ModbusError>;
    /// Drive DE high (transmit) or low (receive). No-op for
    /// auto-direction modules.
    fn set_de(&mut self, high: bool) -> Result<(), ModbusError>;
}

/// One Modbus RTU transaction: send the frame, wait for the response.
/// `request` is the PDU without slave id / CRC; `response` is filled
/// with the response PDU (function + data). Returns the PDU length.
#[cfg(target_os = "espidf")]
pub fn transact(
    io: &mut impl UartIo,
    slave: u8,
    request: &[u8],
    response: &mut [u8],
    timeout: Duration,
) -> Result<usize, ModbusError> {
    // Flush any stale bytes first.
    let mut junk = [0u8; 64];
    while let Ok(n) = io.read(&mut junk, 1) {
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
    io.set_de(true)?;
    io.write(&frame[..len])?;
    io.wait_tx_done(timeout.as_millis() as u32)?;
    io.set_de(false)?;

    // Receive: slave id + PDU + CRC. 3.5-char gap is handled by the
    // slave; we just wait for the full frame with a deadline.
    let mut n = 0usize;
    let deadline = std::time::Instant::now() + timeout;
    while n < response.len() + 3 {
        let remain = deadline.saturating_duration_since(std::time::Instant::now());
        if remain.is_zero() {
            return Err(ModbusError::Timeout);
        }
        match io.read(
            &mut response[n..],
            remain.min(Duration::from_millis(50)).as_millis() as u32,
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
    // Copy the PDU (without slave id / CRC) to the front of `response`
    // and return its length.
    let pdu_len = n - 3;
    response.copy_within(1..1 + pdu_len, 0);
    Ok(pdu_len)
}

/// Read `count` input/holding registers starting at `addr` from
/// `slave`. Returns the register values (big-endian u16s).
#[cfg(target_os = "espidf")]
pub fn read_registers(
    io: &mut impl UartIo,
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
    let n = transact(io, slave, &req, &mut resp, Duration::from_millis(500))?;
    if n < 2 || resp[0] != fc {
        return Err(ModbusError::BadFrame);
    }
    let bytes = resp[1] as usize;
    let got = (bytes / 2).min(out.len()).min(count as usize);
    for i in 0..got {
        out[i] = ((resp[2 + i * 2] as u16) << 8) | (resp[3 + i * 2] as u16);
    }
    Ok(got)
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
        let req = build_read_frame(1, FC_READ_INPUT, 0, 2);
        assert_eq!(req[0], 1);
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
