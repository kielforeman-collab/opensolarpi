//! Frame decoding. Only layouts actually established in the dossier get
//! field-level decoding (today: the J1939 NAME in PGN 0xEE00). Known
//! PGNs without established offsets decode to name + raw hex + the list
//! of field names we expect to find; unknown PGNs pass through raw.

use crate::catalogue::{lookup, PgnDef};
use crate::frame::Frame;
use std::fmt;

/// Sequential little-endian bit reader, mirroring PDLite's GetBits model:
/// fields are read in order from a bit cursor, multi-byte integers
/// little-endian.
pub struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    /// Read `n` bits (1..=64) little-endian bit order. None past the end.
    pub fn get_bits(&mut self, n: u32) -> Option<u64> {
        if n == 0 || n > 64 || self.bit_pos + n as usize > self.data.len() * 8 {
            return None;
        }
        let mut value: u64 = 0;
        for i in 0..n as usize {
            let pos = self.bit_pos + i;
            let bit = (self.data[pos / 8] >> (pos % 8)) & 1;
            value |= (bit as u64) << i;
        }
        self.bit_pos += n as usize;
        Some(value)
    }

    pub fn remaining_bits(&self) -> usize {
        self.data.len() * 8 - self.bit_pos
    }
}

/// Parsed J1939 NAME from an ISO Address Claim (PGN 0xEE00).
/// DeviceFunction/DeviceClass code values per Schneider product are
/// unknown (dossier §15) — reported as raw numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddressClaim {
    pub source_address: u8,
    pub unique_number: u32,
    pub manufacturer_code: u16,
    pub device_instance_lower: u8,
    pub device_instance_upper: u8,
    pub device_function: u8,
    pub device_class: u8,
    pub system_instance: u8,
    pub industry_group: u8,
    pub self_configurable: bool,
}

pub fn parse_address_claim(frame: &Frame) -> Option<AddressClaim> {
    if frame.header().pgn != 0xEE00 || frame.data.len() < 8 {
        return None;
    }
    let mut r = BitReader::new(&frame.data);
    Some(AddressClaim {
        source_address: frame.header().source_address,
        unique_number: r.get_bits(21)? as u32,
        manufacturer_code: r.get_bits(11)? as u16,
        device_instance_lower: r.get_bits(3)? as u8,
        device_instance_upper: r.get_bits(5)? as u8,
        device_function: r.get_bits(8)? as u8,
        // reserved bit, then device class
        device_class: {
            r.get_bits(1)?;
            r.get_bits(7)? as u8
        },
        system_instance: r.get_bits(4)? as u8,
        industry_group: r.get_bits(3)? as u8,
        self_configurable: r.get_bits(1)? == 1,
    })
}

#[derive(Debug, Clone)]
pub enum Decoded {
    AddressClaim(AddressClaim),
    /// Known PGN, layout not yet established: name + raw payload.
    KnownRaw {
        def: &'static PgnDef,
        source_address: u8,
        data_hex: String,
    },
    Unknown {
        pgn: u32,
        source_address: u8,
        data_hex: String,
    },
}

pub fn decode(frame: &Frame) -> Decoded {
    let h = frame.header();
    if h.pgn == 0xEE00 {
        if let Some(claim) = parse_address_claim(frame) {
            return Decoded::AddressClaim(claim);
        }
    }
    match lookup(h.pgn) {
        Some(def) => Decoded::KnownRaw {
            def,
            source_address: h.source_address,
            data_hex: frame.data_hex(),
        },
        None => Decoded::Unknown {
            pgn: h.pgn,
            source_address: h.source_address,
            data_hex: frame.data_hex(),
        },
    }
}

impl fmt::Display for Decoded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Decoded::AddressClaim(c) => write!(
                f,
                "ISO Address Claim SA={:#04x} unique={} mfr={} function={} class={} \
                 instance={}/{} system={} industry={} self_cfg={}",
                c.source_address,
                c.unique_number,
                c.manufacturer_code,
                c.device_function,
                c.device_class,
                c.device_instance_upper,
                c.device_instance_lower,
                c.system_instance,
                c.industry_group,
                c.self_configurable
            ),
            Decoded::KnownRaw {
                def,
                source_address,
                data_hex,
            } => write!(
                f,
                "{} (PGN {:#x}) SA={:#04x} raw={} [layout unknown; expected fields: {}]",
                def.name,
                def.pgn,
                source_address,
                data_hex,
                def.fields
                    .iter()
                    .map(|x| x.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Decoded::Unknown {
                pgn,
                source_address,
                data_hex,
            } => write!(
                f,
                "unknown PGN {pgn:#x} SA={source_address:#04x} raw={data_hex}"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim_frame() -> Frame {
        // Build a NAME: unique=0x12345, mfr=0x2AB, inst lower=1 upper=2,
        // function=0x80, class=0x10, system=3, industry=2, self_cfg=1.
        let mut bits: u64 = 0;
        let mut pos = 0;
        let mut put = |v: u64, n: u32| {
            bits |= v << pos;
            pos += n;
        };
        put(0x12345, 21);
        put(0x2AB, 11);
        put(1, 3);
        put(2, 5);
        put(0x80, 8);
        put(0, 1);
        put(0x10, 7);
        put(3, 4);
        put(2, 3);
        put(1, 1);
        assert_eq!(pos, 64);
        let id = (6 << 26) | (0xEE << 16) | (0xFF << 8) | 0x42;
        Frame::new(0, id, bits.to_le_bytes().to_vec()).unwrap()
    }

    #[test]
    fn address_claim_round_trip() {
        let c = parse_address_claim(&claim_frame()).unwrap();
        assert_eq!(c.source_address, 0x42);
        assert_eq!(c.unique_number, 0x12345);
        assert_eq!(c.manufacturer_code, 0x2AB);
        assert_eq!(c.device_instance_lower, 1);
        assert_eq!(c.device_instance_upper, 2);
        assert_eq!(c.device_function, 0x80);
        assert_eq!(c.device_class, 0x10);
        assert_eq!(c.system_instance, 3);
        assert_eq!(c.industry_group, 2);
        assert!(c.self_configurable);
    }

    #[test]
    fn known_pgn_passes_through_named_raw() {
        let id = (6 << 26) | (0x1F0C4 << 8) | 0x80;
        let frame = Frame::new(0, id, vec![1, 2, 3]).unwrap();
        match decode(&frame) {
            Decoded::KnownRaw { def, data_hex, .. } => {
                assert_eq!(def.name, "Battery Status (Deux)");
                assert_eq!(data_hex, "010203");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn bit_reader_bounds() {
        let mut r = BitReader::new(&[0xFF]);
        assert_eq!(r.get_bits(8), Some(0xFF));
        assert_eq!(r.get_bits(1), None);
        assert_eq!(r.remaining_bits(), 0);
    }
}
