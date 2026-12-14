//! Demo ticker + brand-following demo data (Kiel, Dec 13 2026:
//! "I want to be able to select the inverter in demo mode").
//!
//! The demo day follows the brand selection: pick SUNON 12 in the
//! settings/drawer picker and the demo shows SUNON 12 titles, its two
//! PV strings and a detail screen populated from the Sumry register
//! table (per-leg/gen/counter slots stay honest dashes — no Sumry
//! register documents them); pick RX-12K and it shows the SAJ
//! four-string set. The shape comes from the selected profiles'
//! generated register/headline tables — the same tables the gateway
//! decodes live — never from hand-written per-brand screens:
//!
//! - Headline readings exist only where the profile publishes them
//!   (`inverter_addrs` / headline addresses). A brand with no headline
//!   solar/load map (Victron/Schneider on the panel) shows "—" there
//!   exactly as live would, while its detail rows still populate.
//! - A stub brand (EG4: no panel register table) shows no inverter
//!   readings and an empty detail list — honest dashes, never invented
//!   values for a map that does not exist.
//! - Detail rows are generated for every non-string register in the
//!   selected inverter's table, formatted by the gateway's own
//!   `format_detail_value`, with plausible values derived from the
//!   demo day's coherent quantities (PV1+PV2 = solar total, L1+L2 =
//!   load, battery current = battery power / bus voltage, ...).
//! - Battery selection follows too: a pack-bus battery shows the ten
//!   packs; a via-inverter / charge-table battery shows the bank from
//!   the inverter domain where the inverter publishes it, packs "—".
//!
//! Demo is read-only and never touches live config: cycling brands in
//! demo only re-shapes the sample state (the picker's NVS persistence
//! is the existing selection behaviour, unchanged). The generator
//! stays locked and every surface keeps its DEMO / SAMPLE labelling.
//! When live data flows the gateway's `apply_to_state` overwrites
//! these readings wholesale — real brand and data win.
//!
//! Variation is a slow sine wobble around the sample values — small
//! enough to look like real clouds/load drift, large enough to see the
//! numbers move between 1 s ticks.
//!
//! Also in this module: the History chart synthesis and the derived
//! helpers (time-to-full, self-consumption, battery direction). The
//! chart curves are DEMO ONLY — synthesised from the sample day (a
//! bell-shaped solar curve scaled so its integral matches
//! `solar_today_kwh`, the model's load curve for home, and a SoC path
//! from the day's net flow). Live Modbus history replaces them in
//! Phase 3; nothing here pretends to be a recording.

use crate::batteries::PackAccess;
use crate::selection::BrandSelection;
use open_solar_esp32_model as m;

/// The demo day's coherent quantities, from which every headline
/// reading and detail row for the selected brands is derived.
#[derive(Clone, Copy)]
struct DemoDay {
    solar_kw: f32,
    load_kw: f32,
    soc: f32,
    tick: f64,
}

impl DemoDay {
    fn batt_kw(&self) -> f32 {
        self.solar_kw - self.load_kw
    }
    fn solar_today(&self) -> f32 {
        31.8 + (self.tick / 3600.0 * 6.42) as f32
    }
    fn load_today(&self) -> f32 {
        18.6 + (self.tick / 3600.0 * 3.24) as f32
    }
}

/// A demo state for a brand selection: the approved sample day,
/// re-shaped to the selected inverter/battery profiles.
pub fn sample_state_for(sel: &BrandSelection) -> m::SystemState {
    let mut s = m::sample_state();
    apply_demo_selection(&mut s, sel);
    s
}

/// Re-shape a demo state to a brand selection, keeping the current
/// demo-day quantities (solar/load/SOC) where they exist. Callers:
/// the brand picker actions (when `demo_mode` is on) and the
/// simulator's scene resets. No-op on live state by contract — the
/// caller checks `demo_mode`; this function only writes readings.
pub fn apply_demo_selection(s: &mut m::SystemState, sel: &BrandSelection) {
    s.inverter_brand = sel.inverter.to_string();
    s.battery_brand = sel.battery.to_string();
    s.demo_mode = true;
    s.gen_locked = true;
    let day = DemoDay {
        solar_kw: s.solar_kw.unwrap_or(6.42),
        load_kw: s.load_kw.unwrap_or(3.24),
        soc: s.batt_soc.unwrap_or(78.0),
        tick: s.now_ms as f64 / 1000.0,
    };
    shape(s, sel, &day);
}

