//! xanbus-scanner: standalone, listen-only Xanbus capture and decode.
//!
//! Separate program from the OpenSolarPi daemon (Kiel's direction:
//! gather the data first, incorporate later). Protocol facts come from
//! docs/xanbus-capture-plan.md, especially §15 (PDLite decompile):
//! 250 kbit/s, 29-bit extended IDs, J1939 PGN/source-address framing,
//! PGN 0xEE00 address claim, 21-row PGN catalogue, milli-unit scaling.
//! Field bit offsets are unknown except the J1939 NAME and are marked
//! as such — nothing here invents a layout.
//!
//! Safety: there is no transmit path in this crate.

pub mod catalogue;
pub mod decode;
pub mod frame;
pub mod logfmt;
pub mod source;

#[cfg(target_os = "linux")]
pub mod slcan;
#[cfg(target_os = "linux")]
pub mod socketcan;
