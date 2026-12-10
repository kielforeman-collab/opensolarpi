//! Demo ticker: keeps the values on screen moving until live Modbus data
//! flows (first flash shows sample values, gently varied).
//!
//! Variation is a slow sine wobble around the sample values — small
//! enough to look like real clouds/load drift, large enough to see the
//! numbers move between 1 s ticks. Once the Modbus tasks land (Phase 3),
//! they replace this ticker; the render path does not care where the
//! numbers came from.
//!
//! Also in this module: the History chart synthesis and the derived
//! helpers (time-to-full, self-consumption, battery direction). The
//! chart curves are DEMO ONLY — synthesised from the sample day (a
//! bell-shaped solar curve scaled so its integral matches
//! `solar_today_kwh`, the model's load curve for home, and a SoC path
//! from the day's net flow). Live Modbus history replaces them in
//! Phase 3; nothing here pretends to be a recording.

use open_solar_esp32_model as m;

/// Advance the demo state by `tick` (seconds since boot, monotonic).
/// Only touches the live-varying readings; settings and static facts
/// (pack voltages, runtimes) stay as sampled.
pub fn tick_demo(s: &mut m::SystemState, tick: f64) {
    let t = tick;
    // Solar: 6.42 kW ± 0.15, slow cloud drift.
    let solar = (6.42 + 0.15 * (t / 47.0).sin()) as f32;
    s.solar_kw = Some(solar);
    // Strings share the drift, keeping their relative order.
    let shares = [0.268, 0.262, 0.241, 0.229];
    for (i, st) in s.strings.iter_mut().flatten().enumerate() {
        st.kw = solar * shares[i];
    }
    s.solar_today_kwh = Some(31.8 + (t / 3600.0 * 6.42) as f32);
    // Load: 3.24 kW ± 0.35, faster household variation.
    let load = (3.24 + 0.35 * (t / 23.0).sin()) as f32;
    s.load_kw = Some(load);
    s.load_today_kwh = Some(18.6 + (t / 3600.0 * 3.24) as f32);
    // Battery follows the balance: charge when solar > load.
    let net = solar - load;
    s.batt_kw = Some(net);
    s.batt_kwh = Some(39.9 + (t / 3600.0 * net as f64) as f32);
    // SOC creeps with the net flow (clamped to the sample neighbourhood).
    let soc = 78.0 + (t / 600.0 * net as f64) as f32;
    s.batt_soc = Some(soc.clamp(74.0, 82.0));
    // Pack SOCs follow the bank, keeping their offsets.
    let base = [79.0, 78.0, 78.0, 77.0, 79.0, 78.0, 76.0, 78.0, 79.0, 77.0];
    for (i, p) in s.packs.iter_mut().flatten().enumerate() {
        p.soc = (base[i] + (soc - 78.0)).clamp(70.0, 85.0);
    }
    // Clock from uptime (no SNTP yet — honest uptime clock).
    let secs = tick as u64;
    s.clock_hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
    // Keep the demo readings "fresh" so nothing goes stale on screen.
    s.now_ms = (tick * 1000.0) as u64;
    s.mark_all_live();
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
}
