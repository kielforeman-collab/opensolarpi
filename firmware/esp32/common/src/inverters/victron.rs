//! Victron Energy — GX system view over Modbus TCP.
//!
//! Support level: `Support::Documented` — the register map below is
//! implemented from Victron's own documentation, but no live scan has
//! verified it against real hardware, so it is unverified.
//!
//! Sources (cited, not invented):
//! - Victron GX Modbus-TCP Manual,
//!   https://www.victronenergy.com/live/ccgx:modbustcp_faq
//!   (unit-ID mapping, system service, register-list pointer).
//! - Victron Modbus-TCP register list (Excel, Whitepapers section on
//!   victronenergy.com) — the system registers below, unit-ID 100.
//!
//! Transport quirk — this brand is NOT RS485. A Victron system is
//! reached through its GX device (Cerbo GX, Venus GX, Ekrano GX, or
//! the GX built into a MultiPlus-II), which acts as a Modbus TCP
//! gateway to everything behind it: inverter/chargers, solar
//! chargers, batteries, meters. The panel would talk to the GX over
//! Ethernet (it has PoE Ethernet), Modbus TCP port 502, function
//! codes 3 or 4 (Victron says there is no difference). Modbus TCP is
//! DISABLED by default on the GX — enable it in Settings ->
//! Integrations -> Modbus TCP server.
//!
//! Poll identity: the Unit-ID picks the device. Unit-ID 100 is
//! `com.victronenergy.system` — the whole-system values, which is
//! what this table is (battery, PV, consumption, grid, active
//! input). The VE.Bus inverter/charger itself (MultiPlus/Quattro)
//! is a different Unit-ID (227 on a Cerbo GX VE.Bus port, 228 on a
//! MultiPlus-II GX, 242 Venus GX, 246 Color Control GX). Since Venus
//! OS 2.60 Unit-IDs are assigned dynamically — the GX's "Available
//! services" list is the truth, not this file.
//!
//! No single rating: the system rating is whatever VE.Bus
//! inverter/charger is connected (MultiPlus/Quattro family), so
//! there is no `RATING_KW` here. The battery voltage/current/power
//! sign convention: positive current/power = charging, negative =
//! discharging. 32-bit variants of the power registers exist at
//! 884-906 (the 16-bit ones saturate above 65 kW).

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS are generated from `edge/profiles/inverters/victron_venus_vebus.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::inverters::victron::{NAME, REGISTERS, SUPPORT, SUPPORT_NOTE};

/// Brand name.
pub const BRAND: &str = "Victron Energy";
/// Modbus TCP port on the GX device.
pub const MODBUS_TCP_PORT: u16 = 502;
/// Unit-ID for the whole-system values (`com.victronenergy.system`).
pub const UNIT_SYSTEM: u8 = 100;
/// Unit-ID for the VE.Bus inverter/charger on a Cerbo GX.
pub const UNIT_VEBUS_CERBO: u8 = 227;
