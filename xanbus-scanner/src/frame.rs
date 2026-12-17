//! Xanbus frame model: 29-bit extended CAN ID, J1939-style layout.
//!
//! Established by the PDLite decompile (docs/xanbus-capture-plan.md §15):
//! 250 kbit/s, 29-bit extended frames, Priority (3 bits) / PGN (17 bits
//! read; 18-bit field with reserved+data-page bits) / Source Address
//! (8 bits), little-endian payloads, PDU1 vs PDU2 distinction with the
//! PGN masked by 0xFFF00 for PDU1.

use std::fmt;
use std::time::SystemTime;

/// One captured CAN frame with its capture timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Microseconds since the Unix epoch (capture time; replay logs keep
    /// their recorded timestamps).
    pub timestamp_us: u64,
    /// 29-bit extended CAN identifier.
    pub id: u32,
    /// Payload, 0..=8 bytes (classical CAN).
    pub data: Vec<u8>,
}

impl Frame {
    pub fn new(timestamp_us: u64, id: u32, data: Vec<u8>) -> Result<Self, FrameError> {
        if id > 0x1FFF_FFFF {
            return Err(FrameError::IdOutOfRange(id));
        }
        if data.len() > 8 {
            return Err(FrameError::PayloadTooLong(data.len()));
        }
        Ok(Self {
            timestamp_us,
            id,
            data,
        })
    }

    pub fn now(id: u32, data: Vec<u8>) -> Result<Self, FrameError> {
        let us = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);
        Self::new(us, id, data)
    }

    pub fn header(&self) -> Header {
        Header::decode(self.id)
    }

    pub fn data_hex(&self) -> String {
        self.data.iter().map(|b| format!("{b:02X}")).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    IdOutOfRange(u32),
    PayloadTooLong(usize),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::IdOutOfRange(id) => write!(f, "CAN id {id:#x} exceeds 29 bits"),
            FrameError::PayloadTooLong(n) => write!(f, "payload {n} bytes exceeds classical CAN 8"),
        }
    }
}
impl std::error::Error for FrameError {}

/// Decoded 29-bit J1939-style identifier.
///
/// Bit layout: priority 28..26, reserved 25, data page 24,
/// PDU format (PF) 23..16, PDU specific (PS) 15..8, source address 7..0.
/// PF < 240 => PDU1 (destination-specific; PS is the destination address,
/// PGN = PF<<8). PF >= 240 => PDU2 (broadcast; PS is the group extension,
/// PGN = PF<<8 | PS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub priority: u8,
    pub pgn: u32,
    pub source_address: u8,
    /// PDU1 only: destination address (the PS byte).
    pub destination_address: Option<u8>,
    pub pdu1: bool,
}

impl Header {
    pub fn decode(id: u32) -> Self {
        let priority = ((id >> 26) & 0x7) as u8;
        let pf = ((id >> 16) & 0xFF) as u8;
        let ps = ((id >> 8) & 0xFF) as u8;
        let source_address = (id & 0xFF) as u8;
        // Reserved + data-page bits (25..24) are part of the 18-bit PGN
        // field in J1939; PDLite reads a 17-bit PGN. Keep both bits so
        // catalogue PGNs like 0x1F0C4 (data page set) match.
        let dp = (id >> 24) & 0x3;
        let pdu1 = pf < 240;
        let pgn = if pdu1 {
            (dp << 16) | ((pf as u32) << 8)
        } else {
            (dp << 16) | ((pf as u32) << 8) | ps as u32
        };
        Self {
            priority,
            pgn,
            source_address,
            destination_address: if pdu1 { Some(ps) } else { None },
            pdu1,
        }
    }

    /// Rebuild the 29-bit ID. For PDU1 the caller supplies the destination.
    pub fn encode(&self) -> u32 {
        let ps = if self.pdu1 {
            self.destination_address.unwrap_or(0xFF) as u32
        } else {
            self.pgn & 0xFF
        };
        ((self.priority as u32 & 0x7) << 26)
            | ((self.pgn & 0x3_0000) << 8)
            | ((self.pgn & 0xFF00) << 8)
            | (ps << 8)
            | self.source_address as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdu2_battery_status_id() {
        // Priority 6, PGN 0x1F0C4, SA 0x80.
        let id = (6 << 26) | (0x1F0C4 << 8) | 0x80;
        let h = Header::decode(id);
        assert_eq!(h.priority, 6);
        assert_eq!(h.pgn, 0x1F0C4);
        assert_eq!(h.source_address, 0x80);
        assert!(!h.pdu1);
        assert_eq!(h.destination_address, None);
        assert_eq!(h.encode(), id);
    }

    #[test]
    fn pdu1_address_claim_id() {
        // PGN 0xEE00 is PDU1 (PF=0xEE < 240): PS byte is destination (0xFF
        // broadcast for address claim).
        let id = (6 << 26) | (0xEE << 16) | (0xFF << 8) | 0x42;
        let h = Header::decode(id);
        assert_eq!(h.pgn, 0xEE00);
        assert!(h.pdu1);
        assert_eq!(h.destination_address, Some(0xFF));
        assert_eq!(h.source_address, 0x42);
        assert_eq!(h.encode(), id);
    }

    #[test]
    fn pdu1_config_pgn_masks_destination() {
        // 0x10100 DC source config: PF=0x01, destination varies per target;
        // PGN must not absorb the destination byte.
        let id = (3 << 26) | (1 << 24) | (0x01 << 16) | (0x55 << 8) | 0x10;
        let h = Header::decode(id);
        assert_eq!(h.pgn, 0x10100);
        assert_eq!(h.destination_address, Some(0x55));
        assert_eq!(h.encode(), id);
    }

    #[test]
    fn frame_validation() {
        assert!(Frame::new(0, 0x2000_0000, vec![]).is_err());
        assert!(Frame::new(0, 0x1FFF_FFFF, vec![0; 9]).is_err());
        assert!(Frame::new(0, 0x1FFF_FFFF, vec![0; 8]).is_ok());
    }
}
