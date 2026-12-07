use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Full point-in-time snapshot of a solar site (1-2s live cadence).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteSnapshot {
    pub site_id: String,
    pub site_name: String,
    pub timestamp: DateTime<Utc>,
    pub totals: TotalsMetrics,
    pub inverters: Vec<InverterMetrics>,
    pub battery_bank: BatteryBankMetrics,
    pub system: SystemMetrics,
    pub active_tou_tier: Option<String>,
    pub active_tou_rate_usd: Option<f64>,
}

/// Site-wide aggregated power & energy totals.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TotalsMetrics {
    pub pv_power_w: f64,
    /// Positive = importing from utility grid, Negative = exporting to grid.
    pub grid_power_w: f64,
    pub load_power_w: f64,
    /// Positive = charging battery, Negative = discharging battery.
    pub battery_power_w: f64,
    pub battery_soc_pct: f64,
    pub battery_voltage_v: f64,
    pub battery_current_a: f64,
    pub battery_temp_c: f64,
    pub generator_power_w: f64,
    pub smart_load_power_w: f64,
    // Today's integrated energy (kWh)
    pub pv_energy_today_kwh: f64,
    pub grid_import_today_kwh: f64,
    pub grid_export_today_kwh: f64,
    pub load_energy_today_kwh: f64,
    pub battery_charge_today_kwh: f64,
    pub battery_discharge_today_kwh: f64,
    pub generator_energy_today_kwh: f64,
    pub estimated_savings_today_usd: f64,
}

/// Single MPPT string telemetry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MpptReading {
    pub index: u8,
    pub power_w: f64,
    pub voltage_v: f64,
    pub current_a: f64,
}

/// Per-inverter canonical telemetry (first-class US 120/240V split-phase + 3-phase capable).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InverterMetrics {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub model: String,
    pub serial: Option<String>,
    pub online: bool,
    pub transport_mode: String,
    pub device_mode: String,
    pub poll_latency_ms: u64,
    pub last_error: Option<String>,

    // PV MPPT inputs (2 for EG4 12000XP, 4 for RUiXU RX-12K)
    pub pv_total_power_w: f64,
    pub mppts: Vec<MpptReading>,

    // Split-phase (L1/L2) & optional 3-phase (L3) Grid AC
    pub grid_power_w: f64,
    pub grid_power_l1_w: f64,
    pub grid_power_l2_w: f64,
    pub grid_voltage_l1_v: f64,
    pub grid_voltage_l2_v: f64,
    pub grid_voltage_l1_l2_v: f64,
    pub grid_frequency_hz: f64,
    pub grid_present: bool,

    // Split-phase (L1/L2) Load AC
    pub load_power_w: f64,
    pub load_power_l1_w: f64,
    pub load_power_l2_w: f64,
    pub load_voltage_l1_v: f64,
    pub load_voltage_l2_v: f64,
    pub load_frequency_hz: f64,
    pub load_percentage: f64,

    // Generator & Smart Load (Auxiliary)
    pub gen_power_w: f64,
    pub gen_voltage_v: f64,
    pub gen_frequency_hz: f64,
    pub smart_load_power_w: f64,

    // Closed-loop battery readings reported by inverter
    pub battery_power_w: f64,
    pub battery_voltage_v: f64,
    pub battery_current_a: f64,
    pub battery_soc_pct: f64,
    pub battery_temp_c: f64,

    // Internal inverter health
    pub inverter_temp_c: f64,
    pub mppt_temp_c: f64,
    pub dc_bus_voltage_v: f64,
    pub fault_codes: Vec<String>,
    pub warning_codes: Vec<String>,
}

impl Default for InverterMetrics {
    fn default() -> Self {
        Self {
            id: "inverter_1".into(),
            name: "Inverter 1".into(),
            profile_id: "unknown".into(),
            model: "Unknown".into(),
            serial: None,
            online: false,
            transport_mode: "modbus_tcp".into(),
            device_mode: "Offline".into(),
            poll_latency_ms: 0,
            last_error: None,
            pv_total_power_w: 0.0,
            mppts: Vec::new(),
            grid_power_w: 0.0,
            grid_power_l1_w: 0.0,
            grid_power_l2_w: 0.0,
            grid_voltage_l1_v: 0.0,
            grid_voltage_l2_v: 0.0,
            grid_voltage_l1_l2_v: 0.0,
            grid_frequency_hz: 60.0,
            grid_present: false,
            load_power_w: 0.0,
            load_power_l1_w: 0.0,
            load_power_l2_w: 0.0,
            load_voltage_l1_v: 0.0,
            load_voltage_l2_v: 0.0,
            load_frequency_hz: 60.0,
            load_percentage: 0.0,
            gen_power_w: 0.0,
            gen_voltage_v: 0.0,
            gen_frequency_hz: 0.0,
            smart_load_power_w: 0.0,
            battery_power_w: 0.0,
            battery_voltage_v: 0.0,
            battery_current_a: 0.0,
            battery_soc_pct: 0.0,
            battery_temp_c: 25.0,
            inverter_temp_c: 30.0,
            mppt_temp_c: 30.0,
            dc_bus_voltage_v: 0.0,
            fault_codes: Vec::new(),
            warning_codes: Vec::new(),
        }
    }
}

