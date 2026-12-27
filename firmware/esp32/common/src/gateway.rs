//! Gateway — the layer between the two Modbus buses and the UI.
//!
//! One read-only view of a two-bus system. The panel has two buses
//! with different devices on them — the inverter bus (slint UART1; on
//! crowpanel the shared bus, inverter slave) and the pack bus (slint
//! UART2 via the Pack 1 BMS master; on crowpanel the shared bus, BMS
//! slave) — and the UI wants one picture: inverter + bank + packs,
//! each with a freshness timestamp. The gateway is that layer: it
//! routes and schedules polls across the two buses, one device at a
//! time by address, and presents the single `GatewayView`.
//!
//! What this is NOT: it is not the Waveshare RS485-to-Ethernet
//! gateway in `docs/WIRING.md` / `plan.md` — that is a physical
//! transport (Modbus TCP / RTU-over-TCP) for the Pi daemon's HAL,
//! a different layer. It is not a second Victron GX / Schneider
//! Conext Gateway either — those are inverter-side boxes that present
//! a device's registers over Modbus TCP; this gateway schedules polls
//! over the panel's own two RS485 buses. There was no existing
//! firmware-side gateway layer to build on — the variant crates poll
//! their channels directly (`slint::modbus`, `crowpanel::modbus`) —
//! so this module is new, and it reuses their shape: the same
//! `ScanTransport` the scanner runs over, the same brand tables.
//!
//! Scheduling rules (the shared-bus constraints, from the crowpanel
//! module docs and the Modbus multidrop model):
//! - One device at a time per bus: `step` performs exactly ONE poll,
//!   then advances the round-robin cursor. A slow or dead device
//!   cannot stall the other bus.
//! - One shared baud/parity/stop per bus: devices on the same bus
//!   must agree. `PollPlan::shared_bus_conflict` flags it when the
//!   installed inverter and battery RTU settings disagree — the
//!   fallback is the second bus (UART2), as the crowpanel docs say.
//! - Read-only: there is no write method anywhere in this module.
//!   Generator Start/Stop stays LOCKED (`model::safety::
//!   GEN_CONTROL_VERIFIED` is false until a live scan verifies the
//!   link and the register mapping). The gateway never touches a
//!   generator register.
//!
//! Wiring (variant crates own their channels; the trait is the seam):
//! - slint: implement `ScanTransport` over the two `Rs485Channel`s,
//!   dispatching on `Bus` (Inverter → UART1 channel, Packs → UART2).
//! - crowpanel: implement it over the single `SharedBus`, setting the
//!   slave id per call.
//!
//! The gateway itself is transport-agnostic and host-tested against a
//! fake transport; the poll tasks that call `step` in a loop are
//! Phase 4 work (PLAN.md §8 P4), not this module.

use crate::batteries::{self, BusConfig};
use crate::scanner::{Bus, ScanTransport};
use crate::selection::BrandSelection;
use open_solar_esp32_model as m;

/// One scheduled poll: a single read of one device.
#[derive(Clone, Copy, Debug)]
pub struct PollSlot {
    /// Which bus to read on.
    pub bus: Bus,
    /// Slave id to ask.
    pub slave: u8,
    /// Function code (FC03 holding / FC04 input).
    pub fc: u8,
    /// First register address.
    pub addr: u16,
    /// Registers to read.
    pub count: u16,
    /// Brand the slot reads for (decode uses its table).
    pub brand: &'static str,
    /// Pack index for per-pack slots (`Some` only when one slave is
    /// one pack, e.g. PACE DIP addresses); `None` otherwise.
    pub pack_index: Option<u8>,
}

/// The poll schedule for an install: every slot, in round-robin
/// order, plus the per-bus RTU settings and the shared-bus check.
#[derive(Clone, Debug)]
pub struct PollPlan {
    /// Slots in round-robin order (inverter and pack slots interleave
    /// by construction: inverter slots first, then pack slots, and
    /// `Gateway::step` walks them in order).
    pub slots: Vec<PollSlot>,
    /// RTU settings the inverter bus needs, if published.
    pub inverter_rtu: Option<BusConfig>,
    /// RTU settings the pack bus needs, if published.
    pub packs_rtu: Option<BusConfig>,
    /// True when the two RTU settings are both published and disagree
    /// — the devices cannot share one bus; use the second bus (UART2).
    pub shared_bus_conflict: bool,
}

impl PollPlan {
    /// Build the schedule for an install: the installed inverter
    /// brand on the inverter bus (at `inverter_slave`) and the
    /// installed battery brand on the pack bus (master at
    /// `pack_master_slave`, or per-pack slaves for PACE-style brands).
    /// Unknown brands contribute no slots.
    /// Build the schedule for a brand selection (the settings
    /// picker's installed brands).
    pub fn for_selection(
        sel: &BrandSelection,
        inverter_slave: u8,
        pack_master_slave: u8,
    ) -> PollPlan {
        Self::for_system(sel.inverter, sel.battery, inverter_slave, pack_master_slave)
    }

    pub fn for_system(
        inverter_brand: &'static str,
        battery_brand: &'static str,
        inverter_slave: u8,
        pack_master_slave: u8,
    ) -> PollPlan {
        let mut slots = Vec::new();
        let mut inverter_rtu = None;
        let mut packs_rtu = None;

        // Inverter brands resolve in the inverters registry first
        // (with a fallback to the batteries registry for
        // Sigenergy/SolarEdge, whose inverter tables still live there
        // — see inverters::profile).
        if let Some(p) = crate::inverters::profile(inverter_brand) {
            inverter_rtu = p.rtu;
            slots.extend(slots_for_table(
                p.brand,
                Bus::Inverter,
                inverter_slave,
                p.poll_fc,
                p.registers,
                None,
            ));
        }
        if let Some(p) = batteries::profile(battery_brand) {
            packs_rtu = p.rtu;
            match p.pack_access {
                batteries::PackAccess::ViaMaster => {
                    slots.extend(slots_for_table(
                        p.brand,
                        Bus::Packs,
                        pack_master_slave,
                        p.poll_fc,
                        p.registers,
                        None,
                    ));
                }
                batteries::PackAccess::PerPackSlave { max_packs } => {
                    for slave in 0..max_packs {
                        slots.extend(slots_for_table(
                            p.brand,
                            Bus::Packs,
                            slave,
                            p.poll_fc,
                            p.registers,
                            Some(slave),
                        ));
                    }
                }
                batteries::PackAccess::NotOnPackBus => {}
            }
        }

        let shared_bus_conflict = match (inverter_rtu, packs_rtu) {
            (Some(a), Some(b)) => rtu_conflicts(a, b),
            _ => false,
        };
        PollPlan {
            slots,
            inverter_rtu,
            packs_rtu,
            shared_bus_conflict,
        }
    }
}

/// Two RTU settings conflict when both are published and disagree on
/// baud, on parity (when both are known), or on stop bits (when both
/// are known). Unknown parity / stop bits never conflict — they are
/// not assumed.
fn rtu_conflicts(a: BusConfig, b: BusConfig) -> bool {
    if a.baud != b.baud {
        return true;
    }
    use batteries::Parity;
    match (a.parity, b.parity) {
        (Parity::Unknown, _) | (_, Parity::Unknown) => {}
        (x, y) if x != y => return true,
        _ => {}
    }
    match (a.stop_bits, b.stop_bits) {
        (Some(x), Some(y)) if x != y => return true,
        _ => {}
    }
    false
}

/// Baud a bus runs at when the selected brand publishes no RTU
/// settings (stub / TCP-only / unknown). Matches the boot default
/// every variant has always used.
pub const DEFAULT_BAUD: u32 = 9600;

impl PollPlan {
    /// Baud the inverter bus must run at for this plan.
    pub fn inverter_baud(&self) -> u32 {
        self.inverter_rtu.map(|c| c.baud).unwrap_or(DEFAULT_BAUD)
    }

