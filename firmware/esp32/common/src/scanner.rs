//! Modbus scanner — read-only probing of both buses.
//!
//! The scanner answers "what is actually wired up" before any live
//! polling starts (PLAN.md Phase 3). It covers BOTH buses:
//!
//! - The **inverter bus**: targeted probes for the installed inverter
//!   brand (its known slave id + first table register), then an
//!   optional sweep of slave ids 1..=247 reading one input register
//!   at address 0 — the same sweep `slint::modbus::scan_channel`
//!   already does on its channel, lifted here so both variants share
//!   it.
//! - The **pack bus**: probed through the Pack 1 BMS master — the
//!   master is the gateway to all 10 packs, so packs are enumerated
//!   through it, never by assuming a direct per-pack connection. How
//!   that works depends on the installed battery brand
//!   (`batteries::PackAccess`): a master-aggregated brand is probed at
//!   the master slave (and its pack-count register read where the map
//!   has one); a per-pack-slave brand (SOK / PACE, DIP addresses
//!   0x00–0x0F) is swept slave by slave.
//!
//! SunSpec devices (SolarEdge, Enphase) get a chain walk: after the
//! Common Model block answers, the scanner reads successive model
//! headers until it finds model 802 (battery) or the end marker, and
//! reports the block's base address — the battery registers live at a
//! discovered offset, not a fixed address.
//!
//! Read-only throughout: the scanner builds frames with
//! `crate::modbus::build_read_frame` and parses with
//! `crate::modbus::parse_read_response`; it never writes. Generator
//! Start/Stop stays locked — there is no write path here at all.
//!
//! The scanner is transport-agnostic: it runs over any
//! `ScanTransport` (one `read` per bus). The variant crates implement
//! the trait over their channels — slint over its two UART channels
//! (UART1 inverter, UART2 packs), crowpanel over its single shared
//! bus (slave id selects the device). Host tests run the whole scan
//! against a fake transport.

use crate::batteries::{self, Profile};
use crate::modbus::{self, ModbusError, FC_READ_INPUT};

/// Which physical bus a probe goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    /// Inverter bus (slint UART1; crowpanel shared bus, inverter slave).
    Inverter,
    /// Pack bus (slint UART2 via Pack 1 master; crowpanel shared bus,
    /// BMS-master slave).
    Packs,
}

/// The transport the scanner reads through. One `read` per bus; the
/// implementation owns the UART, the DE/RE pin, the timeout, and —
/// on a shared bus — selecting the slave. All errors are already
/// `ModbusError`.
pub trait ScanTransport {
    /// Read `count` registers at `addr` from `slave` on `bus` with
    /// function code `fc`. Returns the register values.
    fn read(
        &mut self,
        bus: Bus,
        slave: u8,
        fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, ModbusError>;
}

/// One device that answered a probe.
#[derive(Clone, Debug)]
pub struct DeviceAnswer {
    /// Which bus it answered on.
    pub bus: Bus,
    /// Slave id that answered.
    pub slave: u8,
    /// Brand the probe was targeting, if the answer was expected
    /// (`None` for a sweep find — the brand is unknown until the
    /// register map is matched by hand).
    pub brand: Option<&'static str>,
    /// Function code probed with.
    pub fc: u8,
    /// Address probed.
    pub addr: u16,
    /// Register values returned.
    pub regs: Vec<u16>,
}

/// One pack's data, as enumerated on the pack bus.
#[derive(Clone, Copy, Debug)]
pub struct PackAnswer {
    /// Pack index (for per-pack slaves, the slave id; for a master,
    /// the pack position the master reports).
    pub pack_index: u8,
    /// Slave id the data came from.
    pub slave: u8,
    /// State of charge, %.
    pub soc: Option<f32>,
    /// Pack voltage, V.
    pub volts: Option<f32>,
    /// Pack temperature, °C.
    pub temp_c: Option<f32>,
    /// Charge cycles.
    pub cycles: Option<u32>,
}

/// What the scan found, per bus.
#[derive(Clone, Debug, Default)]
pub struct ScanReport {
    /// Devices that answered on the inverter bus.
    pub inverter: Vec<DeviceAnswer>,
    /// Devices that answered on the pack bus.
    pub packs: Vec<DeviceAnswer>,
    /// Per-pack data, where the brand's map provides it.
    pub pack_answers: Vec<PackAnswer>,
    /// Number of packs, where a map reports it (e.g. Sigenergy 31024).
    pub pack_count: Option<u16>,
    /// Base address of the SunSpec battery model (802), if a SunSpec
    /// device was found and the chain walk located it.
    pub sunspec_802_base: Option<u16>,
    /// True when a sweep stopped early because the answer cap was hit.
    pub sweep_truncated: bool,
}

/// What to scan: the installed brands and the slave ids the install
/// is configured for. Slave ids are install configuration, not brand
/// facts — the scan confirms them (the variant channels carry
/// placeholders until then).
pub struct ScanTarget {
    /// Installed inverter brand key (e.g. `"ruixu"`).
    pub inverter_brand: &'static str,
    /// Installed battery brand key (e.g. `"ruixu"`).
    pub battery_brand: &'static str,
    /// Slave id the inverter channel is configured for.
    pub inverter_slave: u8,
    /// Slave id the pack channel is configured for (the Pack 1 master).
    pub pack_master_slave: u8,
}

/// Scan options.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScanConfig {
    /// Also sweep slave ids 1..=247 on each bus for unknown devices.
    /// Off by default: a full sweep is slow (one timeout per silent
    /// id) and the targeted probes answer the install question first.
    pub sweep_unknown: bool,
}