/// Advance the demo state by `tick` (seconds since boot, monotonic).
/// The selection is read from the state's brand keys, so a picker
/// change mid-demo is followed on the next tick even if the caller
/// did not re-shape immediately.
pub fn tick_demo(s: &mut m::SystemState, tick: f64) {
    let t = tick;
    // Solar: 6.42 kW ± 0.15, slow cloud drift.
    let solar = (6.42 + 0.15 * (t / 47.0).sin()) as f32;
    // Load: 3.24 kW ± 0.35, faster household variation.
    let load = (3.24 + 0.35 * (t / 23.0).sin()) as f32;
    let net = solar - load;
    // SOC creeps with the net flow (clamped to the sample neighbourhood).
    let soc = (78.0 + (t / 600.0 * net as f64) as f32).clamp(74.0, 82.0);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    let day = DemoDay {
        solar_kw: solar,
        load_kw: load,
        soc,
        tick: t,
    };
    shape(s, &sel, &day);
    // Clock from uptime (no SNTP yet — honest uptime clock).
    let secs = tick as u64;
    s.clock_hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
    // Keep the demo readings "fresh" so nothing goes stale on screen.
    s.now_ms = (tick * 1000.0) as u64;
    s.mark_all_live();
}

/// Per-string shares of the solar total, by string count. Two-string
/// brands (SUNON 12) split PV1/PV2; four-string (RX-12K) keeps the
/// approved sample proportions. Shares always sum to 1.
fn string_shares(n: usize) -> &'static [f32] {
    match n {
        0 => &[],
        1 => &[1.0],
        2 => &[0.55, 0.45],
        3 => &[0.38, 0.34, 0.28],
        _ => &[0.268, 0.262, 0.241, 0.229],
    }
}

/// String voltage for the demo day, by brand shape: SUNON 12 strings
/// sit ~365/344 V, RX-12K strings ~380 V.
fn string_volts(brand: &str, i: usize) -> f32 {
    match brand {
        "sunon12" => [365.0, 344.0, 352.0, 348.0][i.min(3)],
        _ => [384.0, 381.0, 379.0, 376.0][i.min(3)],
    }
}

