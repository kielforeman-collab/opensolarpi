use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Staleness threshold for live telemetry: a snapshot older than this is
/// stale and must be served as unknown, never as the last good value.
///
/// Grounded in the GUI convention, not invented: the native layout
/// renderer treats a snapshot older than 5 s as stale
/// (`pi-native-egui/src/layout_render.rs` schema §5.1, "at most 5 s old";
/// `pi-native-egui/src/main.rs` `elapsed() <= Duration::from_secs(5)`).
/// It also matches the daemon's own cadence:
/// the default poll interval is 2 s (`AppConfig::default`
/// `poll_interval_ms: 2000`), so 5 s is ~2 missed polls plus margin, and
/// the off-grid supervisor and automation loops both tick every 5 s, so a
/// dead poller is caught within one tick.
pub const TELEMETRY_STALE_AFTER: Duration = Duration::from_secs(5);

/// Full point-in-time snapshot of a solar site (1-2s live cadence).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteSnapshot {
    pub site_id: String,
    pub site_name: String,
    pub timestamp: DateTime<Utc>,
    /// Daemon-assessed staleness at serve time (see [`SiteSnapshot::serve_view`]).
    /// `true` when the snapshot is older than [`TELEMETRY_STALE_AFTER`];
    /// stale snapshots are served with every live reading replaced by
    /// unknown, never the last good value. `#[serde(default)]` so payloads
    /// from older daemons (and stored snapshots) still parse.
    #[serde(default)]
    pub stale: bool,
    /// Age of the snapshot in seconds at serve time (`0.0` on a freshly
    /// polled snapshot). Lets a client show "updated Xs ago" without
    /// trusting its own clock against the daemon's.
    #[serde(default)]
    pub age_seconds: f64,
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
    pub grid_present: Option<bool>,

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
    pub environment_temp_c: Option<f64>,
    pub dc_transformer_temp_c: Option<f64>,
    pub fault_code: Option<u32>,
    pub overall_state: Option<u32>,
    pub grid_connected: Option<bool>,
    pub battery_charge_limit_a: Option<f64>,
    pub battery_discharge_limit_a: Option<f64>,
    pub daily_pv_kwh: Option<f64>,
    pub daily_load_kwh: Option<f64>,
    pub daily_grid_import_kwh: Option<f64>,
    pub daily_grid_export_kwh: Option<f64>,
    pub daily_battery_charge_kwh: Option<f64>,
    pub daily_battery_discharge_kwh: Option<f64>,
    pub total_pv_kwh: Option<f64>,
    pub total_load_kwh: Option<f64>,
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
            grid_present: None,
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
            environment_temp_c: None,
            dc_transformer_temp_c: None,
            fault_code: None,
            overall_state: None,
            grid_connected: None,
            battery_charge_limit_a: None,
            battery_discharge_limit_a: None,
            daily_pv_kwh: None,
            daily_load_kwh: None,
            daily_grid_import_kwh: None,
            daily_grid_export_kwh: None,
            daily_battery_charge_kwh: None,
            daily_battery_discharge_kwh: None,
            total_pv_kwh: None,
            total_load_kwh: None,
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
    /// Age of this snapshot at `now` (saturating; a timestamp in the
    /// future counts as 0, so clock skew can never fake freshness).
    pub fn age_at(&self, now: DateTime<Utc>) -> Duration {
        let ms = (now - self.timestamp).num_milliseconds().max(0);
        Duration::from_millis(ms as u64)
    }

    /// True when this snapshot is older than [`TELEMETRY_STALE_AFTER`] at `now`.
    pub fn is_stale_at(&self, now: DateTime<Utc>) -> bool {
        self.age_at(now) > TELEMETRY_STALE_AFTER
    }

    /// True when this snapshot is stale right now.
    pub fn is_stale(&self) -> bool {
        self.is_stale_at(Utc::now())
    }

    /// Serving projection: annotates the snapshot with its staleness
    /// (`stale`, `age_seconds`) and, when stale, replaces every live
    /// reading with unknown — zeroed numerics, devices offline, empty
    /// code lists — so a consumer can never mistake the last good value
    /// for a live one. Identity fields (`site_id`, `site_name`,
    /// `timestamp` = last successful poll) are kept so the reader can
    /// tell how old the data is, as are the daemon-local connection
    /// flags in `system` (they describe the daemon itself, not polled
    /// device telemetry, and the `stale` flag covers them).
    ///
    /// This is applied only at serve time (REST / WebSocket). The poller
    /// keeps writing fresh snapshots and they are persisted as polled;
    /// a stale view is never stored or re-broadcast as a poll result.
    pub fn serve_view(mut self, now: DateTime<Utc>) -> Self {
        let age = self.age_at(now);
        self.age_seconds = age.as_secs_f64();
        self.stale = age > TELEMETRY_STALE_AFTER;
        if self.stale {
            self.totals = TotalsMetrics::default();
            self.inverters = self.inverters.iter().map(unknown_inverter).collect();
            self.battery_bank = BatteryBankMetrics {
                source: self.battery_bank.source.clone(),
                packs: self
                    .battery_bank
                    .packs
                    .iter()
                    .map(unknown_battery_pack)
                    .collect(),
                ..BatteryBankMetrics::default()
            };
            self.system.cpu_temp_c = None;
            self.system.load_avg_1m = 0.0;
            self.system.cpu_usage_pct = None;
            self.system.ram_used_mb = 0.0;
            self.system.ram_total_mb = 0.0;
            self.system.disk_used_pct = 0.0;
            self.system.sd_writes_mb_total = 0.0;
            self.system.uptime_seconds = 0;
            self.system.tunnel_rtt_ms = None;
        }
        self
    }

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