/// Maximum answers kept per bus (bounds the report; a sweep that
/// finds more sets `sweep_truncated`).
pub const MAX_ANSWERS_PER_BUS: usize = 16;

/// Build a read frame for a probe, using the shared frame helpers.
pub fn probe_frame(slave: u8, fc: u8, addr: u16, count: u16) -> [u8; 8] {
    modbus::build_read_frame(slave, fc, addr, count)
}

/// Parse a probe response, using the shared frame helpers.
pub fn parse_probe_response(
    frame: &[u8],
    expect_slave: u8,
    expect_fc: u8,
    count: u16,
) -> Result<Vec<u16>, ModbusError> {
    modbus::parse_read_response(frame, expect_slave, expect_fc, count)
}

/// Run the scan: targeted probes first, then (if configured) the
/// sweep, then pack enumeration and the SunSpec chain walk.
pub fn run(
    transport: &mut impl ScanTransport,
    target: &ScanTarget,
    config: &ScanConfig,
) -> ScanReport {
    let mut report = ScanReport::default();
    // Inverter brands resolve in the inverters registry first (with a
    // fallback to the batteries registry for Sigenergy/SolarEdge, whose
    // inverter tables still live there — see inverters::profile).
    let inv = crate::inverters::profile(target.inverter_brand);
    let batt = batteries::profile(target.battery_brand);

    // --- Inverter bus: targeted probe for the installed brand. ---
    if let Some(p) = inv {
        probe_brand(
            transport,
            &mut report,
            Bus::Inverter,
            target.inverter_slave,
            p,
        );
    }
    // --- Pack bus: probe through the Pack 1 master, or enumerate
    // per-pack slaves, depending on the installed battery brand. ---
    if let Some(p) = batt {
        match p.pack_access {
            batteries::PackAccess::ViaMaster => {
                probe_brand(
                    transport,
                    &mut report,
                    Bus::Packs,
                    target.pack_master_slave,
                    p,
                );
            }
            batteries::PackAccess::PerPackSlave { .. } => {
                // No master to probe — each pack is its own slave.
                enumerate_packs(transport, &mut report, p);
            }
            batteries::PackAccess::NotOnPackBus => {}
        }
    }

    // --- SunSpec chain walk, if a SunSpec brand answered. ---
    if let Some(p) = inv {
        if is_sunspec(p) {
            report.sunspec_802_base =
                walk_sunspec_chain(transport, target.inverter_slave, p.poll_fc);
        }
    }

    // --- Optional sweep for unknown devices on each bus. ---
    if config.sweep_unknown {
        sweep_bus(transport, &mut report, Bus::Inverter);
        sweep_bus(transport, &mut report, Bus::Packs);
    }

    // --- Pack count, where a map reports it. ---
    if let Some(p) = inv {
        if let Some(addr) = p.pack_count_addr {
            report.pack_count = read_one(
                transport,
                Bus::Inverter,
                target.inverter_slave,
                p.poll_fc,
                addr,
            );
        }
    }
    if let Some(p) = batt {
        if report.pack_count.is_none() {
            if let Some(addr) = p.pack_count_addr {
                report.pack_count = read_one(
                    transport,
                    Bus::Packs,
                    target.pack_master_slave,
                    p.poll_fc,
                    addr,
                );
            }
        }
    }

    report
}

