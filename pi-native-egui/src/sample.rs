//! Split out of `main.rs` — moved verbatim.

use crate::api::Api;
use chrono::Local;
use serde_json::Value;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// One battery pack (RX-LFP48100 battery module) as the BMS reports it.
/// The power-flow view draws one rack pod per pack; with no per-pack
/// data the bank-level values stand in.
#[derive(Clone, Default)]
pub struct Pack {
    pub voltage_v: f64,
    pub soc_pct: f64,
    pub current_a: f64,
    pub soh_pct: f64,
    pub online: bool,
    pub alarms: bool,
}

#[derive(Clone, Default)]
pub struct Sample {
    pub pv_w: f64,
    pub load_w: f64,
    pub batt_w: f64,
    pub grid_w: f64,
    pub soc: f64,
    pub batt_v: f64,
    pub pv_today_kwh: Option<f64>,
    pub load_today_kwh: Option<f64>,
    pub strings: Vec<(String, f64, f64)>, // (label, power_w, voltage_v)
    pub inv_name: String,
    pub mode: String,
    pub dc_bus_v: Option<f64>,
    pub inv_temp_c: Option<f64>,
    pub load_pct: f64,
    pub batt_remaining_kwh: Option<f64>,
    pub batt_full_kwh: Option<f64>,
    pub batt_packs: usize,
    pub grid_present: Option<bool>,
    pub fault: bool,
    pub live: bool,
    pub site_name: String,
    pub generator_w: f64,
    pub packs: Vec<Pack>,
    pub inv_online: bool,
    pub grid_l1_w: f64,
    pub grid_l2_w: f64,
    pub load_l1_w: f64,
    pub load_l2_w: f64,
    pub grid_freq_hz: f64,
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn fmt_w(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.2} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// Parse a live snapshot (`/api/v1/metrics`) into a Sample.
/// Same field mapping as the Slint app (`pi-native/src/main.rs`).
pub(crate) fn sample_from_snapshot(snap: &Value) -> Option<Sample> {
    let t = snap.get("totals")?;
    let f = |k: &str| t.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let inv = snap
        .get("inverters")
        .and_then(|v| v.as_array())
        .and_then(|invs| {
            invs.iter()
                .find(|i| {
                    i.get("model")
                        .and_then(|m| m.as_str())
                        .map(|m| m.contains("RX-12K"))
                        .unwrap_or(false)
                })
                .or_else(|| invs.first())
        });
    let strings: Vec<(String, f64, f64)> = inv
        .and_then(|i| i.get("mppts"))
        .and_then(|v| v.as_array())
        .map(|mppts| {
            mppts
                .iter()
                .enumerate()
                .map(|(idx, m)| {
                    (
                        format!("STR-0{}", idx + 1),
                        m.get("power_w").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        m.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let bank = snap.get("battery_bank");
    // Per-pack data (battery_bank.packs) — one pod per pack on the
    // power-flow view; the count comes from the BMS, never hardcoded.
    let packs: Vec<Pack> = bank
        .and_then(|b| b.get("packs"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|p| Pack {
                    voltage_v: p.get("voltage_v").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    soc_pct: p.get("soc_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    current_a: p.get("current_a").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    soh_pct: p.get("soh_pct").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    online: p.get("online").and_then(|v| v.as_bool()).unwrap_or(true),
                    alarms: p
                        .get("alarms")
                        .and_then(|v| v.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Sample {
        pv_w: f("pv_power_w"),
        load_w: f("load_power_w"),
        batt_w: f("battery_power_w"),
        grid_w: f("grid_power_w"),
        soc: f("battery_soc_pct"),
        batt_v: f("battery_voltage_v"),
        pv_today_kwh: t.get("pv_energy_today_kwh").and_then(|v| v.as_f64()),
        load_today_kwh: t.get("load_energy_today_kwh").and_then(|v| v.as_f64()),
        strings,
        inv_name: inv
            .and_then(|i| i.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or("RX-12K")
            .to_string(),
        mode: inv
            .and_then(|i| i.get("device_mode"))
            .and_then(|v| v.as_str())
            .unwrap_or("—")
            .to_string(),
        dc_bus_v: inv
            .and_then(|i| i.get("dc_bus_voltage_v"))
            .and_then(|v| v.as_f64()),
        inv_temp_c: inv
            .and_then(|i| i.get("inverter_temp_c"))
            .and_then(|v| v.as_f64()),
        load_pct: inv
            .and_then(|i| i.get("load_percentage"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        batt_remaining_kwh: bank
            .and_then(|b| b.get("remaining_kwh"))
            .and_then(|v| v.as_f64()),
        batt_full_kwh: bank
            .and_then(|b| b.get("full_capacity_kwh"))
            .and_then(|v| v.as_f64()),
        batt_packs: bank
            .and_then(|b| b.get("packs"))
            .and_then(|v| v.as_array())
            .map(|p| p.len())
            .unwrap_or(0),
        grid_present: inv
            .and_then(|i| i.get("grid_present"))
            .and_then(|v| v.as_bool()),
        fault: inv
            .and_then(|i| i.get("fault_codes"))
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false),
        // Phase 4 #24: `live` was hardcoded `true` for any parsed
        // snapshot — a dead poller's frozen frame read as "● Live".
        // The daemon now marks staleness explicitly; honour it. No flag
        // (older daemon) keeps the previous behaviour.
        live: snap
            .get("stale")
            .and_then(|v| v.as_bool())
            .map(|stale| !stale)
            .unwrap_or(true),
        site_name: snap
            .get("site_name")
            .and_then(|v| v.as_str())
            .unwrap_or("Home Solar")
            .to_string(),
        generator_w: f("generator_power_w"),
        packs,
        inv_online: inv
            .and_then(|i| i.get("online"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        grid_l1_w: inv
            .and_then(|i| i.get("grid_power_l1_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        grid_l2_w: inv
            .and_then(|i| i.get("grid_power_l2_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        load_l1_w: inv
            .and_then(|i| i.get("load_power_l1_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        load_l2_w: inv
            .and_then(|i| i.get("load_power_l2_w"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        grid_freq_hz: inv
            .and_then(|i| i.get("grid_frequency_hz"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
    })
}

pub(crate) fn fetch_sample(api: &Api) -> Option<(Sample, Value)> {
    let snap = api.metrics()?;
    let s = sample_from_snapshot(&snap)?;
    Some((s, snap))
}

pub(crate) fn clock() -> String {
    Local::now().format("%I:%M %p").to_string()
}

/// 24-hour clock with seconds, for layout status-strip clocks.
pub(crate) fn clock_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}
