//! SolarEdge Energy Bank — DC-coupled to SolarEdge Home Hub inverters.
//!
//! Support level: `Support::Documented` — the transport and the
//! SunSpec Common Model block below are transcribed from SolarEdge's
//! own "Modbus Communication" Technical Note v3.2 (June 2025), but no
//! live scan has verified them against real hardware, so they are
//! unverified.
//!
//! Source: SolarEdge Technical Note v3.2, June 2025 (community mirror
//! of the SolarEdge document).
//!
//! Transport (tech note): the battery talks to the inverter over a
//! proprietary DC-coupled link; third-party monitoring is via the
//! inverter's SunSpec Modbus — Modbus TCP port 1502 (disabled by
//! default; enable in SetApp; default device ID 1; single connection;
//! 2-minute idle timeout) or Modbus RTU over RS485, SunSpec (Non-SE
//! Logger) protocol, device ID 1–247, default baud 115200 bps. The
//! battery's state-of-energy / health / power / temperature / status
//! appear as SunSpec battery registers (model 802) via the inverter —
//! but model 802 sits at a chain-discovered offset, not a fixed
//! address (see `crate::batteries::sunspec`): the scanner walks the
//! chain from 40069 and reports where 802 lives. The offsets *inside*
//! model 802 are per the SunSpec Alliance Battery Model spec, which
//! is not in the cited tech note, so they are not transcribed here.
//!
//! `REGISTERS` is the SunSpec Common Model block (40000–40068) from
//! the tech note — the probe/identity block. It is the whole of what
//! the cited document numbers; the inverter model block (40069+,
//! SunSpec 101/102/103) and the battery model (802) use dynamic scale
//! factors and chain-discovered offsets, and are read through the
//! SunSpec walk, not a fixed table.

use super::{sunspec, BusConfig, PackAccess, Parity, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "SolarEdge";
/// Model.
pub const MODEL: &str = "BAT-10K1PS0B-02";
/// Full display name.
pub const NAME: &str = "SolarEdge Energy Bank";
/// Capacity, kWh.
pub const CAPACITY_KWH: f32 = 9.7;
/// DC-coupled to SolarEdge Home Hub inverters; no 48 V rack model.
pub const COUPLING: &str = "DC-coupled to SolarEdge Home Hub inverter";

/// Modbus TCP port (disabled by default; enable in SetApp).
pub const MODBUS_TCP_PORT: u16 = 1502;
/// Default Modbus TCP device ID.
pub const MODBUS_TCP_DEVICE_ID: u8 = 1;
/// Modbus RTU default baud rate, bps.
pub const RTU_BAUD: u32 = 115_200;
/// Modbus RTU device ID range: 1–247.
pub const RTU_DEVICE_FIRST: u8 = 1;
/// Modbus RTU device ID range: 1–247.
pub const RTU_DEVICE_LAST: u8 = 247;
/// SunSpec model ids the inverter exposes (single / split / three phase).
pub const INVERTER_MODELS: &[u16] = &[101, 102, 103];

/// Honest support level: documented from the vendor tech note, unverified.
pub const SUPPORT: Support = Support::Documented;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "transport + SunSpec common block from SolarEdge Tech Note v3.2, unverified by live scan; battery model 802 at chain-discovered offset";

/// Register table: the SunSpec Common Model block (see `sunspec`).
pub const REGISTERS: &[Register] = sunspec::COMMON_REGISTERS;

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "solaredge",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: PackAccess::NotOnPackBus,
    rtu: Some(BusConfig {
        baud: RTU_BAUD,
        parity: Parity::Unknown,
        stop_bits: None,
    }),
    charge: None,
    soc_addr: None,
    voltage_addr: None,
    current_addr: None,
    power_addr: None,
    pack_count_addr: None,
    temp_addr: None,
    cycles_addr: None,
    inverter: None,
};