/// Unknown (stale) projection of one inverter: identity and the last
/// poll error are kept for diagnosis, every live reading is zeroed and
/// the device is marked offline. Deliberately NOT built on
/// `InverterMetrics::default()`: its defaults carry plausible-looking
/// values (60 Hz grid frequency, 25 °C battery, 30 °C heatsink) that
/// must never be served as "unknown".
fn unknown_inverter(inv: &InverterMetrics) -> InverterMetrics {
    InverterMetrics {
        id: inv.id.clone(),
        name: inv.name.clone(),
        profile_id: inv.profile_id.clone(),
        model: inv.model.clone(),
        serial: inv.serial.clone(),
        online: false,
        transport_mode: inv.transport_mode.clone(),
        device_mode: "Unknown".into(),
        poll_latency_ms: 0,
        last_error: inv.last_error.clone(),
        pv_total_power_w: 0.0,
        mppts: Vec::new(),
        grid_power_w: 0.0,
        grid_power_l1_w: 0.0,
        grid_power_l2_w: 0.0,
        grid_voltage_l1_v: 0.0,
        grid_voltage_l2_v: 0.0,
        grid_voltage_l1_l2_v: 0.0,
        grid_frequency_hz: 0.0,
        grid_present: None,
        load_power_w: 0.0,
        load_power_l1_w: 0.0,
        load_power_l2_w: 0.0,
        load_voltage_l1_v: 0.0,
        load_voltage_l2_v: 0.0,
        load_frequency_hz: 0.0,
        load_percentage: 0.0,
        gen_power_w: 0.0,
        gen_voltage_v: 0.0,
        gen_frequency_hz: 0.0,
        smart_load_power_w: 0.0,
        battery_power_w: 0.0,
        battery_voltage_v: 0.0,
        battery_current_a: 0.0,
        battery_soc_pct: 0.0,
        battery_temp_c: 0.0,
        inverter_temp_c: 0.0,
        mppt_temp_c: 0.0,
        dc_bus_voltage_v: 0.0,
        environment_temp_c: None,
        dc_transformer_temp_c: None,
        fault_code: None,
        overall_state: None,
        grid_connected: None,
        battery_charge_limit_a: None,
        battery_discharge_limit_a: None,
        daily_pv_kwh: None,
        daily_load_kwh: None,
        daily_grid_import_kwh: None,
        daily_grid_export_kwh: None,
        daily_battery_charge_kwh: None,
        daily_battery_discharge_kwh: None,
        total_pv_kwh: None,
        total_load_kwh: None,
        fault_codes: Vec::new(),
        warning_codes: Vec::new(),
    }
}