/// Write the demo day into the state, shaped by the selected
/// profiles. Mirrors the gateway's live rules: headline readings
/// only where the profile publishes the address, battery bank from
/// the pack bus or the inverter domain, packs only on the pack bus.
fn shape(s: &mut m::SystemState, sel: &BrandSelection, day: &DemoDay) {
    let inv = sel.inverter_profile();
    let batt = sel.battery_profile();
    let addrs = inv.inverter;
    let has =
        |f: fn(&crate::batteries::InverterAddrs) -> Option<u16>| addrs.and_then(|a| f(a)).is_some();

    // --- inverter domain headlines ---
    s.solar_kw = has(|a| a.solar_power).then_some(day.solar_kw);
    s.solar_today_kwh = has(|a| a.solar_today).then_some(day.solar_today());
    s.load_kw = has(|a| a.load_power).then_some(day.load_kw);
    s.load_today_kwh = has(|a| a.load_today).then_some(day.load_today());
    s.load_peak_kw = s.load_kw.map(|_| 7.9);
    s.load_avg_kw = s.load_kw.map(|_| 0.78);
    if s.load_kw.is_none() {
        s.load_curve = None;
    } else if s.load_curve.is_none() {
        s.load_curve = Some(m::load_curve_sample());
    }
    // AC voltage reads the headline register's own demo value, so the
    // headline and the detail row always agree (RX-12K off-grid R leg
    // 120.4 V; SUNON 12 output voltage 240.1 V split-phase total).
    s.ac_v = addrs
        .and_then(|a| a.ac_voltage)
        .and_then(|addr| inv.registers.iter().find(|r| r.addr == addr))
        .map(|r| demo_register_value(inv.brand, r, day));
    s.ac_hz = has(|a| a.ac_freq).then_some(60.0);
    s.inv_temp_c = has(|a| a.inverter_temp).then_some(41.0);
    s.grid_kw = has(|a| a.grid_power).then_some(0.0);
    s.grid_on = false;
    s.gen_kw = has(|a| a.gen_power).then_some(0.0);
    // No profile publishes a generator voltage register — honest dash.
    s.gen_v = None;
    s.fault_code = inv
        .registers
        .iter()
        .any(|r| r.name == "Fault code")
        .then_some(0);

    // --- PV strings: only where the profile establishes them ---
    let n_strings = addrs
        .map(|a| a.pv_strings.len())
        .unwrap_or(0)
        .min(m::STRING_COUNT);
    let shares = string_shares(n_strings);
    s.strings = [None; m::STRING_COUNT];
    for (i, slot) in s.strings.iter_mut().take(n_strings).enumerate() {
        let kw = day.solar_kw * shares[i];
        let volts = string_volts(inv.brand, i);
        *slot = Some(m::PvString {
            kw,
            volts,
            amps: kw * 1000.0 / volts,
            // Two-string brands put each string on its own MPPT
            // (SUNON 12 PV1/PV2); four-string brands pair them.
            mppt: if n_strings <= 2 {
                i as u8 + 1
            } else {
                (i / 2 + 1) as u8
            },
        });
    }

    // --- battery domain ---
    let on_pack_bus = batt.pack_access != PackAccess::NotOnPackBus;
    let bank_known = on_pack_bus || inv.soc_addr.is_some() || inv.power_addr.is_some();
    if bank_known {
        s.batt_soc = Some(day.soc);
        s.batt_kw = Some(day.batt_kw());
        s.batt_kwh = Some(day.soc / 100.0 * m::BANK_KWH);
    } else {
        s.batt_soc = None;
        s.batt_kw = None;
        s.batt_kwh = None;
    }
    s.batt_v = if batt.voltage_addr.is_some() || inv.voltage_addr.is_some() {
        Some(53.1)
    } else {
        None
    };
    if on_pack_bus {
        let socs = [79.0, 78.0, 78.0, 77.0, 79.0, 78.0, 76.0, 78.0, 79.0, 77.0];
        for (i, p) in s.packs.iter_mut().enumerate() {
            *p = Some(m::Pack {
                soc: (socs[i] + (day.soc - 78.0)).clamp(70.0, 85.0),
                volts: 52.6 + (i % 5) as f32 * 0.2,
                temp_c: (21 + (i % 4)) as f32,
                cycles: (212 + i * 3) as u32,
            });
        }
    } else {
        s.packs = [None; m::PACK_COUNT];
    }

    // --- detail rows: every non-string register in the selected
    // inverter's table, gateway formatting. Stub (empty table) =
    // empty list, exactly what live decode would produce. ---
    s.detail_rows = inv
        .registers
        .iter()
        .filter(|r| r.kind != crate::inverters::RegKind::Str)
        .map(|r| m::DetailRow {
            label: r.name.to_string(),
            value: crate::gateway::format_detail_value(r, demo_register_value(inv.brand, r, day)),
        })
        .collect();
    s.detail_page = 0;
}

