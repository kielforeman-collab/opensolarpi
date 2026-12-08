//! Read-only Modbus RTU codec & Phase 3 bus scanner for isolated RS485 #1 and #2.
//!
//! CRITICAL HONESTY RULE (PLAN.md §7, §8 Phase 3, §10 Q4/Q5):
//! - ZERO Modbus register addresses are invented or guessed here.
//! - Every register field in `RegisterMap` is `Option<u16>` initialized to `None` until the
//!   Phase 3 live hardware scan against Kiel's RX-12K and RX-LFP48100 bank populates and
//!   verifies them.
//! - Only read-only function codes (FC 0x03 Read Holding Registers, FC 0x04 Read Input Registers)
//!   are implemented. No register write function codes (0x06 / 0x10) exist in this crate until
//!   Phase 3 confirms safe addresses and Phase 5 lifts the compile-time lock.

/// Read-only Modbus RTU function codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ReadFunction {
    HoldingRegisters = 0x03,
    InputRegisters = 0x04,
}

/// Verified register map populated ONLY after Phase 3 live RS485 scan (TODO Q4/Q5).
#[derive(Debug, Clone, Copy, Default)]
pub struct RegisterMap {
    /// RS485 #1 (RUiXU RX-12K) Modbus unit ID.
    pub inverter_unit_id: Option<u8>,
    /// RS485 #2 (RX-LFP48100 master pack bus) Modbus unit ID.
    pub pack_bus_unit_id: Option<u8>,
    /// TODO(Q5): Verified holding/input register blocks for PV strings 1–4, AC output, load, SOC.
    pub pv_block_start: Option<u16>,
    pub ac_block_start: Option<u16>,
    pub pack_block_start: Option<u16>,
    /// TODO(Q4): Generator start/stop register — `None` unless Phase 3 live scan confirms it exists.
    pub gen_control_reg: Option<u16>,
}

impl RegisterMap {
    /// Unverified initial map: no addresses assumed before Phase 3 hardware scan.
    pub const fn unverified() -> Self {
        Self {
            inverter_unit_id: None,
            pack_bus_unit_id: None,
            pv_block_start: None,
            ac_block_start: None,
            pack_block_start: None,
            gen_control_reg: None,
        }
    }

    pub const fn is_verified(&self) -> bool {
        self.inverter_unit_id.is_some()
            && self.pv_block_start.is_some()
            && self.ac_block_start.is_some()
    }
}

/// Standard Modbus RTU CRC-16 (polynomial 0xA001, init 0xFFFF, little-endian on wire).
pub const fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    let mut i = 0;
    while i < data.len() {
        crc ^= data[i] as u16;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 0x0001) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        i += 1;
    }
    crc
}

/// Build an 8-byte read-only Modbus RTU request frame (zero heap allocation).
/// Caps `count` to Modbus spec maximum (125 registers per PDU).
pub fn build_read_request(
    unit_id: u8,
    func: ReadFunction,
    start_addr: u16,
    count: u16,
) -> Option<[u8; 8]> {
    if count == 0 || count > 125 {
        return None;
    }
    let mut frame = [0u8; 8];
    frame[0] = unit_id;
    frame[1] = func as u8;
    frame[2..4].copy_from_slice(&start_addr.to_be_bytes());
    frame[4..6].copy_from_slice(&count.to_be_bytes());
    let crc = crc16_modbus(&frame[0..6]);
    frame[6..8].copy_from_slice(&crc.to_le_bytes());
    Some(frame)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModbusError {
    FrameTooShort,
    CrcMismatch,
    UnitMismatch,
    FunctionMismatch,
    Exception(u8),
    ByteCountMismatch,
}

/// Validate a Modbus RTU read response and decode `u16` register values into `out` (zero alloc).
/// Returns the number of registers decoded.
pub fn parse_read_response(
    frame: &[u8],
    expected_unit: u8,
    expected_func: ReadFunction,
    out: &mut [u16],
) -> Result<usize, ModbusError> {
    if frame.len() < 5 {
        return Err(ModbusError::FrameTooShort);
    }
    let payload_len = frame.len() - 2;
    let computed = crc16_modbus(&frame[..payload_len]);
    let received = u16::from_le_bytes([frame[payload_len], frame[payload_len + 1]]);
    if computed != received {
        return Err(ModbusError::CrcMismatch);
    }
    if frame[0] != expected_unit {
        return Err(ModbusError::UnitMismatch);
    }
    let fc = frame[1];
    if fc == (expected_func as u8) | 0x80 {
        return Err(ModbusError::Exception(frame[2]));
    }
    if fc != expected_func as u8 {
        return Err(ModbusError::FunctionMismatch);
    }
    let byte_count = frame[2] as usize;
    if !byte_count.is_multiple_of(2) || frame.len() != 3 + byte_count + 2 {
        return Err(ModbusError::ByteCountMismatch);
    }
    let reg_count = byte_count / 2;
    if reg_count > out.len() {
        return Err(ModbusError::ByteCountMismatch);
    }
    for (i, slot) in out.iter_mut().take(reg_count).enumerate() {
        let off = 3 + i * 2;
        *slot = u16::from_be_bytes([frame[off], frame[off + 1]]);
    }
    Ok(reg_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unverified_register_map_invents_no_addresses() {
        let map = RegisterMap::unverified();
        assert!(!map.is_verified());
        assert!(map.gen_control_reg.is_none());
        assert!(map.pv_block_start.is_none());
    }

    #[test]
    fn modbus_rtu_crc16_and_read_roundtrip() {
        // Known vector: unit 1, FC03, addr 0x0000, count 2 -> CRC 0x0BC4 (C4 0B on wire)
        let req = build_read_request(1, ReadFunction::HoldingRegisters, 0x0000, 2).unwrap();
        assert_eq!(req, [0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B]);

        // Reject invalid count
        assert!(build_read_request(1, ReadFunction::HoldingRegisters, 0, 0).is_none());
        assert!(build_read_request(1, ReadFunction::HoldingRegisters, 0, 126).is_none());

        // Valid response: unit 1, FC03, 4 bytes -> [0x14BE, 0x0213]
        let mut resp = [0x01, 0x03, 0x04, 0x14, 0xBE, 0x02, 0x13, 0x00, 0x00];
        let crc = crc16_modbus(&resp[..7]).to_le_bytes();
        resp[7] = crc[0];
        resp[8] = crc[1];

        let mut regs = [0u16; 4];
        let n = parse_read_response(&resp, 1, ReadFunction::HoldingRegisters, &mut regs).unwrap();
        assert_eq!(n, 2);
        assert_eq!(regs[0], 0x14BE);
        assert_eq!(regs[1], 0x0213);

        // Tampered CRC rejected
        resp[4] ^= 0xFF;
        assert_eq!(
            parse_read_response(&resp, 1, ReadFunction::HoldingRegisters, &mut regs),
            Err(ModbusError::CrcMismatch)
        );
    }
}