    /// Baud the pack bus must run at for this plan.
    pub fn packs_baud(&self) -> u32 {
        self.packs_rtu.map(|c| c.baud).unwrap_or(DEFAULT_BAUD)
    }

    /// Baud a single shared bus must run at for this plan, or `None`
    /// when the two devices' RTU settings conflict — no single baud
    /// satisfies both, so the bus stays where it is (the conflict is
    /// logged and the second-bus fallback applies; see module docs).
    /// When only one side publishes settings, that side's baud wins;
    /// when neither does, the default.
    pub fn shared_baud(&self) -> Option<u32> {
        if self.shared_bus_conflict {
            return None;
        }
        Some(
            self.inverter_rtu
                .map(|c| c.baud)
                .or_else(|| self.packs_rtu.map(|c| c.baud))
                .unwrap_or(DEFAULT_BAUD),
        )
    }
}

/// Live baud reconfiguration a brand change needs on a two-UART
/// variant: `Some(baud)` per bus whose target differs from what the
/// UART currently runs at, `None` where it already matches. Pure
/// decision — the variant crates apply it to their channels between
/// polls (never mid-transaction) and re-probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BaudSwitch {
    pub inverter: Option<u32>,
    pub packs: Option<u32>,
}

impl BaudSwitch {
    pub fn any(&self) -> bool {
        self.inverter.is_some() || self.packs.is_some()
    }
}

/// Decide the live baud switch for a new plan on separate buses.
pub fn baud_switch(current_inverter: u32, current_packs: u32, plan: &PollPlan) -> BaudSwitch {
    BaudSwitch {
        inverter: (plan.inverter_baud() != current_inverter).then(|| plan.inverter_baud()),
        packs: (plan.packs_baud() != current_packs).then(|| plan.packs_baud()),
    }
}

/// Decide the live baud switch for a new plan on one shared bus:
/// `Some(baud)` when the agreed baud differs from current, `None`
/// when it already matches or the plan's RTU settings conflict (no
/// baud satisfies both devices — stay put, conflict already logged).
pub fn shared_baud_switch(current: u32, plan: &PollPlan) -> Option<u32> {
    plan.shared_baud().filter(|&baud| baud != current)
}

/// Maximum registers in one slot read (Modbus allows 125; 64 keeps
/// the response inside the 256-byte buffer in `modbus::read_registers`).
pub const MAX_SLOT_REGS: u16 = 64;
/// Bridge gaps of up to this many registers inside one slot read.
pub const MAX_SLOT_GAP: u16 = 8;

/// Group a brand's register table into slot reads: contiguous runs,
/// bridging gaps of up to `MAX_SLOT_GAP` registers, each run at most
/// `MAX_SLOT_REGS` registers wide. An empty table becomes one probe
/// slot (address 0, one register — a live check that something
/// answers at all).
fn slots_for_table(
    brand: &'static str,
    bus: Bus,
    slave: u8,
    fc: u8,
    table: &[crate::inverters::Register],
    pack_index: Option<u8>,
) -> Vec<PollSlot> {
    if table.is_empty() {
        return vec![PollSlot {
            bus,
            slave,
            fc,
            addr: 0,
            count: 1,
            brand,
            pack_index,
        }];
    }
    let mut slots = Vec::new();
    let mut start = table[0].addr;
    let mut end = table[0].addr + table[0].count as u16;
    for r in &table[1..] {
        let r_end = r.addr + r.count as u16;
        if r.addr <= end + MAX_SLOT_GAP && r_end - start <= MAX_SLOT_REGS {
            if r_end > end {
                end = r_end;
            }
        } else {
            slots.push(PollSlot {
                bus,
                slave,
                fc,
                addr: start,
                count: end - start,
                brand,
                pack_index,
            });
            start = r.addr;
            end = r_end;
        }
    }
    slots.push(PollSlot {
        bus,
        slave,
        fc,
        addr: start,
        count: end - start,
        brand,
        pack_index,
    });
    slots
}

/// The single read-only view the gateway presents to the UI.
#[derive(Clone, Debug)]
pub struct GatewayView {
    /// Inverter-domain SOC, % (e.g. Sigenergy plant ESS SOC).
    pub inverter_soc: Option<f32>,
    /// Inverter-domain power, kW (+ charging).
    pub inverter_power_kw: Option<f32>,
    /// Inverter-domain battery voltage, V (headline voltage on the
    /// inverter bus; pack-bus voltage wins in apply_to_state).
    pub inverter_voltage_v: Option<f32>,
    /// Pack-domain SOC, % (pack bus).
    pub battery_soc: Option<f32>,
    /// Pack-domain voltage, V.
    pub battery_voltage_v: Option<f32>,
    /// Pack-domain power, kW (+ charging).
    pub battery_power_kw: Option<f32>,
    /// Total PV power, kW (inverter domain).
    pub solar_kw: Option<f32>,
    /// Today's PV energy, kWh (inverter domain).
    pub solar_today_kwh: Option<f32>,
    /// Per-string PV readings, in string order (inverter domain).
    pub strings: [Option<m::PvString>; m::STRING_COUNT],
    /// Total load power, kW (inverter domain).
    pub load_kw: Option<f32>,
    /// Today's load energy, kWh (inverter domain).
    pub load_today_kwh: Option<f32>,
    /// AC output voltage, V (inverter domain).
    pub ac_v: Option<f32>,
    /// AC output frequency, Hz (inverter domain).
    pub ac_hz: Option<f32>,
    /// Inverter (sink) temperature, °C (inverter domain).
    pub inv_temp_c: Option<f32>,
    /// Grid power, kW (+ importing).
    pub grid_kw: Option<f32>,
    /// Generator/AUX power, kW.
    pub gen_kw: Option<f32>,
    /// Fault code register value, where the map names one.
    pub fault_code: Option<u32>,
    /// Every decoded inverter register as a labelled row, in table
    /// order; rows appear once their slot has answered.
    pub detail_rows: Vec<m::DetailRow>,
    /// Number of packs, where a map reports it.
    pub pack_count: Option<u16>,
    /// Per-pack readings (index = pack position).
    pub packs: [Option<m::Pack>; m::PACK_COUNT],
    /// Monotonic ms of the last valid inverter-bus poll.
    pub inverter_ts_ms: Option<u64>,
    /// Monotonic ms of the last valid pack-bus poll.
    pub packs_ts_ms: Option<u64>,
    /// Base address of the SunSpec battery model (802), once the
    /// scanner has located it (`None` until then).
    pub sunspec_802_base: Option<u16>,
}

impl Default for GatewayView {
    fn default() -> Self {
        Self {
            inverter_soc: None,
            inverter_power_kw: None,
            inverter_voltage_v: None,
            battery_soc: None,
            battery_voltage_v: None,
            battery_power_kw: None,
            solar_kw: None,
            solar_today_kwh: None,
            strings: [None; m::STRING_COUNT],
            load_kw: None,
            load_today_kwh: None,
            ac_v: None,
            ac_hz: None,
            inv_temp_c: None,
            grid_kw: None,
            gen_kw: None,
            fault_code: None,
            detail_rows: Vec::new(),
            pack_count: None,
            packs: [None; m::PACK_COUNT],
            inverter_ts_ms: None,
            packs_ts_ms: None,
            sunspec_802_base: None,
        }
    }
}

/// What one `step` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    /// A poll ran: which bus/slave, and whether it answered.
    Polled { bus: Bus, slave: u8, ok: bool },
    /// No slots in the plan — nothing to poll.
    Idle,
}

/// The gateway: a poll plan, a round-robin cursor, and the view.
pub struct Gateway {
    plan: PollPlan,
    inverter_brand: &'static str,
    battery_brand: &'static str,
    cursor: usize,
    view: GatewayView,
}