/// A brand is SunSpec when its table is the SunSpec common block
/// (SolarEdge, Enphase): the table starts at 40000 with the "SunS"
/// id. The table is shared (`sunspec::COMMON_REGISTERS`), so pointer
/// equality on the first register identifies it.
fn is_sunspec(p: &Profile) -> bool {
    p.registers.first().map(|r| r.addr) == Some(batteries::sunspec::COMMON_BASE)
}

/// Probe one brand at its configured slave: read its first table
/// register (or address 0 when the table is empty — a live check that
/// something answers at all).
fn probe_brand(
    transport: &mut impl ScanTransport,
    report: &mut ScanReport,
    bus: Bus,
    slave: u8,
    p: &Profile,
) {
    let (addr, count) = match p.registers.first() {
        Some(r) => (r.addr, r.count as u16),
        None => (0, 1),
    };
    let mut buf = [0u16; 32];
    let n = count.min(32);
    if let Ok(got) = transport.read(bus, slave, p.poll_fc, addr, n, &mut buf) {
        let answer = DeviceAnswer {
            bus,
            slave,
            brand: Some(p.brand),
            fc: p.poll_fc,
            addr,
            regs: buf[..got].to_vec(),
        };
        push_answer(report, bus, answer);
    }
}

/// Enumerate packs according to the installed battery's access mode.
fn enumerate_packs(transport: &mut impl ScanTransport, report: &mut ScanReport, p: &Profile) {
    match p.pack_access {
        batteries::PackAccess::ViaMaster => {
            // The master aggregates the packs. Without a published
            // master map there is no per-pack read to do — the probe
            // above already recorded that the master answers. A
            // brand with a pack-count register reports it via
            // `pack_count` in `run`.
        }
        batteries::PackAccess::PerPackSlave { max_packs } => {
            // Each pack is its own slave: read the head block
            // (addresses 0..13: current, voltage, SOC, SOH,
            // capacities, cycles, flags) from each DIP address and
            // decode the pack values.
            for slave in 0..max_packs {
                let mut buf = [0u16; 13];
                if let Ok(got) = transport.read(Bus::Packs, slave, p.poll_fc, 0, 13, &mut buf) {
                    let regs = &buf[..got];
                    let answer = DeviceAnswer {
                        bus: Bus::Packs,
                        slave,
                        brand: Some(p.brand),
                        fc: p.poll_fc,
                        addr: 0,
                        regs: regs.to_vec(),
                    };
                    push_answer(report, Bus::Packs, answer);
                    report.pack_answers.push(decode_pack(p, slave, regs));
                }
            }
        }
        batteries::PackAccess::NotOnPackBus => {}
    }
}

/// Decode one pack's values from a head-block read, using the brand's
/// headline addresses. Registers outside the read stay `None`.
fn decode_pack(p: &Profile, slave: u8, regs: &[u16]) -> PackAnswer {
    // The head block starts at address 0, so regs[i] is address i.
    let get = |addr: u16| -> Option<u16> { regs.get(addr as usize).copied() };
    let decoded = |addr: u16| -> Option<f32> {
        let raw = get(addr)?;
        p.registers
            .iter()
            .find(|r| r.addr == addr)
            .map(|r| r.decode(raw as i32))
    };
    PackAnswer {
        pack_index: slave,
        slave,
        soc: p.soc_addr.and_then(decoded),
        volts: p.voltage_addr.and_then(decoded),
        // PACE temperature 1 is address 31 — outside the head block;
        // the full-block read is the gateway's job, not the scan's.
        temp_c: None,
        cycles: p
            .registers
            .iter()
            .find(|r| r.name == "Charging cycles count")
            .and_then(|r| get(r.addr))
            .map(|v| v as u32),
    }
}

/// Walk the SunSpec model chain on the inverter bus and return the
/// base address of model 802, if found. Reads 2 registers (DID,
/// Length) per model header, starting at 40069.
fn walk_sunspec_chain(transport: &mut impl ScanTransport, slave: u8, fc: u8) -> Option<u16> {
    let mut base: u32 = batteries::sunspec::FIRST_MODEL_BASE as u32;
    for _ in 0..16 {
        let mut buf = [0u16; 2];
        let got = transport
            .read(Bus::Inverter, slave, fc, base as u16, 2, &mut buf)
            .ok()?;
        if got < 2 {
            return None;
        }
        let (did, len) = (buf[0], buf[1]);
        if did == batteries::sunspec::END_MARKER {
            return None;
        }
        if did == batteries::sunspec::MODEL_BATTERY {
            return Some(base as u16);
        }
        base += 2 + len as u32;
    }
    None
}