/// Plausible demo value for one register of the selected inverter,
/// derived from the demo day so related rows stay coherent
/// (per-leg sums, PV string sums, V×I≈P). Classification is by the
/// register's published name/unit — the table is the source of
/// truth, this only supplies the sample day's numbers.
fn demo_register_value(brand: &str, r: &crate::inverters::Register, day: &DemoDay) -> f32 {
    let name = r.name.to_ascii_lowercase();
    let solar_w = day.solar_kw * 1000.0;
    let load_w = day.load_kw * 1000.0;
    let batt_w = day.batt_kw() * 1000.0;
    let has = |needle: &str| name.contains(needle);

    // PV strings (PV1..PV4): power shares the solar total, current
    // follows V×I=P at the string voltage.
    for i in 0..4 {
        let tag = format!("pv{}", i + 1);
        if has(&tag) {
            let shares = string_shares(if brand == "sunon12" { 2 } else { 4 });
            let share = shares.get(i).copied().unwrap_or(0.0);
            if has("voltage") {
                return string_volts(brand, i);
            }
            if has("current") {
                return solar_w * share / string_volts(brand, i);
            }
            if has("power") {
                return solar_w * share;
            }
            if has("isolation") {
                return 2000.0;
            }
        }
    }
    if has("pv ac-coupled") || has("pv dc-coupled power") {
        // Victron: AC-coupled PV split across L1/L2, L3 idle;
        // DC-coupled carries the array total.
        if has("l3") {
            return 0.0;
        }
        if has("dc-coupled") {
            return solar_w;
        }
        return solar_w / 2.0;
    }
    if has("pv dc-coupled current") {
        return solar_w / 53.1;
    }
    if has("ac consumption") {
        return if has("l3") { 0.0 } else { load_w / 2.0 };
    }
    if has("grid l") || has("grid current") {
        return 0.0; // off-grid demo day: no grid flow on either leg
    }
    if has("load l1") {
        return load_w * 0.55;
    }
    if has("load l2") {
        return load_w * 0.45;
    }
    if has("fault") || has("warning code") || has("error count") || has("gfci") || has("dvi") {
        return 0.0;
    }
    if has("temperature") {
        if has("environment") {
            return 24.0;
        }
        if has("battery") {
            return 24.5;
        }
        if has("dc transformer") || has("dcdc") {
            return 38.5;
        }
        return 41.0;
    }
    if has("frequency") {
        // Grid frequency is 0 off-grid; load/inverter/output run 60 Hz.
        return if has("grid") { 0.0 } else { 60.0 };
    }
    if r.unit == "kWh" {
        if has("daily battery charge") {
            return 9.4;
        }
        if has("daily battery discharge") {
            return 7.1;
        }
        if has("grid import") || has("grid export") || has("sell") || has("feed-in") {
            return 0.0;
        }
        let today = if has("load") {
            day.load_today()
        } else if has("battery charge") {
            9.4
        } else if has("battery discharge") {
            7.1
        } else {
            day.solar_today()
        };
        if has("month") {
            return today * 22.0;
        }
        if has("year") {
            return today * 240.0;
        }
        if has("total") {
            return today * 900.0;
        }
        return today;
    }
    if r.unit == "%" {
        if has("load rate") {
            return load_w / 120.0; // % of the 12 kW rating
        }
        if has("soc") || has("state of charge") || has("energy percent") {
            return day.soc;
        }
        if has("shutdown") {
            return 10.0;
        }
        if has("restart") {
            return 30.0;
        }
        if has("low capacity") {
            return 15.0;
        }
        return 50.0;
    }
    if r.unit == "V" {
        if has("battery") && has("setting") {
            return 57.6;
        }
        if has("equalization") {
            return 57.6;
        }
        if has("absorption") {
            return 56.8;
        }
        if has("float") {
            return 54.4;
        }
        if has("shutdown") {
            return 44.0;
        }
        if has("restart") {
            return 48.0;
        }
        if has("low voltage") {
            return 42.0;
        }
        if has("nominal") {
            return 48.0;
        }
        if has("dc bus") {
            return 380.0;
        }
        if has("battery") {
            return 53.1;
        }
        if has("off-grid") {
            return 120.4; // inverter output leg, live off-grid
        }
        if has("grid") {
            return 0.0; // off-grid: no grid voltage present
        }
        if brand == "sunon12" && has("output voltage") {
            return 240.1; // split-phase L1+L2 total register
        }
        return 120.4; // per-leg AC voltage
    }
    if r.unit == "A" {
        if has("ac charge current") {
            return 0.0; // off-grid demo day: no AC charging
        }
        if has("pv charge current") {
            return (batt_w / 53.1).max(0.0);
        }
        if has("output current") {
            return load_w / 240.1;
        }
        if has("max charge") || has("charge limit") {
            return 250.0;
        }
        if has("max discharge") || has("discharge limit") {
            return 272.0;
        }
        if has("grid charge") {
            return 0.0;
        }
        if has("battery") {
            return batt_w / 53.1;
        }
        if has("grid") {
            return 0.0;
        }
        if has("dc component") {
            return 0.0;
        }
        // AC output currents follow the load on that leg.
        return load_w / 2.0 / 120.4;
    }
    if r.unit == "W" || r.unit == "VA" {
        let apparent = if r.unit == "VA" { 1.02 } else { 1.0 };
        if has("max solar") || has("rated power") {
            return 12000.0;
        }
        if has("pv charge power") {
            return batt_w.max(0.0);
        }
        if has("max sell") || has("generator") || has("aux") {
            return 0.0;
        }
        if has("grid") {
            return 0.0;
        }
        if has("battery") {
            return batt_w * apparent;
        }
        if has("pv") || has("solar") {
            return solar_w * apparent;
        }
        if has("dc system") {
            return load_w;
        }
        // Load / inverter / output / backup power all carry the load.
        return load_w * apparent;
    }
    if r.unit == "Ah" {
        return 1000.0; // 10 × 100 Ah reference bank
    }
    // Unitless enums / counters / settings.
    if has("number of batteries") {
        return 10.0;
    }
    if has("battery capacity") {
        return 1000.0;
    }
    if has("battery online") || has("inverter enabled") {
        return 1.0;
    }
    if has("active input source") {
        return 240.0; // none — off-grid
    }
    if has("battery state") {
        return if day.batt_kw() > 0.05 { 1.0 } else { 0.0 };
    }
    if has("power factor") {
        return 98.0;
    }
    if has("modbus address") || has("device number") {
        return 1.0;
    }
    if has("firmware") {
        return 804.0; // 0x0324, the register's own example encoding
    }
    if has("working mode") || has("overall state") || has("device state") {
        return 2.0;
    }
    if has("operation mode") {
        return 3.0; // Sumry enum: 3 = off-grid
    }
    if has("direction") {
        return 1.0;
    }
    0.0
}