/// Unknown (stale) projection of one battery pack: identity kept, every
/// live reading zeroed, pack marked offline.
fn unknown_battery_pack(pack: &BatteryPackMetrics) -> BatteryPackMetrics {
    BatteryPackMetrics {
        id: pack.id.clone(),
        name: pack.name.clone(),
        profile_id: pack.profile_id.clone(),
        online: false,
        soc_pct: 0.0,
        soh_pct: 0.0,
        voltage_v: 0.0,
        current_a: 0.0,
        remaining_ah: 0.0,
        full_ah: 0.0,
        cycles: 0,
        cell_voltages_mv: Vec::new(),
        cell_min_mv: 0,
        cell_max_mv: 0,
        cell_delta_mv: 0,
        cell_min_index: 0,
        cell_max_index: 0,
        temperatures_c: Vec::new(),
        mosfet_charge_on: false,
        mosfet_discharge_on: false,
        balancing_active: false,
        alarms: Vec::new(),
        warnings: Vec::new(),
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
    use chrono::Duration as ChronoDuration;

    fn live_snap(ts: DateTime<Utc>) -> SiteSnapshot {
        SiteSnapshot {
            site_id: "cabin".into(),
            site_name: "Off-Grid Cabin".into(),
            timestamp: ts,
            stale: false,
            age_seconds: 0.0,
            totals: TotalsMetrics {
                pv_power_w: 2400.0,
                load_power_w: 1100.0,
                battery_soc_pct: 64.0,
                battery_voltage_v: 52.8,
                generator_power_w: 0.0,
                ..TotalsMetrics::default()
            },
            inverters: vec![InverterMetrics {
                id: "inverter_1".into(),
                name: "RUiXU RX-12K".into(),
                online: true,
                device_mode: "Online".into(),
                pv_total_power_w: 2400.0,
                grid_frequency_hz: 60.0,
                battery_soc_pct: 64.0,
                battery_temp_c: 25.0,
                inverter_temp_c: 42.0,
                ..InverterMetrics::default()
            }],
            battery_bank: BatteryBankMetrics {
                source: "inverter_closed_loop".into(),
                soc_pct: 64.0,
                voltage_v: 52.8,
                max_temp_c: 25.0,
                ..BatteryBankMetrics::default()
            },
            system: SystemMetrics {
                load_avg_1m: 0.42,
                cpu_usage_pct: Some(12.5),
                ram_used_mb: 512.0,
                ram_total_mb: 4096.0,
                uptime_seconds: 3600,
                ..SystemMetrics::default()
            },
            active_tou_tier: None,
            active_tou_rate_usd: None,
        }
    }

    #[test]
    fn glob_topic_matching_works() {
        assert!(topic_matches("*", "total/pv_power"));
        assert!(topic_matches("total/*", "total/pv_power"));
        assert!(topic_matches("*battery*", "total/battery_state_of_charge"));
        assert!(!topic_matches("inverter_2/*", "inverter_1/pv_power"));
        assert!(topic_matches("battery_1/cell_*", "battery_1/cell_delta_mv"));
    }

    #[test]
    fn fresh_snapshot_served_normally_with_age() {
        let now = Utc::now();
        let snap = live_snap(now - ChronoDuration::seconds(2));
        assert!(!snap.is_stale_at(now));
        let served = snap.serve_view(now);
        assert!(!served.stale);
        assert!((served.age_seconds - 2.0).abs() < 0.01);
        assert_eq!(served.totals.pv_power_w, 2400.0);
        assert_eq!(served.totals.battery_soc_pct, 64.0);
        assert!(served.inverters[0].online);
        assert_eq!(served.inverters[0].pv_total_power_w, 2400.0);
        assert_eq!(served.system.uptime_seconds, 3600);
    }

    #[test]
    fn stale_snapshot_served_as_unknown_never_last_good_value() {
        let now = Utc::now();
        // Poller died 30 s ago with healthy-looking numbers.
        let snap = live_snap(now - ChronoDuration::seconds(30));
        assert!(snap.is_stale_at(now));
        let served = snap.clone().serve_view(now);
        assert!(served.stale);
        assert!(served.age_seconds >= 30.0);
        // Identity + last-poll time survive so the reader knows how old it is.
        assert_eq!(served.site_id, "cabin");
        assert_eq!(served.timestamp, snap.timestamp);
        // Every live reading is unknown, never the last good value.
        assert_eq!(served.totals.pv_power_w, 0.0);
        assert_eq!(served.totals.load_power_w, 0.0);
        assert_eq!(served.totals.battery_soc_pct, 0.0);
        assert_eq!(served.totals.battery_voltage_v, 0.0);
        assert_eq!(served.totals.pv_energy_today_kwh, 0.0);
        assert!(!served.inverters[0].online);
        assert_eq!(served.inverters[0].device_mode, "Unknown");
        assert_eq!(served.inverters[0].pv_total_power_w, 0.0);
        assert_eq!(served.inverters[0].grid_frequency_hz, 0.0);
        assert!(served.inverters[0].mppts.is_empty());
        assert_eq!(served.battery_bank.soc_pct, 0.0);
        assert_eq!(served.battery_bank.voltage_v, 0.0);
        assert_eq!(served.battery_bank.max_temp_c, 0.0);
        assert_eq!(served.system.load_avg_1m, 0.0);
        assert_eq!(served.system.cpu_usage_pct, None);
        assert_eq!(served.system.uptime_seconds, 0);
    }

    #[test]
    fn staleness_boundary_matches_gui_convention() {
        let now = Utc::now();
        // "At most 5 s old" is fresh (GUI schema §5.1); older than 5 s is stale.
        assert!(!live_snap(now - ChronoDuration::seconds(5)).is_stale_at(now));
        assert!(live_snap(now - ChronoDuration::seconds(6)).is_stale_at(now));
        // A timestamp in the future (clock skew) never reads as stale.
        assert!(!live_snap(now + ChronoDuration::seconds(60)).is_stale_at(now));
        assert_eq!(
            live_snap(now + ChronoDuration::seconds(60)).age_at(now),
            Duration::from_secs(0)
        );
    }

    #[test]
    fn stale_view_never_uses_plausible_defaults() {
        // Guard against regressing to InverterMetrics::default(), whose
        // 60 Hz / 25 °C / 30 °C defaults look like real readings.
        let now = Utc::now();
        let served = live_snap(now - ChronoDuration::seconds(30)).serve_view(now);
        let inv = &served.inverters[0];
        assert_eq!(inv.grid_frequency_hz, 0.0);
        assert_eq!(inv.battery_temp_c, 0.0);
        assert_eq!(inv.inverter_temp_c, 0.0);
        assert_eq!(inv.mppt_temp_c, 0.0);
    }
}
