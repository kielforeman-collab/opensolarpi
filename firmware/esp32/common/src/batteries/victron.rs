//! Victron Energy lithium via a GX device — the line HubPower carries.
//!
//! Support level: `Support::Stub` — the path IS documented (battery
//! → external BMS → VE.Can → GX device → published Modbus-TCP
//! register map), but the per-register table has not been transcribed
//! from Victron's Excel register list, so there is nothing to poll
//! with yet. Nothing is invented.
//!
//! Sources (cited):
//! - Victron GX Modbus-TCP Manual,
//!   https://www.victronenergy.com/live/ccgx:modbustcp_faq — Unit-ID
//!   mapping, function codes, and the `com.victronenergy.battery`
//!   register range below.
//! - Victron BMS datasheet (PDF) — VE.Can / Bluetooth / DVCC.
//!
//! The path: the LFP-Smart's cell cables must connect to an external
//! Victron BMS (SmallBMS / VE.Bus BMS V2 / Lynx Smart BMS); the Lynx
//! Smart BMS talks VE.Can to a GX device + Bluetooth, and the VE.Bus
//! BMS V2 talks VE.Bus to MultiPlus/Quattro and GX/DVCC. The GX
//! device acts as a Modbus-TCP gateway (Modbus TCP port 502, disabled
//! by default — enable in Settings → Services → Modbus-TCP; FC03/FC04,
//! no difference between them). `com.victronenergy.battery` covers
//! BMVs, SmartShunts and CAN-bus BMS connected batteries, registers
//! 259–319, plus 1282–1301 for the Lynx Ion / Lynx BMS family. Unit
//! IDs are assigned dynamically — the GX's "Available services" list
//! is the truth, not this file.
//!
//! Caveats: the SuperPack itself has no data port, so the openness
//! comes from the Victron system (shunt/GX), not the battery — and
//! HubPower's SuperPack listing (page last updated ~2020) does not say
//! "NG": the newer SuperPack NG generation adds Bluetooth /
//! VictronConnect and an EFS signal output but still no GX data link,
//! and which generation HubPower currently ships is unverified.
//!
//! Register map: empty until the per-register entries are transcribed
//! from the Victron Modbus-TCP register list (Excel, Whitepapers
//! section on victronenergy.com). Do NOT fill this in from memory.

use super::{PackAccess, Profile, Register, Support};

/// Brand name.
pub const BRAND: &str = "Victron Energy";
/// Full display name.
pub const NAME: &str = "Victron lithium via GX (SuperPack / LFP-Smart)";
/// Models HubPower carries.
pub const MODELS: &[&str] = &["Lithium SuperPack 12.8V & 25.6V", "LFP-Smart 25.6/200"];

/// D-Bus service the GX exposes for batteries.
pub const SERVICE: &str = "com.victronenergy.battery";
/// First register of the battery range (GX Modbus-TCP Manual §2.3).
pub const REG_FIRST: u16 = 259;
/// Last register of the battery range.
pub const REG_LAST: u16 = 319;
/// First register of the Lynx Ion / Lynx BMS extra parameter set.
pub const LYNX_FIRST: u16 = 1282;
/// Last register of the Lynx Ion / Lynx BMS extra parameter set.
pub const LYNX_LAST: u16 = 1301;
/// Modbus TCP port on the GX device.
pub const MODBUS_TCP_PORT: u16 = 502;

/// Honest support level: stub — range documented, table not transcribed.
pub const SUPPORT: Support = Support::Stub;
/// What is still missing.
pub const SUPPORT_NOTE: &str = "GX Modbus-TCP path documented (com.victronenergy.battery, regs 259-319, FC03/04, port 502); per-register table not yet transcribed from the Victron Excel register list";

/// Register map: empty until transcribed from the Excel register list.
pub const REGISTERS: &[Register] = &[];

/// Uniform profile handle for the scanner/gateway.
pub const PROFILE: Profile = Profile {
    brand: "victron",
    name: NAME,
    support: SUPPORT,
    registers: REGISTERS,
    poll_fc: crate::modbus::FC_READ_HOLDING,
    pack_access: PackAccess::NotOnPackBus,
    rtu: None,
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
