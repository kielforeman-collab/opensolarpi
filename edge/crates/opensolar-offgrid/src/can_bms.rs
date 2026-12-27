use opensolar_core::{CanBmsProtocol, SiteSnapshot, VirtualCanBmsConfig};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanFrameSummary {
    /// Standard 11-bit CAN arbitration ID (e.g. `0x351`, `0x355`, `0x356`, `0x359`, `0x35E`).
    pub can_id_hex: String,
    pub label: String,
    pub payload_hex: String,
    pub bytes: [u8; 8],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualCanBmsStatus {
    pub enabled: bool,
    pub interface: String,
    pub socketcan_present: bool,
    pub protocol: CanBmsProtocol,
    pub aggregated_packs: usize,
    pub charge_voltage_limit_v: f64,
    pub charge_current_limit_a: f64,
    pub discharge_current_limit_a: f64,
    pub pack_soc_pct: f64,
    pub pack_soh_pct: f64,
    pub min_cell_mv: u16,
    pub max_cell_mv: u16,
    pub cell_delta_mv: u16,
    pub min_temp_c: f64,
    pub max_temp_c: f64,
    pub charge_blocked_cold: bool,
    pub cell_taper_active: bool,
    pub heater_pad_active: bool,
    pub derate_reason: String,
    pub frames: Vec<CanFrameSummary>,
}

/// Stateful Cold-Weather Battery Heater & Virtual Closed-Loop CAN-Bus BMS Aggregator.
/// Combines multiple RS485 BMS packs into standard Pylontech/Luxpower 500kbps CAN frames
/// (`0x351`, `0x355`, `0x356`, `0x359`, `0x35E`) with cell-level charge tapering and cold lockout.
#[derive(Debug, Default, Clone)]
pub struct VirtualCanBmsEngine {
    pub heater_pad_active: bool,
}

fn extract_min_temp_c(snap: Option<&SiteSnapshot>) -> f64 {
    if let Some(s) = snap {
        let min_t = s
            .battery_bank
            .packs
            .iter()
            .flat_map(|p| p.temperatures_c.iter().copied())
            .fold(f64::INFINITY, f64::min);
        if min_t.is_finite() {
            min_t
        } else {
            s.battery_bank.max_temp_c
        }
    } else {
        22.0
    }
}

impl VirtualCanBmsEngine {
    pub fn evaluate(
        &mut self,
        cfg: &VirtualCanBmsConfig,
        snap: Option<&SiteSnapshot>,
    ) -> VirtualCanBmsStatus {
        let min_temp_c = extract_min_temp_c(snap);
        if snap.is_none()
            || snap
                .map(|s| s.battery_bank.packs.is_empty())
                .unwrap_or(true)
        {
            self.heater_pad_active = false;
            return self.status(cfg, snap);
        }

        // Cold-weather warming pad hysteresis (e.g. ON < 2.0°C, OFF >= 8.0°C)
        if min_temp_c < cfg.heater_on_c {
            self.heater_pad_active = true;
        } else if min_temp_c >= cfg.heater_off_c {
            self.heater_pad_active = false;
        }

        self.status(cfg, snap)
    }

    /// Pure read-only CAN-BMS status projection (does not mutate heater hysteresis state).
    pub fn status(
        &self,
        cfg: &VirtualCanBmsConfig,
        snap: Option<&SiteSnapshot>,
    ) -> VirtualCanBmsStatus {
        let socketcan_present = Path::new("/sys/class/net").join(&cfg.interface).exists();

        let (
            packs_count,
            soc,
            soh,
            voltage_v,
            current_a,
            min_cell_mv,
            max_cell_mv,
            min_temp_c,
            max_temp_c,
        ) = if let Some(s) = snap {
            let packs = &s.battery_bank.packs;
            let min_t = extract_min_temp_c(snap);
            let max_t = packs
                .iter()
                .flat_map(|p| p.temperatures_c.iter().copied())
                .fold(f64::NEG_INFINITY, f64::max);
            let avg_soh = if packs.is_empty() {
                100.0
            } else {
                packs.iter().map(|p| p.soh_pct).sum::<f64>() / packs.len() as f64
            };
            (
                packs.len(),
                s.battery_bank.soc_pct,
                avg_soh,
                s.battery_bank.voltage_v,
                s.battery_bank.current_a,
                s.battery_bank.cell_min_mv.unwrap_or(0),
                s.battery_bank.cell_max_mv.unwrap_or(0),
                min_t,
                if max_t.is_finite() {
                    max_t
                } else {
                    s.battery_bank.max_temp_c
                },
            )
        } else {
            (0, 0.0, 0.0, 0.0, 0.0, 0, 0, 0.0, 0.0)
        };

        let telemetry_valid = cfg.enabled
            && packs_count > 0
            && min_cell_mv > 0
            && max_cell_mv >= min_cell_mv
            && voltage_v > 0.0
            && soc.is_finite();
        let delta_mv = max_cell_mv.saturating_sub(min_cell_mv);

        // Dynamic Charge Current Limit (CCL) & Target Voltage calculation
        let mut ccl = cfg.max_charge_current_a;
        let mut cvl = cfg.target_charge_voltage_v;
        let mut dcl = cfg.max_discharge_current_a;
        let mut charge_blocked_cold = false;
        let mut cell_taper_active = false;
        let mut derate_reason = "Nominal — full CCL/DCL allowed".to_string();

        if min_temp_c < cfg.cold_charge_cutoff_c {
            ccl = 0.0;
            charge_blocked_cold = true;
            derate_reason = format!(
                "COLD LOCKOUT: min pack temp ({min_temp_c:.1}°C < {:.1}°C) -> CCL=0A, heater={}",
                cfg.cold_charge_cutoff_c,
                if self.heater_pad_active { "ON" } else { "OFF" }
            );
        } else if max_cell_mv >= cfg.cell_hard_cutoff_mv {
            ccl = 0.0;
            cvl = (voltage_v).min(cfg.target_charge_voltage_v);
            cell_taper_active = true;
            derate_reason = format!(
                "CELL HVD GUARD: max cell {max_cell_mv}mV ≥ {}mV -> CCL=0A to prevent BMS trip",
                cfg.cell_hard_cutoff_mv
            );
        } else if max_cell_mv >= cfg.cell_taper_start_mv {
            let span = (cfg
                .cell_hard_cutoff_mv
                .saturating_sub(cfg.cell_taper_start_mv))
            .max(1) as f64;
            let excess = (max_cell_mv - cfg.cell_taper_start_mv) as f64;
            let frac: f64 = (1.0_f64 - (excess / span)).clamp(0.05, 1.0);
            ccl = (cfg.max_charge_current_a * frac).round();
            // Gently trim CVL by up to 0.6V during high-cell top balancing
            cvl = ((cfg.target_charge_voltage_v - (1.0 - frac) * 0.6) * 10.0).round() / 10.0;
            cell_taper_active = true;
            derate_reason = format!(
                "CELL TAPER: max cell {max_cell_mv}mV (delta {delta_mv}mV) -> CCL tapered to {ccl:.0}A, CVL {cvl:.1}V"
            );
        } else if delta_mv > 80 {
            // Mild balance protection when pack imbalance exceeds 80mV
            ccl = (cfg.max_charge_current_a * 0.6).round();
            cell_taper_active = true;
            derate_reason = format!(
                "BALANCE GUARD: cell delta {delta_mv}mV > 80mV -> CCL limited to {ccl:.0}A"
            );
        }

        // Low-cell discharge cutoff & taper to prevent sudden LVD blackout
        if min_cell_mv < 2800 {
            dcl = 0.0;
        } else if min_cell_mv < 2950 {
            dcl = (cfg.max_discharge_current_a * 0.25).round();
        }

        if !telemetry_valid {
            ccl = 0.0;
            dcl = 0.0;
            cvl = 0.0;
            derate_reason =
                "No fresh complete battery telemetry (or CAN-BMS disabled) — no limits transmitted"
                    .into();
        }
        let frames = if telemetry_valid {
            encode_pylontech_can_frames(
                cvl,
                ccl,
                dcl,
                46.4, // safe 16S LFP discharge cutoff voltage
                soc,
                soh,
                voltage_v,
                current_a,
                max_temp_c,
                charge_blocked_cold,
                max_cell_mv >= cfg.cell_hard_cutoff_mv,
            )
        } else {
            Vec::new()
        };

        VirtualCanBmsStatus {
            enabled: cfg.enabled,
            interface: cfg.interface.clone(),
            socketcan_present,
            protocol: cfg.protocol,
            aggregated_packs: packs_count,
            charge_voltage_limit_v: (cvl * 10.0).round() / 10.0,
            charge_current_limit_a: (ccl * 10.0).round() / 10.0,
            discharge_current_limit_a: (dcl * 10.0).round() / 10.0,
            pack_soc_pct: (soc * 10.0).round() / 10.0,
            pack_soh_pct: (soh * 10.0).round() / 10.0,
            min_cell_mv,
            max_cell_mv,
            cell_delta_mv: delta_mv,
            min_temp_c: (min_temp_c * 10.0).round() / 10.0,
            max_temp_c: (max_temp_c * 10.0).round() / 10.0,
            charge_blocked_cold,
            cell_taper_active,
            heater_pad_active: self.heater_pad_active,
            derate_reason,
            frames,
        }
    }
}

/// Encodes standard Pylontech / Luxpower LV 500kbps CAN frames (`0x351`, `0x355`, `0x356`, `0x359`, `0x35E`).
#[allow(clippy::too_many_arguments)]
pub fn encode_pylontech_can_frames(
    cvl_v: f64,
    ccl_a: f64,
    dcl_a: f64,
    discharge_cutoff_v: f64,
    soc_pct: f64,
    soh_pct: f64,
    pack_v: f64,
    pack_a: f64,
    temp_c: f64,
    cold_alarm: bool,
    high_cell_alarm: bool,
) -> Vec<CanFrameSummary> {
    let mut out = Vec::with_capacity(5);

    // 0x351: Charge Voltage (0.1V LE), Charge Current (0.1A LE), Discharge Current (0.1A LE), Discharge Cutoff V (0.1V LE)
    let cvl_raw = (cvl_v * 10.0).round().clamp(0.0, 65535.0) as u16;
    let ccl_raw = (ccl_a * 10.0).round().clamp(0.0, 65535.0) as u16;
    let dcl_raw = (dcl_a * 10.0).round().clamp(0.0, 65535.0) as u16;
    let dcv_raw = (discharge_cutoff_v * 10.0).round().clamp(0.0, 65535.0) as u16;
    let b351 = [
        (cvl_raw & 0xFF) as u8,
        (cvl_raw >> 8) as u8,
        (ccl_raw & 0xFF) as u8,
        (ccl_raw >> 8) as u8,
        (dcl_raw & 0xFF) as u8,
        (dcl_raw >> 8) as u8,
        (dcv_raw & 0xFF) as u8,
        (dcv_raw >> 8) as u8,
    ];
    out.push(make_frame("0x351", "CVL / CCL / DCL Limits", b351));

    // 0x355: SOC (1% LE), SOH (1% LE), High-Res SOC (0.01% LE)
    let soc_raw = soc_pct.round().clamp(0.0, 100.0) as u16;
    let soh_raw = soh_pct.round().clamp(0.0, 100.0) as u16;
    let soc_hi = (soc_pct * 100.0).round().clamp(0.0, 10000.0) as u16;
    let b355 = [
        (soc_raw & 0xFF) as u8,
        (soc_raw >> 8) as u8,
        (soh_raw & 0xFF) as u8,
        (soh_raw >> 8) as u8,
        (soc_hi & 0xFF) as u8,
        (soc_hi >> 8) as u8,
        0,
        0,
    ];
    out.push(make_frame("0x355", "SOC / SOH Status", b355));

    // 0x356: Voltage (0.01V LE), Current (0.1A i16 LE), Temp (0.1°C i16 LE)
    let v_raw = (pack_v * 100.0).round().clamp(0.0, 65535.0) as u16;
    let i_raw = (pack_a * 10.0).round().clamp(-32768.0, 32767.0) as i16;
    let t_raw = (temp_c * 10.0).round().clamp(-32768.0, 32767.0) as i16;
    let b356 = [
        (v_raw & 0xFF) as u8,
        (v_raw >> 8) as u8,
        (i_raw as u16 & 0xFF) as u8,
        ((i_raw as u16) >> 8) as u8,
        (t_raw as u16 & 0xFF) as u8,
        ((t_raw as u16) >> 8) as u8,
        0,
        0,
    ];
    out.push(make_frame("0x356", "Pack Voltage / Current / Temp", b356));

    // 0x359: Protection & Alarm Bitflags
    let mut prot0: u8 = 0;
    if high_cell_alarm {
        prot0 |= 0x02; // Cell High Voltage protection bit
    }
    if cold_alarm {
        prot0 |= 0x10; // Low Temperature charge lockout bit
    }
    let b359 = [prot0, 0x00, 0x00, 0x00, 0x01, b'P', b'N', 0x00];
    out.push(make_frame("0x359", "Protection & Alarm Flags", b359));

    // 0x35E: Manufacturer ASCII Name ("OSP-BMS ")
    let b35e = *b"OSP-BMS ";
    out.push(make_frame("0x35E", "Manufacturer ID (OSP-BMS)", b35e));

    out
}

fn make_frame(id: &str, label: &str, bytes: [u8; 8]) -> CanFrameSummary {
    let payload_hex = bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    CanFrameSummary {
        can_id_hex: id.into(),
        label: label.into(),
        payload_hex,
        bytes,
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test setup mutates Default configs
mod tests {
    use super::*;
    use chrono::Utc;
    use opensolar_core::{BatteryBankMetrics, BatteryPackMetrics, SystemMetrics, TotalsMetrics};

    fn make_snap(max_cell_mv: u16, temp_c: f64) -> SiteSnapshot {
        SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "offgrid".into(),
            site_name: "OffGrid".into(),
            totals: TotalsMetrics::default(),
            inverters: vec![],
            battery_bank: BatteryBankMetrics {
                soc_pct: 82.0,
                voltage_v: 53.6,
                current_a: 45.0,
                power_w: 2412.0,
                cell_min_mv: Some(3320),
                cell_max_mv: Some(max_cell_mv),
                cell_delta_mv: Some(max_cell_mv.saturating_sub(3320)),
                max_temp_c: temp_c,
                estimated_runtime_min: Some(400),
                packs: vec![BatteryPackMetrics {
                    id: "b1".into(),
                    name: "Pack 1".into(),
                    profile_id: "ruixu_lithi2_16".into(),
                    online: true,
                    voltage_v: 53.6,
                    current_a: 45.0,
                    soc_pct: 82.0,
                    soh_pct: 99.5,
                    remaining_ah: 257.0,
                    full_ah: 314.0,
                    cycles: 30,
                    mosfet_charge_on: true,
                    mosfet_discharge_on: true,
                    balancing_active: false,
                    temperatures_c: vec![temp_c],
                    cell_voltages_mv: vec![3320, max_cell_mv],
                    cell_min_mv: 3320,
                    cell_max_mv: max_cell_mv,
                    cell_delta_mv: max_cell_mv.saturating_sub(3320),
                    cell_min_index: 1,
                    cell_max_index: 2,
                    alarms: vec![],
                    warnings: vec![],
                }],
                ..BatteryBankMetrics::default()
            },
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        }
    }

    #[test]
    fn can_bms_tapers_high_cell_and_locks_out_cold_charging_with_heater_hysteresis() {
        let mut cfg = VirtualCanBmsConfig::default();
        cfg.enabled = true;
        let mut engine = VirtualCanBmsEngine::default();

        // High cell (3500mV midway between 3450 and 3550) -> CCL tapers to ~50% (100A)
        let tapered = engine.evaluate(&cfg, Some(&make_snap(3500, 22.0)));
        assert!(tapered.cell_taper_active);
        assert_eq!(tapered.charge_current_limit_a, 100.0);
        assert_eq!(tapered.frames.len(), 5);
        assert_eq!(tapered.frames[0].can_id_hex, "0x351");

        // Freezing pack (0.5°C < 2.0°C) -> CCL=0A + heater ON
        let cold = engine.evaluate(&cfg, Some(&make_snap(3330, 0.5)));
        assert!(cold.charge_blocked_cold);
        assert_eq!(cold.charge_current_limit_a, 0.0);
        assert!(cold.heater_pad_active);

        // Warming (5.0°C, between 2°C and 8°C) -> heater stays ON due to hysteresis, charging allowed
        let warming = engine.evaluate(&cfg, Some(&make_snap(3330, 5.0)));
        assert!(!warming.charge_blocked_cold);
        assert!(warming.heater_pad_active);

        // Warmed above 8.0°C -> heater turns OFF
        let warm = engine.evaluate(&cfg, Some(&make_snap(3330, 8.5)));
        assert!(!warm.heater_pad_active);
    }

    #[test]
    fn can_bms_cuts_discharge_to_zero_below_2800mv_and_tapers_below_2950mv() {
        let mut cfg = VirtualCanBmsConfig::default();
        cfg.enabled = true;
        let mut engine = VirtualCanBmsEngine::default();

        // 2700 mV/cell -> hard discharge cutoff DCL = 0A
        let mut low_snap = make_snap(3100, 22.0);
        low_snap.battery_bank.cell_min_mv = Some(2700);
        low_snap.battery_bank.packs[0].cell_min_mv = 2700;
        low_snap.battery_bank.packs[0].cell_voltages_mv = vec![2700, 3100];

        let cutoff = engine.evaluate(&cfg, Some(&low_snap));
        assert_eq!(cutoff.discharge_current_limit_a, 0.0);
        // Verify 0x351 bytes 4..6 (DCL in 0.1A LE) are also 0
        assert_eq!(cutoff.frames[0].bytes[4], 0);
        assert_eq!(cutoff.frames[0].bytes[5], 0);

        // 2900 mV/cell -> 25% discharge taper
        let mut taper_snap = make_snap(3100, 22.0);
        taper_snap.battery_bank.cell_min_mv = Some(2900);
        taper_snap.battery_bank.packs[0].cell_min_mv = 2900;
        taper_snap.battery_bank.packs[0].cell_voltages_mv = vec![2900, 3100];

        let tapered = engine.evaluate(&cfg, Some(&taper_snap));
        assert_eq!(
            tapered.discharge_current_limit_a,
            (cfg.max_discharge_current_a * 0.25).round()
        );
    }
}
