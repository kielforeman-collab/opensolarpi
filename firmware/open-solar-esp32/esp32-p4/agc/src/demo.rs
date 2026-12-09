//! Demo ticker: keeps the values on screen moving until live Modbus data
//! flows (same first-flash situation as muse's `demo_mode`).
//!
//! The AGC never draws a SAMPLE DATA badge — the state is simply the
//! current readings, and while there is no Modbus link those readings are
//! the sample set, gently varied so the screen is visibly alive. Once
//! the Modbus tasks land (Phase 3), they replace this ticker; the render
//! path does not care where the numbers came from.
//!
//! Variation is a slow sine wobble around the sample values — small
//! enough to look like real clouds/load drift, large enough to see the
//! bars and numbers move between 1 s ticks.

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
    // Clock from uptime (no SNTP yet — honest uptime clock, like muse).
    let secs = tick as u64;
    s.clock_hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
    // Keep the demo readings "fresh" so nothing goes stale on screen.
    s.now_ms = (tick * 1000.0) as u64;
    s.mark_all_live();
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
}