/// Sweep slave ids 1..=247 on one bus, reading one input register at
/// address 0. Records answering slaves (brand unknown).
fn sweep_bus(transport: &mut impl ScanTransport, report: &mut ScanReport, bus: Bus) {
    for slave in 1u8..=247 {
        if report_len(report, bus) >= MAX_ANSWERS_PER_BUS {
            report.sweep_truncated = true;
            return;
        }
        // Skip slaves the targeted probes already found.
        if report_has(report, bus, slave) {
            continue;
        }
        let mut buf = [0u16; 1];
        if let Ok(got) = transport.read(bus, slave, FC_READ_INPUT, 0, 1, &mut buf) {
            if got == 1 {
                push_answer(
                    report,
                    bus,
                    DeviceAnswer {
                        bus,
                        slave,
                        brand: None,
                        fc: FC_READ_INPUT,
                        addr: 0,
                        regs: vec![buf[0]],
                    },
                );
            }
        }
    }
}

/// Read one register; `None` on any failure.
fn read_one(
    transport: &mut impl ScanTransport,
    bus: Bus,
    slave: u8,
    fc: u8,
    addr: u16,
) -> Option<u16> {
    let mut buf = [0u16; 1];
    transport
        .read(bus, slave, fc, addr, 1, &mut buf)
        .ok()
        .and_then(|n| if n == 1 { Some(buf[0]) } else { None })
}

fn push_answer(report: &mut ScanReport, bus: Bus, answer: DeviceAnswer) {
    match bus {
        Bus::Inverter => report.inverter.push(answer),
        Bus::Packs => report.packs.push(answer),
    }
}

fn report_len(report: &ScanReport, bus: Bus) -> usize {
    match bus {
        Bus::Inverter => report.inverter.len(),
        Bus::Packs => report.packs.len(),
    }
}