impl Gateway {
    /// Build a gateway for an install.
    pub fn new(plan: PollPlan, inverter_brand: &'static str, battery_brand: &'static str) -> Self {
        Self {
            plan,
            inverter_brand,
            battery_brand,
            cursor: 0,
            view: GatewayView::default(),
        }
    }

    /// The plan this gateway polls.
    pub fn plan(&self) -> &PollPlan {
        &self.plan
    }

    /// The installed brands this gateway polls for (inverter, battery).
    pub fn brands(&self) -> (&'static str, &'static str) {
        (self.inverter_brand, self.battery_brand)
    }

    /// The current read-only view.
    pub fn view(&self) -> &GatewayView {
        &self.view
    }

    /// Record the SunSpec battery-model base address the scanner
    /// found, so the UI can show the battery block is located.
    pub fn set_sunspec_802_base(&mut self, base: u16) {
        self.view.sunspec_802_base = Some(base);
    }

    /// Switch the installed brands (settings picker): new plan, new
    /// brands, cursor back to the first slot, and the view cleared —
    /// readings decoded under the previous brand are never presented
    /// as live under the new one. The caller re-runs the scanner
    /// probe and `apply_to_state` so the UI drops to "—" until the
    /// new brand actually answers.
    pub fn reselect(&mut self, plan: PollPlan, sel: &BrandSelection) {
        self.plan = plan;
        self.inverter_brand = sel.inverter;
        self.battery_brand = sel.battery;
        self.cursor = 0;
        self.view = GatewayView::default();
    }

    /// Perform exactly ONE poll — the next slot in round-robin order —
    /// decode it into the view, and advance the cursor. A failed poll
    /// still advances: a dead device must not stall the other bus.
    /// `now_ms` is monotonic ms since boot, for the view timestamps.
    pub fn step(&mut self, transport: &mut impl ScanTransport, now_ms: u64) -> StepOutcome {
        if self.plan.slots.is_empty() {
            return StepOutcome::Idle;
        }
        let slot = self.plan.slots[self.cursor];
        self.cursor = (self.cursor + 1) % self.plan.slots.len();
        let mut buf = [0u16; MAX_SLOT_REGS as usize];
        let n = (slot.count as usize).min(buf.len());
        match transport.read(
            slot.bus,
            slot.slave,
            slot.fc,
            slot.addr,
            slot.count,
            &mut buf[..n],
        ) {
            Ok(got) => {
                self.decode(slot, &buf[..got], now_ms);
                StepOutcome::Polled {
                    bus: slot.bus,
                    slave: slot.slave,
                    ok: true,
                }
            }
            Err(_) => StepOutcome::Polled {
                bus: slot.bus,
                slave: slot.slave,
                ok: false,
            },
        }
    }

    /// Decode one slot's registers into the view, using the slot
    /// brand's table and headline addresses. Inverter slots resolve
    /// in the inverters registry (fallback: batteries registry);
    /// pack slots in the batteries registry — the two buses can
    /// carry different tables under the same brand key (RUiXU: SAJ
    /// inverter vs PACE battery).
    fn decode(&mut self, slot: PollSlot, regs: &[u16], now_ms: u64) {
        let Some(p) = (match slot.bus {
            Bus::Inverter => crate::inverters::profile(slot.brand),
            Bus::Packs => batteries::profile(slot.brand),
        }) else {
            return;
        };
        match slot.bus {
            Bus::Inverter => self.view.inverter_ts_ms = Some(now_ms),
            Bus::Packs => self.view.packs_ts_ms = Some(now_ms),
        }
        // Decode every table entry inside this slot's range.
        let mut volts: Option<f32> = None;
        let mut amps: Option<f32> = None;
        for r in p.registers {
            if r.addr < slot.addr || r.addr + r.count as u16 > slot.addr + regs.len() as u16 {
                continue;
            }
            let off = (r.addr - slot.addr) as usize;
            let raw = match r.kind {
                crate::inverters::RegKind::U16 => regs[off] as i32,
                crate::inverters::RegKind::I16 => regs[off] as i16 as i32,
                crate::inverters::RegKind::U32 => {
                    ((regs[off] as u32) << 16 | regs[off + 1] as u32) as i32
                }
                crate::inverters::RegKind::I32 => {
                    ((regs[off] as u32) << 16 | regs[off + 1] as u32) as i32
                }
                crate::inverters::RegKind::Str => continue,
            };
            let value = r.decode(raw);
            if slot.bus == Bus::Inverter {
                upsert_detail(&mut self.view.detail_rows, r, value);
                if r.name == "Fault code" {
                    self.view.fault_code = Some(value.max(0.0) as u32);
                }
            }
            if Some(r.addr) == p.soc_addr {
                match slot.bus {
                    Bus::Inverter => self.view.inverter_soc = Some(value),
                    Bus::Packs => self.view.battery_soc = Some(value),
                }
                if let Some(idx) = slot.pack_index {
                    set_pack_soc(&mut self.view, idx, value);
                }
            }
            if Some(r.addr) == p.voltage_addr {
                if slot.bus == Bus::Packs {
                    self.view.battery_voltage_v = Some(value);
                } else {
                    self.view.inverter_voltage_v = Some(value);
                }
                volts = Some(value);
                if let Some(idx) = slot.pack_index {
                    set_pack_volts(&mut self.view, idx, value);
                }
            }
            if Some(r.addr) == p.current_addr {
                amps = Some(value);
            }
            if Some(r.addr) == p.power_addr {
                let kw = to_kw(value, r.unit);
                match slot.bus {
                    Bus::Inverter => self.view.inverter_power_kw = Some(kw),
                    Bus::Packs => self.view.battery_power_kw = Some(kw),
                }
            }
            // Inverter-domain readings (solar / load / AC), where the
            // brand's map reports them. Only the inverter bus carries
            // them; a battery profile has `inverter: None`.
            if slot.bus == Bus::Inverter {
                if let Some(inv) = p.inverter {
                    if Some(r.addr) == inv.solar_power {
                        self.view.solar_kw = Some(to_kw(value, r.unit));
                    }
                    if Some(r.addr) == inv.solar_today {
                        self.view.solar_today_kwh = Some(value);
                    }
                    if Some(r.addr) == inv.load_power {
                        self.view.load_kw = Some(to_kw(value, r.unit));
                    }
                    if Some(r.addr) == inv.load_today {
                        self.view.load_today_kwh = Some(value);
                    }
                    if Some(r.addr) == inv.ac_voltage {
                        self.view.ac_v = Some(value);
                    }
                    if Some(r.addr) == inv.ac_freq {
                        self.view.ac_hz = Some(value);
                    }
                    if Some(r.addr) == inv.inverter_temp {
                        self.view.inv_temp_c = Some(value);
                    }
                    if Some(r.addr) == inv.grid_power {
                        self.view.grid_kw = Some(to_kw(value, r.unit));
                    }
                    if Some(r.addr) == inv.gen_power {
                        self.view.gen_kw = Some(to_kw(value, r.unit));
                    }
                    for (idx, s) in inv.pv_strings.iter().enumerate() {
                        if idx >= m::STRING_COUNT {
                            break;
                        }
                        if r.addr == s.volts || r.addr == s.amps || r.addr == s.power {
                            let mut string = self.view.strings[idx].unwrap_or(m::PvString {
                                kw: 0.0,
                                volts: 0.0,
                                amps: 0.0,
                                mppt: idx as u8 + 1,
                            });
                            if r.addr == s.volts {
                                string.volts = value;
                            }
                            if r.addr == s.amps {
                                string.amps = value;
                            }
                            if r.addr == s.power {
                                string.kw = to_kw(value, r.unit);
                            }
                            self.view.strings[idx] = Some(string);
                        }
                    }
                }
            }
            if Some(r.addr) == p.pack_count_addr {
                self.view.pack_count = Some(value as u16);
            }
            if Some(r.addr) == p.temp_addr {
                if let Some(idx) = slot.pack_index {
                    set_pack_temp(&mut self.view, idx, value);
                }
            }
            if Some(r.addr) == p.cycles_addr {
                if let Some(idx) = slot.pack_index {
                    set_pack_cycles(&mut self.view, idx, value as u32);
                }
            }
        }
        // No power register? Compute it from V × I when both were in
        // this slot's read. The sign follows the BMS current sign,
        // which is unverified for PACE — the live scan confirms it.
        if p.power_addr.is_none() {
            if let (Some(v), Some(i)) = (volts, amps) {
                if slot.bus == Bus::Packs {
                    self.view.battery_power_kw = Some(v * i / 1000.0);
                }
            }
        }
    }