/// Aggregated battery bank (fused from inverter closed-loop + optional direct BMS).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatteryBankMetrics {
    pub source: String, // "direct_bms", "inverter_closed_loop", or "hybrid"
    pub soc_pct: f64,
    pub soh_pct: f64,
    pub voltage_v: f64,
    pub current_a: f64,
    pub power_w: f64,
    pub remaining_kwh: f64,
    pub full_capacity_kwh: f64,
    pub cell_min_mv: Option<u16>,
    pub cell_max_mv: Option<u16>,
    pub cell_delta_mv: Option<u16>,
    pub max_temp_c: f64,
    pub estimated_runtime_min: Option<u32>,
    pub packs: Vec<BatteryPackMetrics>,
}

/// Individual battery pack telemetry from direct RS485/CAN BMS (e.g. RUiXU Lithi2-16, EG4 LL-S, JK).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatteryPackMetrics {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub online: bool,
    pub soc_pct: f64,
    pub soh_pct: f64,
    pub voltage_v: f64,
    pub current_a: f64,
    pub remaining_ah: f64,
    pub full_ah: f64,
    pub cycles: u32,
    pub cell_voltages_mv: Vec<u16>,
    pub cell_min_mv: u16,
    pub cell_max_mv: u16,
    pub cell_delta_mv: u16,
    pub cell_min_index: u8,
    pub cell_max_index: u8,
    pub temperatures_c: Vec<f64>,
    pub mosfet_charge_on: bool,
    pub mosfet_discharge_on: bool,
    pub balancing_active: bool,
    pub alarms: Vec<String>,
    pub warnings: Vec<String>,
}

/// Raspberry Pi edge appliance health & SD-card wear telemetry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SystemMetrics {
    pub hostname: String,
    pub arch: String,
    pub version: String,
    pub cpu_temp_c: Option<f64>,
    pub load_avg_1m: f64,
    /// Overall CPU utilisation %, sampled from /proc/stat as the delta
    /// since the previous sample. `None` on the first sample (no delta
    /// yet) and on hosts where /proc/stat is unavailable; load average
    /// is not usage %, so this is the number the footer wants.
    #[serde(default)]
    pub cpu_usage_pct: Option<f64>,
    pub ram_used_mb: f64,
    pub ram_total_mb: f64,
    pub disk_used_pct: f64,
    pub sd_writes_mb_total: f64,
    pub uptime_seconds: u64,
    pub mqtt_connected: bool,
    pub remote_mode: String,
    pub remote_connected: bool,
    #[serde(default)]
    pub tunnel_rtt_ms: Option<u64>,
}

