//! xanbus-scanner: standalone, listen-only Xanbus capture and decode.
//!
//! Separate program from the OpenSolarPi daemon (Kiel's direction:
//! gather the data first, incorporate later). Protocol facts come from
//! docs/xanbus-capture-plan.md, especially §15 (PDLite decompile):
//! 250 kbit/s, 29-bit extended IDs, J1939 PGN/source-address framing,
//! PGN 0xEE00 address claim, 21-row PGN catalogue, milli-unit scaling.
//! Field bit offsets from the PDLite dossier are unknown except the
//! J1939 NAME. The narrow decoder (src/narrow.rs) adds UNVERIFIED
//! field layouts from the BerryBMS Phase 0 fact-table audit —
//! clean-room, attributed, no bench confirmation yet.
//!
//! Safety: there is no transmit path in this crate.

pub mod analysis;
pub mod catalogue;
pub mod decode;
pub mod frame;
pub mod logfmt;
pub mod narrow;
pub mod source;

#[cfg(target_os = "linux")]
pub mod slcan;
#[cfg(target_os = "linux")]
pub mod socketcan;