    /// Push the view into the system state the UI reads. Battery
    /// (pack-bus) values win where both buses report; the inverter
    /// values are the fallback. Stored energy is SOC × the reference
    /// bank capacity (`model::BANK_KWH`, 10 × RX-LFP48100). Timestamps
    /// flow through so the model's staleness rule applies. `gen_locked`
    /// is deliberately NOT touched — housekeeping owns it (PLAN.md §7).
    /// Generator readings stay `None`: no documented map reports a
    /// generator power/voltage register for either reference inverter.
    pub fn apply_to_state(&self, state: &mut m::SystemState) {
        Self::apply_view_to_state(&self.view, self.inverter_brand, self.battery_brand, state);
    }

    /// [`Self::apply_to_state`] for a published snapshot: the poll
    /// thread owns the gateway (Phase 2.3) and the UI applies the
    /// view it received through the double-buffer, so the apply
    /// logic must not need the gateway itself.
    pub fn apply_view_to_state(
        view: &GatewayView,
        inverter_brand: &str,
        battery_brand: &str,
        state: &mut m::SystemState,
    ) {
        state.inverter_brand = inverter_brand.to_string();
        state.battery_brand = battery_brand.to_string();
        let soc = view.battery_soc.or(view.inverter_soc);
        state.batt_soc = soc;
        state.batt_v = view.battery_voltage_v;
        state.batt_kw = view.battery_power_kw.or(view.inverter_power_kw);
        state.batt_kwh = soc.map(|s| s / 100.0 * m::BANK_KWH);
        state.packs = view.packs;
        state.solar_kw = view.solar_kw;
        state.solar_today_kwh = view.solar_today_kwh;
        state.strings = view.strings;
        state.load_kw = view.load_kw;
        state.load_today_kwh = view.load_today_kwh;
        state.ac_v = view.ac_v;
        state.ac_hz = view.ac_hz;
        state.inv_temp_c = view.inv_temp_c;
        state.grid_kw = view.grid_kw;
        state.gen_kw = view.gen_kw;
        state.fault_code = view.fault_code;
        state.detail_rows = view.detail_rows.clone();
        // Solar total is the sum of known strings where the map
        // reports per-string power (Sunon PV1+PV2); the headline
        // solar register alone is PV1-only there and must not be
        // labelled total. Brands without strings keep headline.
        let string_kw: Vec<f32> = view.strings.iter().flatten().map(|s| s.kw).collect();
        if !string_kw.is_empty() {
            state.solar_kw = Some(string_kw.iter().sum());
        }
        // Inverter-domain battery voltage fallback (Sunon headline
        // voltage is on the inverter bus, not the pack bus).
        if state.batt_v.is_none() {
            state.batt_v = view.inverter_voltage_v;
        }
        state.inverter_ts_ms = view.inverter_ts_ms;
        state.packs_ts_ms = view.packs_ts_ms;
        let fresh = |ts: Option<u64>| {
            ts.is_some_and(|t| state.now_ms.saturating_sub(t) <= m::STALE_AFTER_MS)
        };
        state.modbus_link_live = fresh(state.inverter_ts_ms) || fresh(state.packs_ts_ms);
    }
}

/// Insert/replace one detail row, keeping register-table order by
/// first appearance. Values format by unit magnitude; unitless
/// registers (state/fault/settings enums) show as integers.
/// Format one detail-row value exactly as the live decode does.
/// Shared with the demo generator so demo detail rows read identically
/// to live ones (same decimals, same unit spacing).
pub(crate) fn format_detail_value(r: &crate::inverters::Register, value: f32) -> String {
    if r.unit.is_empty() || r.unit == "%" {
        format!("{:.0}{}", value, if r.unit == "%" { " %" } else { "" })
    } else if value.abs() >= 100.0 {
        format!("{:.0} {}", value, r.unit)
    } else {
        format!("{:.1} {}", value, r.unit)
    }
}

fn upsert_detail(rows: &mut Vec<m::DetailRow>, r: &crate::inverters::Register, value: f32) {
    let text = format_detail_value(r, value);
    if let Some(row) = rows.iter_mut().find(|row| row.label == r.name) {
        row.value = text;
    } else {
        rows.push(m::DetailRow {
            label: r.name.to_string(),
            value: text,
        });
    }
}

/// A power value in kW, from a decoded register value and its unit.
/// The register tables carry power in "W" (SAJ, Sumry) or "kW"
/// (Sigenergy ESS); anything else passes through unchanged.
fn to_kw(value: f32, unit: &str) -> f32 {
    match unit {
        "kW" => value,
        "W" => value / 1000.0,
        _ => value,
    }
}

fn set_pack_soc(view: &mut GatewayView, idx: u8, soc: f32) {
    let i = idx as usize;
    if i < m::PACK_COUNT {
        let mut pack = view.packs[i].unwrap_or(m::Pack {
            soc: 0.0,
            volts: 0.0,
            temp_c: 0.0,
            cycles: 0,
        });
        pack.soc = soc;
        view.packs[i] = Some(pack);
    }
}

fn set_pack_volts(view: &mut GatewayView, idx: u8, volts: f32) {
    let i = idx as usize;
    if i < m::PACK_COUNT {
        let mut pack = view.packs[i].unwrap_or(m::Pack {
            soc: 0.0,
            volts: 0.0,
            temp_c: 0.0,
            cycles: 0,
        });
        pack.volts = volts;
        view.packs[i] = Some(pack);
    }
}

fn set_pack_temp(view: &mut GatewayView, idx: u8, temp_c: f32) {
    let i = idx as usize;
    if i < m::PACK_COUNT {
        let mut pack = view.packs[i].unwrap_or(m::Pack {
            soc: 0.0,
            volts: 0.0,
            temp_c: 0.0,
            cycles: 0,
        });
        pack.temp_c = temp_c;
        view.packs[i] = Some(pack);
    }
}

fn set_pack_cycles(view: &mut GatewayView, idx: u8, cycles: u32) {
    let i = idx as usize;
    if i < m::PACK_COUNT {
        let mut pack = view.packs[i].unwrap_or(m::Pack {
            soc: 0.0,
            volts: 0.0,
            temp_c: 0.0,
            cycles: 0,
        });
        pack.cycles = cycles;
        view.packs[i] = Some(pack);
    }
}

// ---------------------------------------------------------------------------
// Host-only fixture: a live state for an install, built by driving the
// gateway over a fake transport that answers from the brands' own
// published tables. The host renderers (simulator `--live`, agc and
// crowpanel host mains) use it to pixel-check what the firmware screens
// show once live data flows — and what they show when it cannot (a
// brand with no register map answers the probes and decodes nothing:
// every reading stays "—"). Never compiled into firmware: the values
// are canned, and canned values must never ship on the panel.
// ---------------------------------------------------------------------------