fn report_has(report: &ScanReport, bus: Bus, slave: u8) -> bool {
    match bus {
        Bus::Inverter => report.inverter.iter().any(|a| a.slave == slave),
        Bus::Packs => report.packs.iter().any(|a| a.slave == slave),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modbus::FC_READ_HOLDING;
    use std::collections::HashMap;

    /// Fake transport: answers for configured (bus, slave) pairs.
    struct Fake {
        /// (bus, slave, addr) -> registers returned.
        answers: HashMap<(u8, u8, u16), Vec<u16>>,
        /// Slaves that answer the sweep probe (addr 0, FC04, count 1).
        sweep: Vec<(u8, u8)>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                answers: HashMap::new(),
                sweep: Vec::new(),
            }
        }
        fn answer(&mut self, bus: Bus, slave: u8, addr: u16, regs: &[u16]) {
            self.answers.insert((bus as u8, slave, addr), regs.to_vec());
        }
    }

    impl ScanTransport for Fake {
        fn read(
            &mut self,
            bus: Bus,
            slave: u8,
            _fc: u8,
            addr: u16,
            count: u16,
            out: &mut [u16],
        ) -> Result<usize, ModbusError> {
            if let Some(regs) = self.answers.get(&(bus as u8, slave, addr)) {
                let n = (count as usize).min(regs.len()).min(out.len());
                out[..n].copy_from_slice(&regs[..n]);
                return Ok(n);
            }
            if addr == 0 && self.sweep.contains(&(bus as u8, slave)) && !out.is_empty() {
                out[0] = 0x1234;
                return Ok(1);
            }
            Err(ModbusError::Timeout)
        }
    }

    fn target() -> ScanTarget {
        ScanTarget {
            inverter_brand: "ruixu",
            battery_brand: "ruixu",
            inverter_slave: 1,
            pack_master_slave: 2,
        }
    }

    #[test]
    fn targeted_probes_find_configured_devices() {
        let mut fake = Fake::new();
        // RUiXU inverter: probe is the SAJ table's first register
        // (0x4004 mode, 2 = Running). RUiXU battery: PACE head
        // block at addr 0.
        fake.answer(Bus::Inverter, 1, 0x4004, &[2]);
        fake.answer(Bus::Packs, 2, 0, &[0x0002]);
        let report = run(&mut fake, &target(), &ScanConfig::default());
        assert_eq!(report.inverter.len(), 1);
        assert_eq!(report.inverter[0].slave, 1);
        assert_eq!(report.inverter[0].brand, Some("ruixu"));
        assert_eq!(report.packs.len(), 1);
        assert_eq!(report.packs[0].slave, 2);
        assert_eq!(report.pack_count, None);
        assert!(!report.sweep_truncated);
    }

    #[test]
    fn silent_buses_report_nothing() {
        let mut fake = Fake::new();
        let report = run(&mut fake, &target(), &ScanConfig::default());
        assert!(report.inverter.is_empty());
        assert!(report.packs.is_empty());
    }

    #[test]
    fn sweep_finds_unknown_slaves() {
        let mut fake = Fake::new();
        fake.sweep = vec![(Bus::Inverter as u8, 5), (Bus::Packs as u8, 9)];
        let report = run(
            &mut fake,
            &target(),
            &ScanConfig {
                sweep_unknown: true,
            },
        );
        assert_eq!(report.inverter.len(), 1);
        assert_eq!(report.inverter[0].slave, 5);
        assert_eq!(report.inverter[0].brand, None);
        assert_eq!(report.packs.len(), 1);
        assert_eq!(report.packs[0].slave, 9);
    }

    #[test]
    fn pace_packs_enumerate_per_slave() {
        let mut fake = Fake::new();
        // Two SOK packs at DIP addresses 0 and 1, head block 0..13.
        // addr 0 current (raw 50 = 0.50 A), 1 voltage (raw 5320 = 53.20 V),
        // 2 SOC 80, 7 cycles 42.
        let pack0 = [50u16, 5320, 80, 100, 9000, 10000, 10000, 42, 0, 0, 0, 0, 0];
        let pack1 = [120u16, 5310, 78, 99, 8800, 10000, 10000, 41, 0, 0, 0, 0, 0];
        fake.answer(Bus::Packs, 0, 0, &pack0);
        fake.answer(Bus::Packs, 1, 0, &pack1);
        let t = ScanTarget {
            inverter_brand: "ruixu",
            battery_brand: "sok",
            inverter_slave: 1,
            pack_master_slave: 2,
        };
        let report = run(&mut fake, &t, &ScanConfig::default());
        assert_eq!(report.pack_answers.len(), 2);
        let p0 = &report.pack_answers[0];
        assert_eq!(p0.pack_index, 0);
        assert!((p0.soc.unwrap() - 80.0).abs() < 0.01);
        assert!((p0.volts.unwrap() - 53.20).abs() < 0.01);
        assert_eq!(p0.cycles, Some(42));
        let p1 = &report.pack_answers[1];
        assert!((p1.soc.unwrap() - 78.0).abs() < 0.01);
    }

    #[test]
    fn sigenergy_pack_count_is_read() {
        let mut fake = Fake::new();
        // Inverter probe: first table register 30005 (2 regs).
        fake.answer(Bus::Inverter, 247, 30005, &[0, 1234]);
        // Pack-count register 31024.
        fake.answer(Bus::Inverter, 247, 31024, &[10]);
        let t = ScanTarget {
            inverter_brand: "sigenergy",
            battery_brand: "ruixu",
            inverter_slave: 247,
            pack_master_slave: 2,
        };
        let report = run(&mut fake, &t, &ScanConfig::default());
        assert_eq!(report.pack_count, Some(10));
        assert_eq!(report.inverter[0].brand, Some("sigenergy"));
    }

    #[test]
    fn sunspec_chain_walk_finds_model_802() {
        let mut fake = Fake::new();
        // Common block answers at 40000 (SunS, DID 1, len 65).
        fake.answer(Bus::Inverter, 1, 40000, &[0x5375, 0x6e53]);
        // Chain: 103 len 50 at 40069, then 802 len 62 at 40121.
        fake.answer(Bus::Inverter, 1, 40069, &[103, 50]);
        fake.answer(Bus::Inverter, 1, 40121, &[802, 62]);
        let t = ScanTarget {
            inverter_brand: "solaredge",
            battery_brand: "ruixu",
            inverter_slave: 1,
            pack_master_slave: 2,
        };
        let report = run(&mut fake, &t, &ScanConfig::default());
        assert_eq!(report.sunspec_802_base, Some(40121));
    }

    #[test]
    fn probe_frame_and_parse_round_trip() {
        let frame = probe_frame(1, FC_READ_HOLDING, 0x0000, 1);
        assert_eq!(frame, [0x01, 0x03, 0x00, 0x00, 0x00, 0x01, 0x84, 0x0A]);
        let mut resp = vec![0x01, 0x03, 0x02, 0x12, 0x34];
        let crc = open_solar_esp32_model::crc16_modbus(&resp);
        resp.push((crc & 0xff) as u8);
        resp.push((crc >> 8) as u8);
        let regs = parse_probe_response(&resp, 1, FC_READ_HOLDING, 1).unwrap();
        assert_eq!(regs, vec![0x1234]);
    }
}