/// Hours the History chart spans (06:00–22:00, hourly).
pub const HIST_HOURS: [u8; 17] = [
    6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
];

/// Synthesised History curves for one demo day (see module docs).
///
/// Returns `(solar_kw[17], home_kw[17], batt_soc_pct[17])` for
/// HIST_HOURS. Solar is a bell curve peaking at 13:00, scaled so its
/// integral over the day matches `solar_today_kwh`. Home comes from the
/// model's load curve (288 samples, one per 5 min), averaged per hour.
/// Battery is the SoC path implied by the day's net flow, starting at
/// 42% (the mockup's day-start) and ending at the current `batt_soc`.
pub fn history_curves(s: &m::SystemState) -> ([f32; 17], [f32; 17], [f32; 17]) {
    let solar_today = s.solar_today_kwh.unwrap_or(31.8);
    // Bell shape: sin^2 over 06:00–22:00, peak at 14:00. Its integral
    // over the 16 h span is 8 h of peak, so peak = today / 8.
    let peak = solar_today / 8.0;
    let mut solar = [0f32; 17];
    for (i, h) in HIST_HOURS.iter().enumerate() {
        let f = (*h as f32 - 6.0) / 16.0; // 0..1 across the day
        solar[i] = peak * (std::f32::consts::PI * f).sin().powi(2);
    }
    // Home: hourly mean of the model's load curve (288 x 5-min samples).
    let mut home = [0f32; 17];
    if let Some(curve) = &s.load_curve {
        for (i, h) in HIST_HOURS.iter().enumerate() {
            let start = (*h as usize) * 12; // 12 samples per hour
            let mut sum = 0.0f32;
            let mut n = 0usize;
            for v in curve.iter().skip(start).take(12) {
                sum += *v;
                n += 1;
            }
            home[i] = if n > 0 { sum / n as f32 } else { 0.0 };
        }
    } else {
        home = [s.load_kw.unwrap_or(3.24); 17];
    }
    // Battery SoC path: a straight ramp from 42% (the mockup's
    // day-start) to the current bank SoC. The earlier cumulative-net-flow
    // version stayed flat most of the day (home exceeds solar most
    // hours, so the normalised path jumped only where net went
    // positive) and did not read as the mockup's steadily rising
    // charge curve. Demo synthesis only; recorded history replaces it
    // in Phase 3.
    let end_soc = s.batt_soc.unwrap_or(78.0);
    let mut batt = [0f32; 17];
    for (i, b) in batt.iter_mut().enumerate() {
        *b = 42.0 + (end_soc - 42.0) * (i as f32 / 16.0);
    }
    (solar, home, batt)
}

/// Pack health verdict for the Battery detail screen: HEALTHY while a
/// pack sits within 0.5 V of the 53.0 V mini-track centre, CHECK beyond
/// it. Deliberately wider than the model's 0.1 V mini-track tolerance:
/// the sample packs spread ±0.4 V around the centre (52.6–53.4 V) and
/// are all healthy — the 0.1 V rule is for the mini-track visual, not
/// a health verdict. A real drift fault is a larger excursion.
pub fn pack_healthy(p: &m::Pack) -> bool {
    (p.volts - m::PACK_MINI_CENTRE_V).abs() <= 0.5
}