/// Fixture value for one headline register: the sample day's values,
/// so live renders are comparable to the demo renders. Per-pack
/// brands vary by pack index (the slave id on the pack bus).
/// - Battery SOC 78%, 53.1 V, 6 A, 24.5 °C, 212 cycles (the reference
///   RUiXU bank at noon, charging), pack count 10.
/// - RUiXU inverter domain (SAJ): PV 3805 W — the sum of the four
///   strings (1152 + 1143 + 758 + 752 W); strings ~380 V / 2–3 A;
///   load 1800 W; AC 240.1 V / 60 Hz; inverter temp 41.2 °C; solar
///   today 18.5 kWh, load today 12.3 kWh.
/// - SUNON 12 (Sumry): PV total 6500 W = PV1 3575 + PV2 2925 W;
///   no gen/counter registers exist, so those stay "—".
/// - Generator has no documented register — the fixture has no value
///   to give, so it stays "—" (see `model::safety`).
#[cfg(not(target_os = "espidf"))]
fn fixture_headline_value(
    p: &batteries::Profile,
    addr: u16,
    pack_index: Option<u8>,
) -> Option<f32> {
    let i = pack_index.unwrap_or(0) as usize;
    if let Some(inv) = p.inverter {
        if Some(addr) == inv.solar_power {
            // Sumry solar headline is the PV total register (302):
            // PV1+PV2. The SAJ value is its four-string total.
            return Some(if p.brand == "sunon12" { 6500.0 } else { 3805.0 });
        }
        if Some(addr) == inv.solar_today {
            return Some(18.5);
        }
        if Some(addr) == inv.load_power {
            return Some(1800.0);
        }
        if Some(addr) == inv.load_today {
            return Some(12.3);
        }
        if Some(addr) == inv.ac_voltage {
            return Some(240.1);
        }
        if Some(addr) == inv.ac_freq {
            return Some(60.0);
        }
        if Some(addr) == inv.inverter_temp {
            return Some(41.2);
        }
        if Some(addr) == inv.grid_power {
            return Some(0.0);
        }
        if Some(addr) == inv.gen_power {
            return Some(0.0);
        }
        if p.brand == "sunon12" {
            // Plausible SUNON 12 sample values for the detail list
            // (simulator day); unlisted registers stay 0 in fixture.
            let v = match addr {
                100 => Some(0.0),     // fault bitmask: none
                108 => Some(0.0),     // warning bitmask: none
                201 => Some(3.0),     // operation mode: off-grid
                203 => Some(0.0),     // grid frequency: off-grid
                231 => Some(41.0),    // inverter temp
                233 => Some(0.0),     // AC charge current: none
                234 => Some(59.9),    // PV charge current
                255 => Some(1836.0),  // load apparent power
                256 => Some(15.0),    // load rate %
                281 => Some(39.0),    // DCDC temp
                303 => Some(3180.0),  // PV charge power
                338 => Some(0.0),     // grid voltage: off-grid
                601 => Some(1.0),     // output priority setting
                605 => Some(7.5),     // output current
                630 => Some(0.0),     // battery type setting
                632 => Some(0.0),     // charge priority setting
                647 => Some(20.0),    // SOC limit setting
                648 => Some(30.0),    // SOC limit setting
                650 => Some(85.0),    // SOC limit setting
                691 => Some(12000.0), // rated power
                693 => Some(1.0),     // turn-on / remote switch setting
                694 => Some(1.0),     // turn-on / remote switch setting
                707 => Some(1.0),     // N-G bond setting
                _ => None,
            };
            if v.is_some() {
                return v;
            }
        }
        for (idx, s) in inv.pv_strings.iter().enumerate() {
            if p.brand == "sunon12" {
                // SUNON 12 sample day (simulator): PV1 365 V/3575 W,
                // PV2 344 V/2925 W.
                if addr == s.volts {
                    return Some([365.0, 344.0][idx]);
                }
                if addr == s.amps {
                    return Some([9.8, 8.5][idx]);
                }
                if addr == s.power {
                    return Some([3575.0, 2925.0][idx]);
                }
                continue;
            }
            if addr == s.volts {
                return Some([384.0, 381.0, 379.0, 376.0][idx]);
            }
            if addr == s.amps {
                return Some([3.0, 3.0, 2.0, 2.0][idx]);
            }
            if addr == s.power {
                return Some([1152.0, 1143.0, 758.0, 752.0][idx]);
            }
        }
    }
    if Some(addr) == p.soc_addr {
        return Some(match pack_index {
            Some(_) => [79.0, 78.0, 78.0, 77.0, 79.0, 78.0, 76.0, 78.0, 79.0, 77.0][i % 10],
            None => 78.0,
        });
    }
    if Some(addr) == p.voltage_addr {
        return Some(match pack_index {
            Some(_) => 52.6 + (i % 5) as f32 * 0.2,
            None => 53.1,
        });
    }
    if Some(addr) == p.current_addr {
        return Some(6.0);
    }
    if Some(addr) == p.power_addr {
        let unit = p
            .registers
            .iter()
            .find(|r| r.addr == addr)
            .map(|r| r.unit)
            .unwrap_or("W");
        return Some(match unit {
            "kW" => 3.18,
            _ => 3180.0,
        });
    }
    if Some(addr) == p.pack_count_addr {
        return Some(10.0);
    }
    if Some(addr) == p.temp_addr {
        return Some(match pack_index {
            Some(_) => 21.0 + (i % 4) as f32,
            None => 24.5,
        });
    }
    if Some(addr) == p.cycles_addr {
        return Some((212 + i * 3) as f32);
    }
    None
}

/// Fake transport for the fixture: answers every read in range from
/// the brand profile for that bus, so the gateway decodes exactly
/// what the published tables publish. Per-pack slaves past the 10
/// installed packs stay silent; a brand with no table (EG4) answers
/// the probe with a single register and decodes nothing.
#[cfg(not(target_os = "espidf"))]
struct FixtureTransport {
    inverter_brand: &'static str,
    battery_brand: &'static str,
}

#[cfg(not(target_os = "espidf"))]
impl ScanTransport for FixtureTransport {
    fn read(
        &mut self,
        bus: Bus,
        slave: u8,
        _fc: u8,
        addr: u16,
        count: u16,
        out: &mut [u16],
    ) -> Result<usize, crate::modbus::ModbusError> {
        use crate::inverters::RegKind;
        use crate::modbus::ModbusError;
        let n = (count as usize).min(out.len());
        for v in out[..n].iter_mut() {
            *v = 0;
        }
        let (brand, pack_index) = match bus {
            Bus::Inverter => (self.inverter_brand, None),
            Bus::Packs => {
                let access = batteries::profile(self.battery_brand).map(|p| p.pack_access);
                match access {
                    Some(batteries::PackAccess::PerPackSlave { max_packs })
                        if slave < max_packs =>
                    {
                        // Only 10 packs installed; higher DIP addresses
                        // stay silent.
                        if slave as usize >= m::PACK_COUNT {
                            return Err(ModbusError::Timeout);
                        }
                        (self.battery_brand, Some(slave))
                    }
                    _ => (self.battery_brand, None),
                }
            }
        };
        // Inverter slots resolve in the inverters registry (fallback:
        // batteries registry); pack slots in the batteries registry —
        // same split as the gateway decode.
        let Some(p) = (match bus {
            Bus::Inverter => crate::inverters::profile(brand),
            Bus::Packs => batteries::profile(brand),
        }) else {
            return Err(ModbusError::Timeout);
        };
        for r in p.registers {
            if r.addr < addr || r.addr + r.count as u16 > addr + n as u16 {
                continue;
            }
            let Some(value) = fixture_headline_value(p, r.addr, pack_index) else {
                continue;
            };
            let signed = if r.invert { -value } else { value };
            let raw = ((signed - r.offset) / r.scale).round() as i32;
            let off = (r.addr - addr) as usize;
            match r.kind {
                RegKind::U16 | RegKind::I16 => out[off] = raw as u16,
                RegKind::U32 | RegKind::I32 => {
                    let u = raw as u32;
                    out[off] = (u >> 16) as u16;
                    out[off + 1] = (u & 0xffff) as u16;
                }
                RegKind::Str => {}
            }
        }
        // A brand with no table still answers the probe: something is
        // wired, the map is just unknown.
        if p.registers.is_empty() && addr == 0 && n >= 1 {
            out[0] = 1;
        }
        Ok(n)
    }
}

