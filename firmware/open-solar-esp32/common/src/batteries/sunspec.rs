//! SunSpec — the open Modbus model the SolarEdge inverter and the
//! Enphase IQ Gateway both speak.
//!
//! Source: SolarEdge "Modbus Communication" Technical Note v3.2 (June
//! 2025), §"Register Mapping – Monitoring Data". The note's mapping is
//! the SunSpec Alliance Interoperability Specification (Inverter Models
//! v1.0); the Common Model block below is transcribed from the note
//! itself (base-0 addresses, as the note prints them).
//!
//! How SunSpec addressing works (and why the battery registers are NOT
//! fixed addresses in this file): a SunSpec device starts with the
//! "SunS" marker (0x53756e53) at 40000, then a chain of model blocks.
//! Each block is `[DID (1 reg), Length (1 reg), ...Length regs...]`.
//! The battery model (802, Battery Base Model) sits wherever the chain
//! puts it — its base address must be DISCOVERED by walking the chain
//! from 40069, not assumed. `walk_chain` is that walk, pure and
//! host-tested; the scanner uses it to report where model 802 lives on
//! a given device. The offsets *inside* model 802 are per the SunSpec
//! Alliance Battery Model spec — they are not in the cited SolarEdge
//! note, so they are not transcribed here; the scanner reports the
//! block's base address and length, and the gateway maps values only
//! once those offsets come from the spec or a live scan.
//!
//! Scale factors: SunSpec values are integers with a paired `_SF`
//! register (value = raw × 10^SF). The `Register::decode` in this
//! crate applies a fixed scale, so the common-block entries below use
//! scale 1.0 and the gateway must combine a value with its `_SF`
//! register — the table alone does not decode a SunSpec measurement.

use super::{RegKind, Register};

/// SunSpec model id: Common Model block.
pub const MODEL_COMMON: u16 = 1;
/// SunSpec model id: Battery Base Model.
pub const MODEL_BATTERY: u16 = 802;
/// End-of-chain marker (DID 0xFFFF, length 0).
pub const END_MARKER: u16 = 0xFFFF;
/// Base address of the Common Model block (base 0, per the tech note).
pub const COMMON_BASE: u16 = 40000;
/// Base address of the first model block after the Common Model block.
pub const FIRST_MODEL_BASE: u16 = 40069;

/// The SunSpec Common Model block, transcribed from the SolarEdge
/// Technical Note v3.2 (base-0 addresses). This is the probe/identity
/// block: reading it proves SunSpec and identifies the device.
pub const COMMON_REGISTERS: &[Register] = &[
    Register {
        addr: 40000,
        count: 2,
        kind: RegKind::U32,
        name: "SunSpec ID (\"SunS\" = 0x53756e53)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40002,
        count: 1,
        kind: RegKind::U16,
        name: "SunSpec DID (0x0001 = Common Model)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40003,
        count: 1,
        kind: RegKind::U16,
        name: "SunSpec block length (65)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40004,
        count: 16,
        kind: RegKind::Str,
        name: "Manufacturer (\"SolarEdge\")",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40020,
        count: 16,
        kind: RegKind::Str,
        name: "Model",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40044,
        count: 8,
        kind: RegKind::Str,
        name: "Version (CPU software version)",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40052,
        count: 16,
        kind: RegKind::Str,
        name: "Serial number",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
    Register {
        addr: 40068,
        count: 1,
        kind: RegKind::U16,
        name: "Device Modbus ID",
        unit: "",
        scale: 1.0,
        offset: 0.0,
    },
];

/// Check a 4-register read of 40000–40003: is this a SunSpec device?
/// Expects `[SunS_hi, SunS_lo, DID, Length]`.
pub fn check_common_header(regs: &[u16]) -> bool {
    regs.len() >= 4 && regs[0] == 0x5375 && regs[1] == 0x6e53 && regs[2] == MODEL_COMMON
}

/// Walk a SunSpec model chain and return the base address of the wanted
/// model, or `None` if the chain ends first. `headers` is the chain in
/// order as `(DID, Length)` pairs, starting at `start` (the first model
/// block's base address, normally `FIRST_MODEL_BASE`). Each block
/// occupies `2 + Length` registers (DID + Length + content).
pub fn walk_chain(start: u16, headers: &[(u16, u16)], want: u16) -> Option<u16> {
    let mut base: u32 = start as u32;
    for &(did, len) in headers {
        if did == END_MARKER {
            return None;
        }
        if did == want {
            return Some(base as u16);
        }
        base += 2 + len as u32;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_header_check() {
        // "SunS" + DID 1 + length 65: a real SunSpec device.
        assert!(check_common_header(&[0x5375, 0x6e53, 0x0001, 65]));
        assert!(!check_common_header(&[0x5375, 0x6e53, 0x0002, 65]));
        assert!(!check_common_header(&[0x0000, 0x0000, 0x0001, 65]));
        assert!(!check_common_header(&[0x5375]));
    }

    #[test]
    fn walk_chain_finds_model_802() {
        // A real SunSpec layout (NIBE example): 103 (len 50) at 40070,
        // 203 at 40122, 124 at 40229, 160 at 40255, 802 at 40345, end
        // marker at 40409. The arithmetic is self-consistent: each
        // block starts 2 + Length after the previous one.
        let chain = [
            (103u16, 50u16),
            (203, 105),
            (124, 24),
            (160, 88),
            (802, 62),
            (0xFFFF, 0),
        ];
        assert_eq!(walk_chain(40070, &chain, 802), Some(40345));
        assert_eq!(walk_chain(40070, &chain, 103), Some(40070));
        assert_eq!(walk_chain(40070, &chain, 160), Some(40255));
        assert_eq!(walk_chain(40070, &chain, 999), None);
        assert_eq!(walk_chain(40070, &[], 802), None);
    }
}