/// Hours to a full bank at the current charge rate, if charging.
/// `None` while discharging, idle, or without a live reading. Takes
/// the (staleness-gated) readings, not the state, so a stale kW can
/// never produce an ETA from frozen numbers.
pub fn hours_to_full(batt_kw: Option<f32>, batt_kwh: Option<f32>) -> Option<f32> {
    match (batt_kw, batt_kwh) {
        (Some(kw), Some(kwh)) if kw > 0.1 => Some(((m::BANK_KWH - kwh) / kw).max(0.0)),
        _ => None,
    }
}

/// Self-consumed share of today's solar, as a percentage.
/// Off-grid, nothing is exported, so this is load-today / solar-today
/// clamped to 100%. `None` without live today-totals. Takes the
/// (staleness-gated) readings, not the state, for the same reason.
pub fn self_consumed_pct(load_today_kwh: Option<f32>, solar_today_kwh: Option<f32>) -> Option<f32> {
    match (load_today_kwh, solar_today_kwh) {
        (Some(load), Some(solar)) if solar > 0.0 => Some((load / solar * 100.0).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// Battery direction as a word — never a bare +/- sign (mockup rule R1).
/// Returns ("CHARGING" | "DISCHARGING" | "IDLE", signed kW). `None`
/// (no live reading) is IDLE with no kW — callers render "—" for it.
/// Takes the (staleness-gated) reading, not the state.
pub fn batt_direction(batt_kw: Option<f32>) -> (&'static str, Option<f32>) {
    match batt_kw {
        Some(kw) if kw > 0.05 => ("CHARGING", Some(kw)),
        Some(kw) if kw < -0.05 => ("DISCHARGING", Some(kw)),
        Some(kw) => ("IDLE", Some(kw)),
        None => ("IDLE", None),
    }
}

/// Generator state word for the status strip. Takes the
/// (staleness-gated) reading, not the state.
pub fn gen_running(gen_kw: Option<f32>) -> bool {
    matches!(gen_kw, Some(kw) if kw > 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticker_moves_values_but_stays_sane() {
        let mut s = m::sample_state();
        tick_demo(&mut s, 0.0);
        let solar0 = s.solar_kw.unwrap();
        tick_demo(&mut s, 120.0);
        let solar1 = s.solar_kw.unwrap();
        assert!((solar0 - 6.42).abs() < 0.2);
        assert!((solar1 - 6.42).abs() < 0.2);
        assert_ne!(solar0, solar1);
        assert!(s.batt_soc.unwrap() >= 74.0 && s.batt_soc.unwrap() <= 82.0);
        assert!(!s.inverter_is_stale());
    }

    #[test]
    fn pack_healthy_uses_half_volt_tolerance() {
        let s = m::sample_state();
        // All sample packs (52.6–53.4 V) are healthy.
        assert!(s.packs.iter().flatten().all(pack_healthy));
        let mut drifted = s.packs[0].unwrap();
        drifted.volts = 52.0;
        assert!(!pack_healthy(&drifted));
        drifted.volts = 53.6;
        assert!(!pack_healthy(&drifted));
    }

    #[test]
    fn history_curves_are_sane_and_end_at_current_soc() {
        let s = m::sample_state();
        let (solar, home, batt) = history_curves(&s);
        // Solar bell: zero at the ends, peak midday (14:00, index 8).
        // Peak = today / 8 h = 31.8 / 8 ≈ 3.98 kW.
        assert!(solar[0] < 0.01);
        assert!(solar[16] < 0.01);
        assert!(solar[8] > 3.5 && solar[8] < 4.5);
        assert!(solar[7] > 3.5);
        // Home comes from the load curve: positive all day.
        assert!(home.iter().all(|&v| v > 0.0));
        // Battery path starts at 42% and ends at the bank SoC.
        assert!((batt[0] - 42.0).abs() < 0.01);
        assert!((batt[16] - s.batt_soc.unwrap()).abs() < 0.01);
        // Monotonic non-decreasing (demo day only charges).
        for w in batt.windows(2) {
            assert!(w[1] + 0.001 >= w[0]);
        }
    }

    #[test]
    fn hours_to_full_matches_sample_values() {
        let s = m::sample_state();
        // (51.2 - 39.9) / 3.18 ≈ 3.55 h.
        let h = hours_to_full(s.batt_kw, s.batt_kwh).unwrap();
        assert!((h - 3.55).abs() < 0.05);
        assert!(hours_to_full(Some(-1.0), s.batt_kwh).is_none());
        // No live reading: no ETA, never a number from nothing.
        assert!(hours_to_full(None, s.batt_kwh).is_none());
        assert!(hours_to_full(s.batt_kw, None).is_none());
    }

    #[test]
    fn self_consumed_is_load_over_solar() {
        let s = m::sample_state();
        // 18.6 / 31.8 ≈ 58%.
        let p = self_consumed_pct(s.load_today_kwh, s.solar_today_kwh).unwrap();
        assert!((p - 58.5).abs() < 0.5);
        assert!(self_consumed_pct(None, s.solar_today_kwh).is_none());
        assert!(self_consumed_pct(s.load_today_kwh, None).is_none());
    }

    #[test]
    fn batt_direction_words() {
        let mut s = m::sample_state();
        assert_eq!(batt_direction(s.batt_kw).0, "CHARGING");
        s.batt_kw = Some(-1.5);
        assert_eq!(batt_direction(s.batt_kw).0, "DISCHARGING");
        s.batt_kw = Some(0.0);
        assert_eq!(batt_direction(s.batt_kw).0, "IDLE");
        // No live reading: IDLE with no kW to print.
        assert_eq!(batt_direction(None), ("IDLE", None));
        assert!(gen_running(Some(1.8)));
        assert!(!gen_running(Some(0.0)));
        assert!(!gen_running(None));
    }

    fn row<'a>(s: &'a m::SystemState, label: &str) -> Option<&'a str> {
        s.detail_rows
            .iter()
            .find(|r| r.label == label)
            .map(|r| r.value.as_str())
    }

    #[test]
    fn sunon_demo_follows_selection() {
        let sel = BrandSelection::from_keys(Some("sunon12"), Some("ruixu"));
        let mut s = sample_state_for(&sel);
        tick_demo(&mut s, 120.0);
        assert!(s.demo_mode && s.gen_locked);
        assert_eq!(sel.inverter_model_short(), "SUNON 12");
        // Two PV strings summing to the solar total.
        let strings: Vec<_> = s.strings.iter().flatten().collect();
        assert_eq!(strings.len(), 2);
        let sum: f32 = strings.iter().map(|st| st.kw).sum();
        assert!((sum - s.solar_kw.unwrap()).abs() < 0.01);
        assert_eq!(s.ac_v, Some(240.1));
        // Sumry map has no gen/counter registers: honest dashes,
        // never zeros (the Deye proxy claimed all three).
        assert_eq!(s.gen_kw, None);
        assert_eq!(s.gen_v, None);
        assert_eq!(s.solar_today_kwh, None);
        assert_eq!(s.load_today_kwh, None);
        assert_eq!(s.fault_code, Some(0));
        // Detail rows populated from the Sumry table: 38 registers
        // (29 live + 9 read-only settings), load coherent.
        assert_eq!(s.detail_rows.len(), 38);
        assert_eq!(s.detail_rows.len(), sel.inverter_profile().registers.len());
        let load_w = s.load_kw.unwrap() * 1000.0;
        let load_row: f32 = row(&s, "Load power")
            .unwrap()
            .trim_end_matches(" W")
            .parse()
            .unwrap();
        assert!((load_row - load_w).abs() < 2.0, "{load_row} vs {load_w}");
        assert_eq!(row(&s, "Fault code"), Some("0"));
        assert_eq!(row(&s, "Rated power"), Some("12000 W"));
        assert_eq!(row(&s, "AC charge current"), Some("0.0 A"));
        assert!(row(&s, "PV charge current").is_some());
        assert!(row(&s, "PV1 power").is_some() && row(&s, "PV2 power").is_some());
        assert!(row(&s, "PV3 power").is_none());
        // No per-leg rows exist in the Sumry map — none are invented.
        assert!(row(&s, "Load L1 power").is_none());
        assert!(row(&s, "Load L2 power").is_none());
    }

    #[test]
    fn rx12k_demo_follows_selection() {
        let sel = BrandSelection::default();
        let mut s = sample_state_for(&sel);
        tick_demo(&mut s, 120.0);
        assert_eq!(sel.inverter_model_short(), "RX-12K");
        let strings: Vec<_> = s.strings.iter().flatten().collect();
        assert_eq!(strings.len(), 4);
        let sum: f32 = strings.iter().map(|st| st.kw).sum();
        assert!((sum - s.solar_kw.unwrap()).abs() < 0.01);
        assert_eq!(s.ac_v, Some(120.4));
        // No grid/gen headline registers in the SAJ panel map: dashes.
        assert_eq!(s.grid_kw, None);
        assert_eq!(s.gen_kw, None);
        assert_eq!(s.detail_rows.len(), sel.inverter_profile().registers.len());
        assert!(row(&s, "PV4 power").is_some());
        assert!(row(&s, "Battery energy percent (SOC)").is_some());
    }

    #[test]
    fn stub_and_tcp_brands_are_honest_in_demo() {
        // EG4 stub: no table, no invented inverter readings or rows.
        let sel = BrandSelection::from_keys(Some("eg4"), Some("ruixu"));
        let s = sample_state_for(&sel);
        assert!(s.detail_rows.is_empty());
        assert_eq!(s.solar_kw, None);
        assert_eq!(s.load_kw, None);
        assert_eq!(s.ac_v, None);
        assert!(s.strings.iter().all(|st| st.is_none()));
        // The pack-bus battery still demos (it has a real map).
        assert!(s.batt_soc.is_some() && s.packs.iter().all(|p| p.is_some()));
        // Victron/Schneider: documented tables populate detail rows,
        // headline solar/load stay dashes (no panel headline map).
        for key in ["victron", "schneider"] {
            let sel = BrandSelection::from_keys(Some(key), Some("ruixu"));
            let s = sample_state_for(&sel);
            assert!(!s.detail_rows.is_empty(), "{key}");
            assert_eq!(s.solar_kw, None, "{key}");
            assert_eq!(s.load_kw, None, "{key}");
            assert!(s.strings.iter().all(|st| st.is_none()), "{key}");
        }
        let sel = BrandSelection::from_keys(Some("victron"), Some("ruixu"));
        let s = sample_state_for(&sel);
        assert!(row(&s, "AC consumption L1").is_some());
        assert_eq!(row(&s, "AC consumption L3"), Some("0.0 W"));
    }

    #[test]
    fn battery_selection_follows_in_demo() {
        // Via-inverter battery: bank from the inverter domain, no packs.
        let sel = BrandSelection::from_keys(Some("sunon12"), Some("eg4"));
        let s = sample_state_for(&sel);
        assert!(s.batt_soc.is_some() && s.batt_v.is_some());
        assert!(s.packs.iter().all(|p| p.is_none()));
        // Pack-bus battery: ten packs.
        let sel = BrandSelection::from_keys(Some("sunon12"), Some("sok"));
        let s = sample_state_for(&sel);
        assert!(s.packs.iter().all(|p| p.is_some()));
        // No bank source at all (stub inverter + via-inverter battery):
        // bank readings are honest dashes, not sample leftovers.
        let sel = BrandSelection::from_keys(Some("eg4"), Some("eg4"));
        let s = sample_state_for(&sel);
        assert_eq!(s.batt_soc, None);
        assert_eq!(s.batt_kw, None);
        assert_eq!(s.batt_v, None);
    }

    #[test]
    fn switching_selection_reshapes_demo_without_touching_settings() {
        let mut s = sample_state_for(&BrandSelection::default());
        tick_demo(&mut s, 120.0);
        let net_before = s.net.clone();
        let mqtt_host = s.mqtt.host.clone();
        let sel = BrandSelection::from_keys(Some("sunon12"), Some("eg4"));
        apply_demo_selection(&mut s, &sel);
        assert_eq!(s.inverter_brand, "sunon12");
        assert_eq!(s.strings.iter().flatten().count(), 2);
        assert!(s.packs.iter().all(|p| p.is_none()));
        // Settings/config untouched by the demo re-shape.
        assert_eq!(s.net, net_before);
        assert_eq!(s.mqtt.host, mqtt_host);
        assert!(s.demo_mode && s.gen_locked);
        // And back: tick follows the keys on its own.
        s.inverter_brand = "ruixu".to_string();
        s.battery_brand = "ruixu".to_string();
        tick_demo(&mut s, 180.0);
        assert_eq!(s.strings.iter().flatten().count(), 4);
        assert!(s.packs.iter().all(|p| p.is_some()));
    }
}