/// Build a live `SystemState` for an install by running the gateway
/// over the fixture transport for three full poll cycles, then
/// applying the view. `now_ms` is the uptime at the end (the clock
/// reads as the firmware's uptime clock would). The state is what the
/// firmware screens would show on that install: decoded values where
/// the brands publish them, "—" everywhere else, `demo_mode` false.
#[cfg(not(target_os = "espidf"))]
pub fn fixture_live_state(
    inverter_brand: &'static str,
    battery_brand: &'static str,
    inverter_slave: u8,
    pack_master_slave: u8,
    now_ms: u64,
) -> m::SystemState {
    let plan = PollPlan::for_system(
        inverter_brand,
        battery_brand,
        inverter_slave,
        pack_master_slave,
    );
    let mut gw = Gateway::new(plan, inverter_brand, battery_brand);
    let mut transport = FixtureTransport {
        inverter_brand,
        battery_brand,
    };
    let mut state = m::SystemState::empty();
    let cycles = gw.plan().slots.len().max(1) * 3;
    let mut now = now_ms.saturating_sub(cycles as u64 * 100);
    for _ in 0..cycles {
        state.now_ms = now;
        gw.step(&mut transport, now);
        gw.apply_to_state(&mut state);
        now += 100;
    }
    state.now_ms = now;
    // Uptime clock, as the firmware housekeeping formats it.
    let secs = now / 1000;
    state.clock_hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modbus::ModbusError;
    use std::collections::HashMap;

    /// Fake transport: answers for configured (bus, slave, addr) pairs.
    struct Fake {
        answers: HashMap<(u8, u8, u16), Vec<u16>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                answers: HashMap::new(),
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
            match self.answers.get(&(bus as u8, slave, addr)) {
                Some(regs) => {
                    let n = (count as usize).min(regs.len()).min(out.len());
                    out[..n].copy_from_slice(&regs[..n]);
                    Ok(n)
                }
                None => Err(ModbusError::Timeout),
            }
        }
    }

    #[test]
    fn plan_for_reference_system_has_documented_slots() {
        // RUiXU inverter (SAJ H2 proxy map) + RUiXU battery (PACE
        // map): seven inverter slots and one pack slot.
        let plan = PollPlan::for_system("ruixu", "ruixu", 1, 2);
        assert_eq!(plan.slots.len(), 8);
        let inv: Vec<_> = plan
            .slots
            .iter()
            .filter(|s| s.bus == Bus::Inverter)
            .collect();
        assert_eq!(inv.len(), 7);
        // Mode/fault/temps, then the big grid/inverter/off-grid run,
        // PV strings, totals, energy counters, battery block (split
        // where the 0xA002–0xA00A gap exceeds the slot gap).
        assert_eq!((inv[0].addr, inv[0].count), (0x4004, 19));
        assert_eq!((inv[1].addr, inv[1].count), (0x4031, 63));
        assert_eq!((inv[2].addr, inv[2].count), (0x4071, 12));
        assert_eq!((inv[3].addr, inv[3].count), (0x408D, 33));
        // Energy counters run the full documented 0x40BF-0x40FD set
        // (PV/battery/inverter/load/backup/sell/feed-in day/month/year/
        // total) — 64 registers, matching the YAML energy_counters block.
        assert_eq!((inv[4].addr, inv[4].count), (0x40BF, 64));
        assert_eq!((inv[5].addr, inv[5].count), (0xA000, 2));
        assert_eq!((inv[6].addr, inv[6].count), (0xA00B, 1));
        let packs: Vec<_> = plan.slots.iter().filter(|s| s.bus == Bus::Packs).collect();
        assert_eq!(packs.len(), 1);
        assert_eq!((packs[0].addr, packs[0].count), (0, 37));
        assert!(!plan.shared_bus_conflict);
    }

    #[test]
    fn reselect_clears_view_and_replans() {
        // Poll the reference install until the view has readings,
        // then switch brands: nothing decoded under ruixu may be
        // presented as live under the new selection.
        let sel = BrandSelection::default();
        let plan = PollPlan::for_selection(&sel, 1, 2);
        let mut gw = Gateway::new(plan, sel.inverter, sel.battery);
        let mut fake = Fake::new();
        fake.answer(Bus::Packs, 2, 0, &[0u16; 37]);
        for _ in 0..gw.plan().slots.len() {
            gw.step(&mut fake, 1_000);
        }
        assert!(gw.view().packs_ts_ms.is_some());

        let sel = BrandSelection::from_keys(Some("sunon12"), Some("sok"));
        let plan = PollPlan::for_selection(&sel, 1, 2);
        gw.reselect(plan, &sel);
        assert_eq!(gw.brands(), ("sunon12", "sok"));
        assert!(gw.view().packs_ts_ms.is_none());
        assert!(gw.view().inverter_ts_ms.is_none());
        assert!(gw.view().battery_soc.is_none());
        assert!(gw
            .plan()
            .slots
            .iter()
            .all(|s| s.brand == "sunon12" || s.brand == "sok"));
        // Applied to state, the UI drops to stale ("—") everywhere.
        let mut state = m::SystemState::empty();
        state.now_ms = 1_000;
        gw.apply_to_state(&mut state);
        assert!(state.batt_soc.is_none() && state.solar_kw.is_none());
        assert!(!state.modbus_link_live);
    }

    #[test]
    fn stub_and_via_inverter_selections_poll_honestly() {
        // EG4 inverter is a stub (empty table): one probe slot, and
        // decoding its answer produces no readings. EG4 battery is
        // via-inverter: no pack slots at all.
        let sel = BrandSelection::from_keys(Some("eg4"), Some("eg4"));
        let plan = PollPlan::for_selection(&sel, 1, 2);
        assert_eq!(plan.slots.len(), 1);
        assert_eq!(plan.slots[0].bus, Bus::Inverter);
        assert_eq!((plan.slots[0].addr, plan.slots[0].count), (0, 1));
        let mut gw = Gateway::new(plan, sel.inverter, sel.battery);
        let mut fake = Fake::new();
        fake.answer(Bus::Inverter, 1, 0, &[42]);
        let out = gw.step(&mut fake, 1_000);
        assert!(matches!(out, StepOutcome::Polled { ok: true, .. }));
        assert!(gw.view().solar_kw.is_none());
        assert!(gw.view().battery_soc.is_none());
    }

    #[test]
    fn sigenergy_plan_groups_registers_into_bounded_slots() {
        let plan = PollPlan::for_system("sigenergy", "ruixu", 247, 2);
        let inv_slots: Vec<_> = plan
            .slots
            .iter()
            .filter(|s| s.bus == Bus::Inverter)
            .collect();
        // Plant runs + inverter runs, each at most 64 registers wide.
        assert!(!inv_slots.is_empty());
        for s in &inv_slots {
            assert!(s.count <= MAX_SLOT_REGS, "slot {} wide", s.count);
        }
        // The 30500–30556 run is the widest; it must fit in one slot.
        assert!(inv_slots.iter().any(|s| s.addr == 30500 && s.count == 56));
    }

    #[test]
    fn pace_plan_has_one_slot_set_per_pack() {
        let plan = PollPlan::for_system("ruixu", "sok", 1, 2);
        let pack_slots: Vec<_> = plan.slots.iter().filter(|s| s.bus == Bus::Packs).collect();
        // Two runs per pack (head block 0..37, strings 150..190).
        assert_eq!(pack_slots.len(), 32);
        assert_eq!(pack_slots[0].pack_index, Some(0));
        assert_eq!(pack_slots[1].pack_index, Some(0));
        assert_eq!(pack_slots[30].pack_index, Some(15));
        assert_eq!(pack_slots[31].slave, 15);
    }

    #[test]
    fn shared_bus_conflict_flags_baud_mismatch() {
        // SolarEdge RTU 115200 vs SOK 9600: cannot share one bus.
        let plan = PollPlan::for_system("solaredge", "sok", 1, 2);
        assert!(plan.shared_bus_conflict);
        // Sigenergy 9600 vs SOK 9600: agree.
        let plan = PollPlan::for_system("sigenergy", "sok", 247, 2);
        assert!(!plan.shared_bus_conflict);
        // Unknown RTU on either side: no conflict claimed.
        let plan = PollPlan::for_system("ruixu", "ruixu", 1, 2);
        assert!(!plan.shared_bus_conflict);
    }

    #[test]
    fn baud_switch_only_flags_buses_that_change() {
        // SolarEdge inverter RTU is 115200, SOK packs 9600.
        let plan = PollPlan::for_system("solaredge", "sok", 1, 2);
        assert_eq!(plan.inverter_baud(), 115200);
        assert_eq!(plan.packs_baud(), 9600);
        // From the 9600/9600 boot state only the inverter bus moves.
        let sw = baud_switch(9600, 9600, &plan);
        assert_eq!(
            sw,
            BaudSwitch {
                inverter: Some(115200),
                packs: None
            }
        );
        assert!(sw.any());
        // Already there: nothing to do (same-baud change is a no-op).
        assert_eq!(baud_switch(115200, 9600, &plan), BaudSwitch::default());
        // Switching back to a 9600 inverter moves it back down live.
        let back = PollPlan::for_system("sigenergy", "sok", 247, 2);
        assert_eq!(baud_switch(115200, 9600, &back).inverter, Some(9600));
    }

    #[test]
    fn baud_switch_defaults_when_brand_publishes_no_rtu() {
        // RUiXU/RUiXU publish no panel RTU settings: both buses fall
        // back to the default, so a bus left at another brand's baud
        // is switched back rather than stranded there.
        let plan = PollPlan::for_system("ruixu", "ruixu", 1, 2);
        assert_eq!(plan.inverter_baud(), DEFAULT_BAUD);
        assert_eq!(plan.packs_baud(), DEFAULT_BAUD);
        assert_eq!(
            baud_switch(115200, 19200, &plan),
            BaudSwitch {
                inverter: Some(DEFAULT_BAUD),
                packs: Some(DEFAULT_BAUD)
            }
        );
        assert!(!baud_switch(DEFAULT_BAUD, DEFAULT_BAUD, &plan).any());
    }

    #[test]
    fn shared_baud_switch_agrees_or_stays_put() {
        // Agreeing pair at a non-default baud: switch to it.
        let plan = PollPlan::for_system("solaredge", "solaredge", 1, 2);
        if !plan.shared_bus_conflict {
            assert_eq!(plan.shared_baud(), Some(115200));
            assert_eq!(shared_baud_switch(9600, &plan), Some(115200));
            assert_eq!(shared_baud_switch(115200, &plan), None);
        }
        // Conflicting pair (115200 vs 9600): no baud satisfies both,
        // stay where we are.
        let conflict = PollPlan::for_system("solaredge", "sok", 1, 2);
        assert!(conflict.shared_bus_conflict);
        assert_eq!(conflict.shared_baud(), None);
        assert_eq!(shared_baud_switch(9600, &conflict), None);
        // Neither side publishes: default, and a stranded bus returns.
        let plain = PollPlan::for_system("ruixu", "ruixu", 1, 2);
        assert_eq!(plain.shared_baud(), Some(DEFAULT_BAUD));
        assert_eq!(shared_baud_switch(115200, &plain), Some(DEFAULT_BAUD));
        assert_eq!(shared_baud_switch(DEFAULT_BAUD, &plain), None);
    }

    #[test]
    fn step_decodes_sigenergy_soc_and_power() {
        let plan = PollPlan::for_system("sigenergy", "ruixu", 247, 2);
        let mut gw = Gateway::new(plan, "sigenergy", "ruixu");
        let mut fake = Fake::new();
        // Plant slot 30005–30015: SOC at 30014, raw 850 -> 85.0%.
        // Plant slot 30035–30051: ESS power at 30037 is I32, so raw
        // 2500 is the LOW word (offset 3), high word 0 -> 2.5 kW.
        // (Slot reads are by start address; answer the runs the plan
        // actually built.)
        fake.answer(
            Bus::Inverter,
            247,
            30005,
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 850, 0],
        );
        fake.answer(
            Bus::Inverter,
            247,
            30035,
            &[0, 0, 0, 2500, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        let mut now = 1000u64;
        let mut saw_soc = false;
        let mut saw_power = false;
        for _ in 0..8 {
            now += 100;
            let outcome = gw.step(&mut fake, now);
            assert_ne!(outcome, StepOutcome::Idle);
            if gw.view().inverter_soc == Some(85.0) {
                saw_soc = true;
            }
            if gw.view().inverter_power_kw == Some(2.5) {
                saw_power = true;
            }
        }
        assert!(saw_soc, "SOC 85.0% was never decoded");
        assert!(saw_power, "ESS power 2.5 kW was never decoded");
    }

    #[test]
    fn step_round_robins_and_survives_dead_devices() {
        let plan = PollPlan::for_system("ruixu", "ruixu", 1, 2);
        let mut gw = Gateway::new(plan, "ruixu", "ruixu");
        let mut fake = Fake::new();
        // Only the inverter answers; the pack master stays silent.
        fake.answer(Bus::Inverter, 1, 0x4004, &[1]);
        let o1 = gw.step(&mut fake, 1000);
        assert_eq!(
            o1,
            StepOutcome::Polled {
                bus: Bus::Inverter,
                slave: 1,
                ok: true
            }
        );
        // The next seven steps run the remaining inverter slots
        // (silent in this fake) and then the pack slot.
        let mut pack_outcome = None;
        for i in 0..7 {
            let o = gw.step(&mut fake, 1100 + i * 100);
            if let StepOutcome::Polled {
                bus: Bus::Packs, ..
            } = o
            {
                pack_outcome = Some(o);
            }
        }
        assert_eq!(
            pack_outcome,
            Some(StepOutcome::Polled {
                bus: Bus::Packs,
                slave: 2,
                ok: false
            })
        );
        // Cursor wrapped: the inverter is polled again.
        let o3 = gw.step(&mut fake, 1800);
        assert_eq!(
            o3,
            StepOutcome::Polled {
                bus: Bus::Inverter,
                slave: 1,
                ok: true
            }
        );
        assert_eq!(gw.view().inverter_ts_ms, Some(1800));
        assert_eq!(gw.view().packs_ts_ms, None);
    }

    #[test]
    fn pace_step_fills_one_pack() {
        let plan = PollPlan::for_system("ruixu", "sok", 1, 2);
        let mut gw = Gateway::new(plan, "ruixu", "sok");
        let mut fake = Fake::new();
        // Pack 0 head block 0..37: current raw 50 (0.50 A), voltage
        // raw 5320 (53.20 V), SOC 80, cycles 42, temp1 raw 245 (24.5 C).
        let mut regs = [0u16; 37];
        regs[0] = 50;
        regs[1] = 5320;
        regs[2] = 80;
        regs[7] = 42;
        regs[31] = 245;
        fake.answer(Bus::Packs, 0, 0, &regs);
        // Step until the pack-0 slot runs (seven inverter slots
        // first, then the pack slot).
        for i in 0..8 {
            gw.step(&mut fake, 1000 + i * 100);
        }
        let pack = gw.view().packs[0].expect("pack 0 filled");
        assert!((pack.soc - 80.0).abs() < 0.01);
        assert!((pack.volts - 53.20).abs() < 0.01);
        assert!((pack.temp_c - 24.5).abs() < 0.01);
        assert_eq!(pack.cycles, 42);
        // Power is computed from V x I: 53.20 * 0.50 / 1000 kW.
        assert!((gw.view().battery_power_kw.unwrap() - 0.0266).abs() < 0.0001);
    }

    #[test]
    fn apply_to_state_maps_view_and_keeps_gen_locked() {
        let plan = PollPlan::for_system("sigenergy", "ruixu", 247, 2);
        let mut gw = Gateway::new(plan, "sigenergy", "ruixu");
        let mut fake = Fake::new();
        fake.answer(
            Bus::Inverter,
            247,
            30005,
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 850, 0],
        );
        for i in 0..8 {
            gw.step(&mut fake, 1000 + i * 100);
        }
        let mut state = m::SystemState::empty();
        state.now_ms = 2000;
        state.gen_locked = true;
        gw.apply_to_state(&mut state);
        assert_eq!(state.batt_soc, Some(85.0));
        // 85% of the 51.2 kWh reference bank.
        assert!((state.batt_kwh.unwrap() - 43.52).abs() < 0.01);
        assert_eq!(state.inverter_ts_ms, Some(1700));
        assert!(state.modbus_link_live);
        // The gateway never touches the generator lock.
        assert!(state.gen_locked);
    }

    #[test]
    fn fixture_sigenergy_sok_decodes_live_values() {
        // Documented-brand install: the fixture answers from the
        // published tables, so the gateway decodes real values and the
        // state shows them — no demo data anywhere.
        let s = fixture_live_state("sigenergy", "sok", 247, 2, 120_000);
        assert!(!s.demo_mode);
        // Bank SOC/voltage/power are the last per-pack slot decoded
        // (pack 10: SOC 77%, 53.4 V) — the gateway's bank value is the
        // last pack read, not a mean. Stable across cycles.
        assert_eq!(s.batt_soc, Some(77.0));
        assert!((s.batt_v.unwrap() - 53.4).abs() < 0.05);
        // Pack-bus power is V x I from the head block: 53.4 V x 6 A.
        assert!((s.batt_kwh.unwrap() - 39.424).abs() < 0.05);
        assert!((s.batt_kw.unwrap() - 0.3204).abs() < 0.001);
        assert_eq!(s.packs.iter().filter(|p| p.is_some()).count(), 10);
        let p0 = s.packs[0].unwrap();
        assert!((p0.soc - 79.0).abs() < 0.01);
        assert!((p0.volts - 52.6).abs() < 0.01);
        assert_eq!(p0.cycles, 212);
        // Inverter domain: Sigenergy SOC + ESS power.
        assert!(s.inverter_ts_ms.is_some());
        assert!(!s.inverter_is_stale());
        assert!(!s.packs_is_stale());
        assert!(s.modbus_link_live);
        // Nothing the gateway does not map is filled: solar, load and
        // generator stay unknown, never sample values.
        assert_eq!(s.solar_kw, None);
        assert_eq!(s.load_kw, None);
        assert_eq!(s.gen_kw, None);
        assert_eq!(s.strings, [None; m::STRING_COUNT]);
        assert_eq!(s.load_curve, None);
    }

    #[test]
    fn fixture_ruixu_reference_decodes_documented_values() {
        // The reference system now has documented maps (SAJ H2 proxy
        // inverter, PACE battery): the fixture answers from the
        // published tables, so the gateway decodes real values and
        // the state shows them — no demo data anywhere.
        let s = fixture_live_state("ruixu", "ruixu", 1, 2, 120_000);
        assert!(!s.demo_mode);
        // Battery (pack bus wins): PACE sample day — 78%, 53.1 V,
        // 6 A -> 0.3186 kW, 39.936 kWh of the 51.2 kWh bank.
        assert_eq!(s.batt_soc, Some(78.0));
        assert!((s.batt_v.unwrap() - 53.1).abs() < 0.05);
        assert!((s.batt_kw.unwrap() - 0.3186).abs() < 0.001);
        assert!((s.batt_kwh.unwrap() - 39.936).abs() < 0.05);
        // ViaMaster: no per-pack slots, so no per-pack rows.
        assert!(s.packs.iter().all(|p| p.is_none()));
        // Inverter domain: SAJ sample day.
        assert!((s.solar_kw.unwrap() - 3.805).abs() < 0.001);
        assert!((s.solar_today_kwh.unwrap() - 18.5).abs() < 0.01);
        assert!((s.load_kw.unwrap() - 1.8).abs() < 0.001);
        assert!((s.load_today_kwh.unwrap() - 12.3).abs() < 0.01);
        assert!((s.ac_v.unwrap() - 240.1).abs() < 0.05);
        assert!((s.ac_hz.unwrap() - 60.0).abs() < 0.05);
        assert!((s.inv_temp_c.unwrap() - 41.2).abs() < 0.05);
        let volts = [384.0, 381.0, 379.0, 376.0];
        let amps = [3.0, 3.0, 2.0, 2.0];
        let kw = [1.152, 1.143, 0.758, 0.752];
        for (i, string) in s.strings.iter().enumerate() {
            let st = string.expect("string decoded");
            assert_eq!(st.mppt, i as u8 + 1);
            assert!((st.volts - volts[i]).abs() < 0.05);
            assert!((st.amps - amps[i]).abs() < 0.05);
            assert!((st.kw - kw[i]).abs() < 0.001);
        }
        // Generator: no documented register, so it stays unknown.
        assert_eq!(s.gen_kw, None);
        // The link is live (devices answered) with real values.
        assert!(!s.inverter_is_stale());
        assert!(!s.packs_is_stale());
        assert!(s.modbus_link_live);
        // And it goes stale again once the polls stop.
        let mut aged = s.clone();
        aged.now_ms = 120_000 + m::STALE_AFTER_MS + 1;
        assert!(aged.any_stale());
        assert!(aged.inverter_is_stale());
        assert!(aged.packs_is_stale());
        let gated = aged.gated_for_display();
        assert_eq!(gated.batt_soc, None);
        assert_eq!(gated.solar_kw, None);
    }

    #[test]
    fn fixture_sunon12_sumry_decodes() {
        // SUNON 12 (Sumry GES48120) + RUiXU battery: solar total is
        // PV1+PV2 (3575+2925 W, headline register 302 agrees), load /
        // AC / temp / grid decode from the Sumry map, battery power
        // sign is canonical (+ charging) with NO invert_sign, and
        // gen/counters — no documented Sumry register — stay dashes.
        let s = fixture_live_state("sunon12", "ruixu", 1, 2, 120_000);
        assert!(!s.demo_mode);
        assert!((s.solar_kw.unwrap() - 6.5).abs() < 0.001);
        assert_eq!(s.solar_today_kwh, None);
        assert_eq!(s.load_today_kwh, None);
        assert!((s.load_kw.unwrap() - 1.8).abs() < 0.001);
        assert!((s.ac_v.unwrap() - 240.1).abs() < 0.01);
        assert!((s.ac_hz.unwrap() - 60.0).abs() < 0.01);
        assert!((s.inv_temp_c.unwrap() - 41.0).abs() < 0.01);
        assert_eq!(s.grid_kw, Some(0.0));
        assert_eq!(s.gen_kw, None);
        assert_eq!(s.fault_code, Some(0));
        // Battery power +charging straight off the wire (279), no flip.
        assert!(s.batt_kw.unwrap() > 0.0);
        assert!(s.strings[0].is_some() && s.strings[1].is_some());
        assert_eq!(s.batt_soc, Some(78.0));
        assert_eq!(s.detail_rows.len(), 38);
        assert!(s.modbus_link_live);
    }

    #[test]
    fn idle_plan_steps_idle() {
        let plan = PollPlan::for_system("nope", "nope", 1, 2);
        assert!(plan.slots.is_empty());
        let mut gw = Gateway::new(plan, "nope", "nope");
        let mut fake = Fake::new();
        assert_eq!(gw.step(&mut fake, 1000), StepOutcome::Idle);
    }
}
