//! Sigenergy SigenStor — modular high-voltage stack (installer-only).
//!
//! Support level: `Support::Documented` — the register map below is
//! transcribed from Sigenergy's own "Sigenergy Modbus Protocol" V1.7
//! (2024-04-09), but no live scan has verified it against real
//! hardware, so it is unverified.
//!
//! Source: https://github.com/user-attachments/files/18277239/Modbus.pdf
//! ("Sigenergy Modbus Protocol" V1.7).
//!
//! Transport (doc §3): Modbus TCP port 502, plant slave 247; Modbus
//! RTU over RS485, 9600 bps (default), 1 start bit, 8 data bits, no
//! parity, 1 stop bit, half duplex. Read-only registers use function
//! code 0x04; interaction timeout 1000 ms. Plant registers are only
//! accessible at slave 247; per-inverter registers at the inverter's
//! own slave id (1–246).
//!
//! Gain semantics: the doc's "Gain" column is a DIVISOR (value = raw
//! / Gain). The `scale` in this crate's `Register` is a multiplier, so
//! scale = 1 / Gain (Gain 1000 → 0.001, Gain 10 → 0.1, Gain 100 →
//! 0.01). The doc's "Add." numbers are used as-is for the wire
//! address; the Phase 3 scan confirms the base.
//!
//! Omitted on purpose: the U64 lifetime-energy accumulators (30556
//! accumulated export, 30568 accumulated charge, 30574 accumulated
//! discharge — 4 registers each) have no `RegKind` in this crate, and
//! the RW plant-setting registers (40000–40036, incl. Start/Stop at
//! 40000 and the inverter Start/Stop at 40500) are writes — the
//! scanner and gateway are read-only, so they are not in the table.

// NAME / SUPPORT / SUPPORT_NOTE / REGISTERS / PROFILE are generated from `edge/profiles/batteries/sigenergy_sigenstor.yaml`
// by the profiles crate — edit the YAML, not a table here.
pub use open_solar_esp32_profiles::batteries::sigenergy::{
    NAME, PROFILE, REGISTERS, SUPPORT, SUPPORT_NOTE,
};

/// Brand name.
pub const BRAND: &str = "Sigenergy";
/// Family.
pub const FAMILY: &str = "SigenStor";
/// Battery modules, kWh class.
pub const MODULE_KWH: &str = "5.12 / 8.06 kWh modules";
/// System size range on the BC Hydro list, kWh.
pub const SYSTEM_KWH: &str = "6.02–54.24 kWh";

/// Modbus TCP port (doc §3.2).
pub const MODBUS_TCP_PORT: u16 = 502;
/// Plant slave address (doc §4.1).
pub const SLAVE_PLANT: u8 = 247;
/// Per-inverter slave address range: 1–246 (doc §4.1).
pub const SLAVE_INVERTER_FIRST: u8 = 1;
/// Per-inverter slave address range: 1–246 (doc §4.1).
pub const SLAVE_INVERTER_LAST: u8 = 246;