impl SiteSnapshot {
    /// Flatten snapshot into canonical MQTT / REST / WebSocket topic -> value map.
    pub fn to_topic_map(&self) -> BTreeMap<String, serde_json::Value> {
        let mut m = BTreeMap::new();
        let t = &self.totals;
        m.insert("total/pv_power".into(), json_f64(t.pv_power_w, 1));
        m.insert("total/grid_power".into(), json_f64(t.grid_power_w, 1));
        m.insert("total/load_power".into(), json_f64(t.load_power_w, 1));
        m.insert("total/battery_power".into(), json_f64(t.battery_power_w, 1));
        m.insert(
            "total/battery_state_of_charge".into(),
            json_f64(t.battery_soc_pct, 1),
        );
        m.insert(
            "total/battery_voltage".into(),
            json_f64(t.battery_voltage_v, 2),
        );
        m.insert(
            "total/battery_current".into(),
            json_f64(t.battery_current_a, 2),
        );
        m.insert(
            "total/battery_temperature".into(),
            json_f64(t.battery_temp_c, 1),
        );
        m.insert(
            "total/generator_power".into(),
            json_f64(t.generator_power_w, 1),
        );
        m.insert(
            "total/smart_load_power".into(),
            json_f64(t.smart_load_power_w, 1),
        );
        m.insert(
            "total/pv_energy_today".into(),
            json_f64(t.pv_energy_today_kwh, 3),
        );
        m.insert(
            "total/grid_import_today".into(),
            json_f64(t.grid_import_today_kwh, 3),
        );
        m.insert(
            "total/grid_export_today".into(),
            json_f64(t.grid_export_today_kwh, 3),
        );
        m.insert(
            "total/load_energy_today".into(),
            json_f64(t.load_energy_today_kwh, 3),
        );
        m.insert(
            "total/battery_charge_today".into(),
            json_f64(t.battery_charge_today_kwh, 3),
        );
        m.insert(
            "total/battery_discharge_today".into(),
            json_f64(t.battery_discharge_today_kwh, 3),
        );

        for inv in &self.inverters {
            let p = &inv.id;
            m.insert(format!("{p}/online"), serde_json::Value::Bool(inv.online));
            m.insert(
                format!("{p}/device_mode"),
                serde_json::Value::String(inv.device_mode.clone()),
            );
            m.insert(format!("{p}/pv_power"), json_f64(inv.pv_total_power_w, 1));
            for mppt in &inv.mppts {
                m.insert(
                    format!("{p}/pv_power_{}", mppt.index),
                    json_f64(mppt.power_w, 1),
                );
                m.insert(
                    format!("{p}/pv_voltage_{}", mppt.index),
                    json_f64(mppt.voltage_v, 1),
                );
                m.insert(
                    format!("{p}/pv_current_{}", mppt.index),
                    json_f64(mppt.current_a, 2),
                );
            }
            m.insert(format!("{p}/grid_power"), json_f64(inv.grid_power_w, 1));
            m.insert(
                format!("{p}/grid_power_l1"),
                json_f64(inv.grid_power_l1_w, 1),
            );
            m.insert(
                format!("{p}/grid_power_l2"),
                json_f64(inv.grid_power_l2_w, 1),
            );
            m.insert(
                format!("{p}/grid_voltage_l1"),
                json_f64(inv.grid_voltage_l1_v, 1),
            );
            m.insert(
                format!("{p}/grid_voltage_l2"),
                json_f64(inv.grid_voltage_l2_v, 1),
            );
            m.insert(
                format!("{p}/grid_frequency"),
                json_f64(inv.grid_frequency_hz, 2),
            );
            m.insert(format!("{p}/load_power"), json_f64(inv.load_power_w, 1));
            m.insert(
                format!("{p}/load_power_l1"),
                json_f64(inv.load_power_l1_w, 1),
            );
            m.insert(
                format!("{p}/load_power_l2"),
                json_f64(inv.load_power_l2_w, 1),
            );
            m.insert(
                format!("{p}/load_percentage"),
                json_f64(inv.load_percentage, 1),
            );
            m.insert(
                format!("{p}/inverter_temperature"),
                json_f64(inv.inverter_temp_c, 1),
            );
        }

        for pack in &self.battery_bank.packs {
            let p = &pack.id;
            m.insert(format!("{p}/soc"), json_f64(pack.soc_pct, 1));
            m.insert(format!("{p}/voltage"), json_f64(pack.voltage_v, 2));
            m.insert(format!("{p}/current"), json_f64(pack.current_a, 2));
            m.insert(
                format!("{p}/cell_min_mv"),
                serde_json::json!(pack.cell_min_mv),
            );
            m.insert(
                format!("{p}/cell_max_mv"),
                serde_json::json!(pack.cell_max_mv),
            );
            m.insert(
                format!("{p}/cell_delta_mv"),
                serde_json::json!(pack.cell_delta_mv),
            );
            m.insert(format!("{p}/cycles"), serde_json::json!(pack.cycles));
        }

        if let Some(temp) = self.system.cpu_temp_c {
            m.insert("system/cpu_temperature".into(), json_f64(temp, 1));
        }
        m.insert(
            "system/ram_used_mb".into(),
            json_f64(self.system.ram_used_mb, 1),
        );
        m.insert(
            "system/uptime_seconds".into(),
            serde_json::json!(self.system.uptime_seconds),
        );
        m
    }
}

fn json_f64(val: f64, decimals: u32) -> serde_json::Value {
    let factor = 10_f64.powi(decimals as i32);
    let rounded = (val * factor).round() / factor;
    serde_json::json!(rounded)
}

/// Simple wildcard glob matcher for topic filtering (e.g. `battery*`, `total/*`).
pub fn topic_matches(pattern: &str, topic: &str) -> bool {
    if pattern == "*" || pattern.is_empty() {
        return true;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == topic;
    }
    let mut rest = topic;
    for (idx, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if idx == 0 {
            if !rest.starts_with(part) {
                return false;
            }
            rest = &rest[part.len()..];
        } else if idx == parts.len() - 1 {
            if !rest.ends_with(part) {
                return false;
            }
            rest = "";
        } else if let Some(pos) = rest.find(part) {
            rest = &rest[pos + part.len()..];
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_topic_matching_works() {
        assert!(topic_matches("*", "total/pv_power"));
        assert!(topic_matches("total/*", "total/pv_power"));
        assert!(topic_matches("*battery*", "total/battery_state_of_charge"));
        assert!(!topic_matches("inverter_2/*", "inverter_1/pv_power"));
        assert!(topic_matches("battery_1/cell_*", "battery_1/cell_delta_mv"));
    }
}
