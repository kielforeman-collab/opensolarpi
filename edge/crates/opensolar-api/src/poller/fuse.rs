#[allow(unused_imports)]
use super::*;

/// Hybrid Battery Telemetry Fusion:
/// Uses inverter closed-loop bank power/voltage by default, and enriches with
/// direct RS485/CAN BMS pack SOC, capacity, and per-cell voltages when online.
pub(super) fn fuse_battery_bank(
    inverters: &[InverterMetrics],
    packs: Vec<BatteryPackMetrics>,
    configured_bank_kwh: f64,
) -> BatteryBankMetrics {
    let online_packs: Vec<&BatteryPackMetrics> = packs.iter().filter(|p| p.online).collect();
    let online_invs: Vec<&InverterMetrics> = inverters.iter().filter(|i| i.online).collect();

    let inv_power_w: f64 = online_invs.iter().map(|i| i.battery_power_w).sum();
    let inv_current_a: f64 = online_invs.iter().map(|i| i.battery_current_a).sum();
    let inv_voltage_v = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_voltage_v).sum::<f64>() / online_invs.len() as f64
    };
    let inv_soc = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_soc_pct).sum::<f64>() / online_invs.len() as f64
    };
    let inv_temp = online_invs
        .iter()
        .map(|i| i.battery_temp_c)
        .fold(0.0f64, f64::max);

    let (source, soc_pct, soh_pct, voltage_v, current_a, power_w, full_kwh, rem_kwh, max_temp) =
        if !online_packs.is_empty() {
            let avg_soc =
                online_packs.iter().map(|p| p.soc_pct).sum::<f64>() / online_packs.len() as f64;
            let avg_soh =
                online_packs.iter().map(|p| p.soh_pct).sum::<f64>() / online_packs.len() as f64;
            let avg_v =
                online_packs.iter().map(|p| p.voltage_v).sum::<f64>() / online_packs.len() as f64;
            let pack_max_t = online_packs
                .iter()
                .flat_map(|p| p.temperatures_c.iter().copied())
                .fold(inv_temp, f64::max);
            let total_full_ah: f64 = online_packs.iter().map(|p| p.full_ah).sum();
            let total_rem_ah: f64 = online_packs.iter().map(|p| p.remaining_ah).sum();
            let nominal_v = if avg_v > 10.0 { avg_v } else { 51.2 };
            let full_kwh = (total_full_ah * nominal_v) / 1000.0;
            let rem_kwh = (total_rem_ah * nominal_v) / 1000.0;

            let src = if online_invs.is_empty() {
                "direct_bms"
            } else {
                "hybrid"
            };
            let power = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.voltage_v * p.current_a).sum()
            } else {
                inv_power_w
            };
            let current = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.current_a).sum()
            } else {
                inv_current_a
            };
            (
                src.to_string(),
                avg_soc,
                avg_soh,
                avg_v,
                current,
                power,
                full_kwh,
                rem_kwh,
                pack_max_t,
            )
        } else {
            // Closed-loop fallback uses configured bank capacity; SOH=0.0 (unknown) without direct BMS
            let full_kwh = configured_bank_kwh.max(0.0);
            let rem_kwh = full_kwh * (inv_soc / 100.0);
            (
                "inverter_closed_loop".to_string(),
                inv_soc,
                0.0,
                inv_voltage_v,
                inv_current_a,
                inv_power_w,
                full_kwh,
                rem_kwh,
                inv_temp,
            )
        };

    let cell_min_mv = online_packs
        .iter()
        .filter(|p| p.cell_min_mv > 0)
        .map(|p| p.cell_min_mv)
        .min();
    let cell_max_mv = online_packs
        .iter()
        .filter(|p| p.cell_max_mv > 0)
        .map(|p| p.cell_max_mv)
        .max();
    let cell_delta_mv = match (cell_min_mv, cell_max_mv) {
        (Some(lo), Some(hi)) => Some(hi.saturating_sub(lo)),
        _ => None,
    };

    let estimated_runtime_min = if power_w < -50.0 {
        // Discharging: time until 10% reserve SOC
        let usable_kwh = (rem_kwh - full_kwh * 0.10).max(0.0);
        Some(((usable_kwh / (-power_w / 1000.0)) * 60.0).round() as u32)
    } else if power_w > 50.0 {
        // Charging: time until 100% SOC
        let needed_kwh = (full_kwh - rem_kwh).max(0.0);
        Some(((needed_kwh / (power_w / 1000.0)) * 60.0).round() as u32)
    } else {
        None
    };

    BatteryBankMetrics {
        source,
        soc_pct,
        soh_pct,
        voltage_v,
        current_a,
        power_w,
        remaining_kwh: (rem_kwh * 100.0).round() / 100.0,
        full_capacity_kwh: (full_kwh * 100.0).round() / 100.0,
        cell_min_mv,
        cell_max_mv,
        cell_delta_mv,
        max_temp_c: max_temp,
        estimated_runtime_min,
        packs,
    }
}
