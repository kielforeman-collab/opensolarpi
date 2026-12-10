//! EG4 12000XP — clearly-marked stub, no register map.
//!
//! Support level: `Support::Stub` — this module exists so the brand
//! has a named home, but there is NO register map in it. EG4 publishes
//! the 12000XP user manual and whitepaper, but no Modbus protocol
//! document or register map could be found in EG4's own
//! documentation, so no address is implemented here. Nothing in this
//! file is a live reading, and no register goes in until a vendor doc
//! is found and cited or a live scan records the real map.
//!
//! What IS known, from EG4's own documentation (cited):
//! - EG4 12000XP User Manual v1.2.2,
//!   https://eg4electronics.com/wp-content/uploads/2024/09/EG4-12000XP-Manual.pdf
//!   (model IV-12000-XP-IN-01; also covers the 15000XP).
//! - EG4 12000XP product page,
//!   https://eg4electronics.com/categories/inverters/eg4-12000xp/
//!   ("12kW AC, split-phase, all-in-one off-grid inverter").
//! - The manual names the battery link protocol: the inverter's
//!   battery type setting offers EG4/LUX, and the battery side uses
//!   CAN (LuxPower) — the 12000XP manual v1.2.2 tells the installer
//!   to use the supplied cable on CAN or RS485 for the battery link.
//! - Generator port with 2-wire start/stop auto-start (product page).
//! - Parallel: up to 16 units (product page).
//!
//! What is NOT known (and therefore not in this file): the inverter's
//! own Modbus register map. The 12000XP does expose an RS485 Modbus
//! port (an RJ45 on the comms panel; a community guide reports pins
//! 7/8 and a working Modbus-TCP gateway in front of it), but that is
//! community reporting, not an EG4 register map, and EG4 publishes no
//! addresses to implement. The 12000XP is Luxpower-based hardware,
//! and community integrations speak the LuxPower protocol to it —
//! but a community protocol is not a vendor doc, so it is not baked
//! in here either. A live scan against a real 12000XP (or a vendor
//! Modbus document from EG4) is what fills this module in.

use super::{Register, Support};

/// Brand name.
pub const BRAND: &str = "EG4";
/// Model.
pub const MODEL: &str = "12000XP";
/// Full display name.
pub const NAME: &str = "EG4 12000XP";
/// Continuous AC rating, kW (product page: 12 kW AC, 24 kW PV in).
pub const RATING_KW: f32 = 12.0;
/// PV input rating, kW (product page: 24 kW PV input).
pub const PV_KW: f32 = 24.0;
/// DC bus class, V (48 V system).
pub const NOMINAL_V: f32 = 48.0;

/// Honest support level: stub — no register map.
pub const SUPPORT: Support = Support::Stub;
/// What is still missing.
pub const SUPPORT_NOTE: &str =
    "register map unknown — needs vendor doc or live scan; no addresses implemented";

/// Register map: empty. EG4 publishes no Modbus register map for
/// the 12000XP, so there is nothing to implement. Do NOT fill this in
/// from a community protocol without a cited vendor doc or a live
/// scan — see the module docs.
pub const REGISTERS: &[Register] = &[];

/// Battery-link protocol the 12000XP manual names for the battery
/// connection (inverter setting "battery type", option 6 = LuxPower).
pub const BATTERY_PROTOCOL: &str = "EG4/LUX (CAN LuxPower)";
