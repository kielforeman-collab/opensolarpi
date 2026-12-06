//! OpenSolarPi native Pi kiosk (Slint prototype).
//!
//! Thin display client ONLY: it polls the edge daemon's HTTP API
//! (the public, unauthenticated `/api/v1/metrics` live snapshot, with
//! `/api/v1/history` + `/api/v1/totals` as fallback — all read-only
//! endpoints) and renders a Warp Core power-flow screen plus an Energy
//! view with 24h history graphs (PV, consumption, battery SOC). It never
//! reimplements Modbus, drivers, or storage, and it never issues a write:
//! there is no auth token in this process and no write call anywhere.
//! Writes stay in the web UI behind admin auth + `read_only_mode: true`.

slint::include_modules!();

mod api;
mod settings;
mod sound;

use chrono::{Local, Timelike};
use slint::Color;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
struct Theme {
    bg: (u8, u8, u8),
    surface: (u8, u8, u8),
    border: (u8, u8, u8),
    text: (u8, u8, u8),
    muted: (u8, u8, u8),
    solar: (u8, u8, u8),
    battery: (u8, u8, u8),
    load: (u8, u8, u8),
    grid: (u8, u8, u8),
}

fn rgb(t: (u8, u8, u8)) -> Color {
    Color::from_rgb_u8(t.0, t.1, t.2)
}

/// Theme palettes copied from the web theme plugins
/// (`web/src/lib/themes/*.ts`) so the native app and the web UI agree.
/// "victron" is this app's default: an original dark palette in the
/// Victron GX spirit (near-black blue-grey, white numbers), not Victron
/// branding or assets.
fn theme(id: &str) -> Theme {
    match id {
        // LCARS — web/src/lib/themes/lcars.ts
        "lcars" => Theme {
            bg: (0x00, 0x00, 0x00),
            surface: (0x00, 0x00, 0x00),
            border: (0xff, 0x99, 0x00),
            text: (0xff, 0xcc, 0x99),
            muted: (0xcc, 0x99, 0xcc),
            solar: (0xff, 0x99, 0x00),
            battery: (0xcc, 0x99, 0xcc),
            load: (0xff, 0xcc, 0x99),
            grid: (0x66, 0x66, 0xcc),
        },
        // Dark — web/src/lib/themes/dark.ts
        "dark" => Theme {
            bg: (0x11, 0x13, 0x15),
            surface: (0x18, 0x1b, 0x1f),
            border: (0x20, 0x24, 0x2a),
            text: (0xee, 0xf1, 0xf4),
            muted: (0x9a, 0xa3, 0xad),
            solar: (0xf5, 0x9e, 0x0b),
            battery: (0x10, 0xb9, 0x81),
            load: (0xf9, 0x73, 0x16),
            grid: (0x38, 0xbd, 0xf8),
        },
        // Light — web/src/lib/themes/light.ts
        "light" => Theme {
            bg: (0xf4, 0xf5, 0xf2),
            surface: (0xff, 0xff, 0xff),
            border: (0xec, 0xee, 0xe9),
            text: (0x14, 0x17, 0x1a),
            muted: (0x52, 0x5b, 0x65),
            solar: (0xb4, 0x53, 0x09),
            battery: (0x05, 0x96, 0x69),
            load: (0xea, 0x58, 0x0c),
            grid: (0x02, 0x84, 0xc7),
        },
        // Daylight — web/src/lib/themes/daylight.ts
        "daylight" => Theme {
            bg: (0xff, 0xff, 0xff),
            surface: (0xff, 0xff, 0xff),
            border: (0xe8, 0xe8, 0xe8),
            text: (0x00, 0x00, 0x00),
            muted: (0x33, 0x33, 0x33),
            solar: (0xb4, 0x53, 0x09),
            battery: (0x04, 0x78, 0x57),
            load: (0xc2, 0x41, 0x0c),
            grid: (0x03, 0x69, 0xa1),
        },
        // Victron-inspired default (original palette, no Victron assets).
        _ => Theme {
            bg: (0x10, 0x15, 0x1c),
            surface: (0x1a, 0x21, 0x2b),
            border: (0x2c, 0x38, 0x46),
            text: (0xff, 0xff, 0xff),
            muted: (0x9f, 0xb0, 0xc0),
            solar: (0xff, 0xbf, 0x00),
            battery: (0x27, 0xae, 0x60),
            load: (0xff, 0x8c, 0x42),
            grid: (0x34, 0x98, 0xdb),
        },
    }
}

fn apply_theme(ui: &AppWindow, id: &str, lcars_flag: &AtomicBool) {
    let t = theme(id);
    lcars_flag.store(id == "lcars", Ordering::Relaxed);
    ui.set_c_bg(rgb(t.bg));
    ui.set_c_surface(rgb(t.surface));
    ui.set_c_border(rgb(t.border));
    ui.set_c_text(rgb(t.text));
    ui.set_c_muted(rgb(t.muted));
    ui.set_c_solar(rgb(t.solar));
    ui.set_c_battery(rgb(t.battery));
    ui.set_c_load(rgb(t.load));
    ui.set_c_grid(rgb(t.grid));
    ui.set_theme_id(id.into());
}

fn fmt_watts(w: f64) -> String {
    let abs = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if abs >= 1000.0 {
        format!("{}{:.2} kW", sign, abs / 1000.0)
    } else {
        format!("{}{:.0} W", sign, abs)
    }
}

/// Bare kW number (no unit) for the tight core-box stat cells, e.g.
/// "4.20" — the cell adds the unit once at the end.
fn fmt_kw(w: f64) -> String {
    format!("{:.2}", w.abs() / 1000.0)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One 24h energy series: (pv_kw, load_kw, soc_pct) per point, oldest first.
type HistorySeries = Vec<(f64, f64, f64)>;

/// Demo 24h series (deterministic, anchored to the current hour) for
/// when the daemon has no history yet. PV is a midday bell curve,
/// load has morning/evening peaks, SOC rises with the sun and falls
/// after dark. Clearly labelled "DEMO DATA" on screen.
fn demo_series() -> HistorySeries {
    let now_h = Local::now().hour() as i32;
    // Anchor points for SOC (hour, %) — linear interpolation.
    let soc_anchors = [(0.0, 55.0), (6.0, 50.0), (16.0, 92.0), (23.0, 55.0)];
    let soc_at = |h: f64| -> f64 {
        for w in soc_anchors.windows(2) {
            let (h0, v0) = w[0];
            let (h1, v1) = w[1];
            if h >= h0 && h <= h1 {
                let t = (h - h0) / (h1 - h0);
                return v0 + (v1 - v0) * t;
            }
        }
        55.0
    };
    (0..24)
        .map(|i| {
            let h = ((now_h + i - 23).rem_euclid(24)) as f64;
            let sun = ((h - 6.0) / 12.0 * std::f64::consts::PI).sin().max(0.0);
            let pv = 11.0 * sun * sun;
            let morn = (-((h - 8.0).powi(2)) / 4.0).exp() * 2.2;
            let eve = (-((h - 19.0).powi(2)) / 6.0).exp() * 3.4;
            let load = 0.8 + morn + eve;
            (pv, load, soc_at(h))
        })
        .collect()
}

/// Live 24h series from /api/v1/history (hourly points). None when the
/// daemon has no usable history — the caller falls back to demo data.
fn fetch_history_series(base: &str) -> Option<HistorySeries> {
    let now = now_unix();
    let url = format!(
        "{base}/api/v1/history?from={}&to={}&step=60",
        now.saturating_sub(86400),
        now
    );
    let body: serde_json::Value = ureq::get(&url)
        .timeout(Duration::from_secs(5))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let points = body.get("points")?.as_array()?;
    if points.len() < 4 {
        return None;
    }
    Some(
        points
            .iter()
            .take(48)
            .map(|p| {
                let f = |k: &str| p.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                (f("pv_w") / 1000.0, f("load_w") / 1000.0, f("soc_pct"))
            })
            .collect(),
    )
}

/// Plot area of a ChartFrame, in viewBox units (must match the
/// .slint viewbox-width/height — the Path preserves aspect ratio, so
/// a square viewBox would letterbox the line into a 66px strip).
const PLOT_W: f64 = 848.0;
const PLOT_H: f64 = 94.0; // must match ChartFrame's viewbox-height in appwindow.slint

/// SVG-style polyline commands for the chart viewBox from values
/// normalised by `max` (y is flipped: 0 is the top of the chart).
fn path_from(values: &[f64], max: f64) -> String {
    let n = values.len();
    if n == 0 {
        return String::new();
    }
    let max = max.max(0.1);
    let mut s = String::new();
    for (i, v) in values.iter().enumerate() {
        let x = if n > 1 {
            i as f64 / (n - 1) as f64 * PLOT_W
        } else {
            PLOT_W / 2.0
        };
        let y = PLOT_H - (v / max * PLOT_H).clamp(0.0, PLOT_H);
        if i == 0 {
            s.push_str(&format!("M {:.1} {:.1}", x, y));
        } else {
            s.push_str(&format!(" L {:.1} {:.1}", x, y));
        }
    }
    s
}

/// Everything the Energy view needs for one refresh.
struct ChartUpdate {
    pv_path: String,
    load_path: String,
    soc_path: String,
    pv_note: String,
    load_note: String,
    soc_note: String,
    source: String,
    totals: String,
}

/// Live "now" values come from the live sample, not the last history
/// bucket: hourly history can lag the live reading by up to an hour
/// (and seeded history ends wherever the seed ends), which showed
/// "now 58%" next to a live 75% header. In demo mode the series
/// itself is the source, so the demo stays internally consistent.
fn chart_update(
    series: &HistorySeries,
    live: bool,
    totals: String,
    live_pv_kw: f64,
    live_load_kw: f64,
    live_soc: f64,
) -> ChartUpdate {
    let pv: Vec<f64> = series.iter().map(|p| p.0).collect();
    let load: Vec<f64> = series.iter().map(|p| p.1).collect();
    let soc: Vec<f64> = series.iter().map(|p| p.2).collect();
    let pv_max = pv.iter().fold(0.0f64, |a, &b| a.max(b));
    let load_max = load.iter().fold(0.0f64, |a, &b| a.max(b));
    let (pv_now, load_now, soc_now) = if live {
        (live_pv_kw, live_load_kw, live_soc)
    } else {
        (
            pv.last().copied().unwrap_or(0.0),
            load.last().copied().unwrap_or(0.0),
            soc.last().copied().unwrap_or(live_soc),
        )
    };
    ChartUpdate {
        pv_path: path_from(&pv, pv_max),
        load_path: path_from(&load, load_max),
        soc_path: path_from(&soc, 100.0),
        pv_note: format!("peak {:.1} kW · now {:.2} kW", pv_max, pv_now),
        load_note: format!("peak {:.1} kW · now {:.2} kW", load_max, load_now),
        soc_note: format!("now {:.0}%", soc_now),
        source: if live { "LIVE DATA" } else { "DEMO DATA" }.to_string(),
        totals,
    }
}

fn apply_chart_update(ui: &AppWindow, c: &ChartUpdate) {
    ui.set_pv_path(c.pv_path.clone().into());
    ui.set_load_path(c.load_path.clone().into());
    ui.set_soc_path(c.soc_path.clone().into());
    ui.set_pv_note(c.pv_note.clone().into());
    ui.set_load_note(c.load_note.clone().into());
    ui.set_soc_note(c.soc_note.clone().into());
    ui.set_chart_source_text(c.source.clone().into());
    ui.set_chart_totals_text(c.totals.clone().into());
}

/// Totals line for the Energy view, from the live sample.
fn totals_text(s: &Sample) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(kwh) = s.pv_today_kwh {
        parts.push(format!("PV today {:.1} kWh", kwh));
    }
    if let Some(kwh) = s.load_today_kwh {
        parts.push(format!("Load today {:.1} kWh", kwh));
    }
    parts.push(format!("Battery {:.0}%", s.soc));
    if s.batt_packs > 0 {
        parts.push(format!("{} × RX-LFP48100", s.batt_packs));
    }
    parts.join(" · ")
}

struct Sample {
    pv_w: f64,
    load_w: f64,
    batt_w: f64,
    /// Generator (gen-port) power in W. The right-hand box is the
    /// backup generator, NOT the grid — it must read
    /// `generator_power_w`, never the grid-port `grid_power_w`
    /// (the old wiring showed grid import as "generator running").
    gen_w: f64,
    soc: f64,
    batt_v: f64,
    pv_today_kwh: Option<f64>,
    load_today_kwh: Option<f64>,
    // Warp Core fields, from the live snapshot (/api/v1/metrics) when
    // available; empty/zero when only the history fallback answered.
    strings: Vec<(String, f64, f64)>, // (label, power_w, voltage_v)
    inv_name: String,
    mode: String,
    /// Live PV total from the inverter snapshot (W).
    inv_pv_w: f64,
    /// Live battery current from the inverter snapshot (A).
    inv_batt_a: Option<f64>,
    /// Live MPPT count from the inverter snapshot.
    inv_mppt_count: usize,
    dc_bus_v: Option<f64>,
    inv_temp_c: Option<f64>,
    load_pct: f64,
    batt_remaining_kwh: Option<f64>,
    batt_full_kwh: Option<f64>,
    batt_packs: usize,
    /// Grid present on the primary inverter (live snapshot only).
    grid_present: Option<bool>,
    /// Primary inverter reports fault codes (live snapshot only).
    fault: bool,
    /// true when this sample came from the live snapshot, false when it
    /// fell back to stored history.
    live: bool,
}

/// Live snapshot from the public, unauthenticated /api/v1/metrics
/// endpoint (same read-only class as /api/v1/history). Returns the full
/// SiteSnapshot JSON, including inverters[].mppts (per-string power and
/// voltage) and battery_bank (packs, remaining/full kWh).
fn fetch_live_snapshot(base: &str) -> Option<serde_json::Value> {
    ureq::get(&format!("{base}/api/v1/metrics"))
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?
        .into_json()
        .ok()
}

fn fetch_sample(base: &str) -> Option<Sample> {
    // Prefer the live snapshot: it carries per-string MPPTs, DC bus,
    // inverter temperature, load %, and battery-bank capacity.
    if let Some(snap) = fetch_live_snapshot(base) {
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
                    .take(4)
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
        let mppt_count = strings.len();
        return Some(Sample {
            pv_w: f("pv_power_w"),
            load_w: f("load_power_w"),
            batt_w: f("battery_power_w"),
            gen_w: f("generator_power_w"),
            soc: f("battery_soc_pct"),
            batt_v: f("battery_voltage_v"),
            pv_today_kwh: t.get("pv_energy_today_kwh").and_then(|v| v.as_f64()),
            load_today_kwh: t.get("load_energy_today_kwh").and_then(|v| v.as_f64()),
            strings,
            // The daemon reports the full profile model string, e.g.
            // "RX-12K (11.4kW Split-Phase Hybrid / SAJ H2)" — far too
            // wide for the 300px core box at 32px, so it spilled past
            // the box ends. Keep only the short model name before any
            // parenthetical detail ("RX-12K").
            inv_name: inv
                .and_then(|i| i.get("model"))
                .and_then(|v| v.as_str())
                .map(|m| m.split(" (").next().unwrap_or(m).trim().to_string())
                .unwrap_or_else(|| "RX-12K".to_string()),
            mode: inv
                .and_then(|i| i.get("device_mode"))
                .and_then(|v| v.as_str())
                .unwrap_or("—")
                .to_string(),
            // Live inverter numbers for the core-box stats. Ratings
            // (11.4 kW AC out, 17.1 kW PV max, 228 A battery, 4 MPPT)
            // are RX-12K spec values, applied in the stat strings.
            inv_pv_w: inv
                .and_then(|i| i.get("pv_total_power_w"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            inv_batt_a: inv
                .and_then(|i| i.get("battery_current_a"))
                .and_then(|v| v.as_f64()),
            inv_mppt_count: mppt_count,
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
            live: true,
        });
    }

    // Fallback: history aggregates only (no per-string data, no DC bus).
    let now = now_unix();
    let url = format!(
        "{base}/api/v1/history?from={}&to={}&step=10",
        now.saturating_sub(3600),
        now
    );
    let body: serde_json::Value = ureq::get(&url)
        .timeout(Duration::from_secs(3))
        .call()
        .ok()?
        .into_json()
        .ok()?;
    let last = body.get("points")?.as_array()?.last()?;
    let f = |k: &str| last.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);

    let (mut pv_today, mut load_today) = (None, None);
    if let Ok(resp) = ureq::get(&format!("{base}/api/v1/totals"))
        .timeout(Duration::from_secs(3))
        .call()
    {
        if let Ok(totals) = resp.into_json::<serde_json::Value>() {
            if let Some(day) = totals
                .get("days")
                .and_then(|d| d.as_array())
                .and_then(|d| d.last())
            {
                pv_today = day.get("pv_kwh").and_then(|v| v.as_f64());
                load_today = day.get("load_kwh").and_then(|v| v.as_f64());
            }
        }
    }

    Some(Sample {
        pv_w: f("pv_w"),
        load_w: f("load_w"),
        batt_w: f("battery_w"),
        // History points carry no generator power — standby, never
        // invent a running generator from the grid-port value.
        gen_w: 0.0,
        soc: f("soc_pct"),
        batt_v: f("battery_v"),
        pv_today_kwh: pv_today,
        load_today_kwh: load_today,
        strings: Vec::new(),
        inv_name: "RX-12K".to_string(),
        mode: "—".to_string(),
        inv_pv_w: 0.0,
        inv_batt_a: None,
        inv_mppt_count: 0,
        dc_bus_v: None,
        inv_temp_c: None,
        load_pct: 0.0,
        batt_remaining_kwh: None,
        batt_full_kwh: None,
        batt_packs: 0,
        grid_present: None,
        fault: false,
        live: false,
    })
}

use crate::api::Api;
use crate::settings as st;
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum ItemKind {
    Device,
    Channel,
    Tier,
    Dump,
}

#[derive(Clone)]
enum Mode {
    Section,
    Item {
        kind: ItemKind,
        index: i64,
        item: Value,
    },
}

struct SettingsState {
    section: usize,
    draft_config: Option<Value>,
    draft_offgrid: Option<Value>,
    draft_plugins: Option<Value>,
    dirty: bool,
    mode: Mode,
}

impl SettingsState {
    fn new() -> Self {
        SettingsState {
            section: 0,
            draft_config: None,
            draft_offgrid: None,
            draft_plugins: None,
            dirty: false,
            mode: Mode::Section,
        }
    }
}

struct Shared {
    api: Mutex<Api>,
    config_loaded: Mutex<bool>,
    setup_required: Mutex<bool>,
    settings: Mutex<SettingsState>,
    profiles: Mutex<Vec<Value>>,
    custom_profiles: Mutex<Vec<Value>>,
    sys_status: Mutex<Option<Value>>,
    offgrid_status: Mutex<Option<Value>>,
    automations: Mutex<Vec<Value>>,
    yaml: Mutex<String>,
    mqtt_bridge: Mutex<String>,
    ags_armed: Mutex<Option<String>>,
    load_armed: Mutex<Option<(String, String)>>, // (kind, id) armed for shed
    write_armed: Mutex<bool>,
    ota_armed: Mutex<bool>,
    pending_delete: Mutex<Option<(usize, usize)>>, // (section, row)
}

impl Shared {
    fn new(api: Api) -> Self {
        Shared {
            api: Mutex::new(api),
            config_loaded: Mutex::new(false),
            setup_required: Mutex::new(false),
            settings: Mutex::new(SettingsState::new()),
            profiles: Mutex::new(Vec::new()),
            custom_profiles: Mutex::new(Vec::new()),
            sys_status: Mutex::new(None),
            offgrid_status: Mutex::new(None),
            automations: Mutex::new(Vec::new()),
            yaml: Mutex::new(String::new()),
            mqtt_bridge: Mutex::new(String::new()),
            ags_armed: Mutex::new(None),
            load_armed: Mutex::new(None),
            write_armed: Mutex::new(false),
            ota_armed: Mutex::new(false),
            pending_delete: Mutex::new(None),
        }
    }

    fn api(&self) -> Api {
        self.api.lock().unwrap().clone()
    }

    fn read_only(&self) -> bool {
        // Fail closed: without a loaded config, writes stay off.
        let st = self.settings.lock().unwrap();
        match &st.draft_config {
            Some(c) => c
                .get("read_only_mode")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            None => true,
        }
    }
}

// ---------------------------------------------------------------------------
// Small JSON helpers
// ---------------------------------------------------------------------------

fn jf(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0)
}

fn js<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn jb(v: &Value, k: &str) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
}

fn fmt_kwh(v: f64) -> String {
    format!("{v:.1} kWh")
}

fn set_msg(weak: &slint::Weak<AppWindow>, text: String) {
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_msg_text(text.into());
        }
    });
}

fn set_msg_ui(ui: &AppWindow, text: &str) {
    ui.set_msg_text(text.into());
}

// ---------------------------------------------------------------------------
// Settings UI: build rows + fields from the draft state
// ---------------------------------------------------------------------------

fn section_root<'a>(st: &'a SettingsState, section: usize) -> Option<&'a Value> {
    match section {
        3 | 4 | 5 | 7 => st.draft_offgrid.as_ref(),
        6 => None, // mixed: channels live in config, local alerts in offgrid
        9 => st.draft_plugins.as_ref(),
        _ => st.draft_config.as_ref(),
    }
}

fn transport_summary(t: &Value) -> String {
    match js(t, "type") {
        "modbus_tcp" | "rtu_over_tcp" => format!(
            "{}:{} unit {}",
            js(t, "host"),
            jf(t, "port") as i64,
            jf(t, "unit_id") as i64
        ),
        _ => format!(
            "{} @{} baud unit {}",
            js(t, "port"),
            jf(t, "baud_rate") as i64,
            jf(t, "unit_id") as i64
        ),
    }
}

fn section_rows(shared: &Shared, st: &SettingsState) -> (Vec<String>, bool, bool) {
    // (rows, testable, can_add)
    match st.section {
        1 => {
            let rows = st
                .draft_config
                .as_ref()
                .and_then(|c| c.get("devices"))
                .and_then(|d| d.as_array())
                .map(|devs| {
                    devs.iter()
                        .map(|d| {
                            format!(
                                "{} ({}) — {} · {} · {} · writes {}",
                                js(d, "name"),
                                js(d, "id"),
                                js(d, "profile_id"),
                                d.get("transport")
                                    .map(transport_summary)
                                    .unwrap_or_default(),
                                if jb(d, "enabled") {
                                    "enabled"
                                } else {
                                    "disabled"
                                },
                                if jb(d, "allow_writes") {
                                    "allowed"
                                } else {
                                    "blocked"
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (rows, false, true)
        }
        5 => {
            let mut rows = Vec::new();
            if let Some(og) = st.draft_offgrid.as_ref() {
                if let Some(tiers) = og
                    .get("load_shedding")
                    .and_then(|l| l.get("tiers"))
                    .and_then(|t| t.as_array())
                {
                    for t in tiers {
                        rows.push(format!(
                            "TIER {} — shed <{:.0}% restore >{:.0}% · {} · ~{:.0} W",
                            js(t, "name"),
                            jf(t, "shed_below_soc_pct"),
                            jf(t, "restore_above_soc_pct"),
                            js(t, "endpoint"),
                            jf(t, "estimated_watts")
                        ));
                    }
                }
                if let Some(dumps) = og
                    .get("load_shedding")
                    .and_then(|l| l.get("dump_loads"))
                    .and_then(|t| t.as_array())
                {
                    for t in dumps {
                        rows.push(format!(
                            "DUMP {} — on >{:.0}% off <{:.0}% · surplus >{:.0} W · {}",
                            js(t, "name"),
                            jf(t, "enable_above_soc_pct"),
                            jf(t, "disable_below_soc_pct"),
                            jf(t, "min_surplus_w"),
                            js(t, "endpoint")
                        ));
                    }
                }
            }
            (rows, false, true)
        }
        6 => {
            let rows = st
                .draft_config
                .as_ref()
                .and_then(|c| c.get("alert_channels"))
                .and_then(|d| d.as_array())
                .map(|chs| {
                    chs.iter()
                        .map(|c| {
                            format!(
                                "{} ({}) — {} · {}",
                                js(c, "name"),
                                js(c, "kind"),
                                js(c, "endpoint"),
                                if jb(c, "enabled") {
                                    "enabled"
                                } else {
                                    "disabled"
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (rows, true, true)
        }
        11 => {
            let mut rows = Vec::new();
            for p in shared.profiles.lock().unwrap().iter() {
                rows.push(format!(
                    "{} — {} {} · {}",
                    js(p, "id"),
                    js(p, "vendor"),
                    js(p, "model"),
                    if jb(p, "register_map_verified") {
                        "verified"
                    } else {
                        "UNVERIFIED"
                    },
                ));
            }
            for p in shared.custom_profiles.lock().unwrap().iter() {
                rows.push(format!(
                    "CUSTOM {} — {} {} · {}{}",
                    js(p, "id"),
                    js(p, "vendor"),
                    js(p, "model"),
                    js(p, "path"),
                    if js(p, "error").is_empty() {
                        ""
                    } else {
                        " · INVALID"
                    },
                ));
            }
            (rows, false, false)
        }
        _ => (Vec::new(), false, false),
    }
}

fn fields_for_state(st: &SettingsState) -> Vec<(st::FieldDef, String)> {
    match &st.mode {
        Mode::Section => {
            let section = st.section;
            let defs = st::section_fields(section);
            let root = match section {
                6 => None, // local-alert fields read from offgrid below
                _ => section_root(st, section),
            };
            defs.into_iter()
                .map(|d| {
                    let v = if section == 6 {
                        st.draft_offgrid
                            .as_ref()
                            .and_then(|og| st::json_get(og, d.path))
                    } else {
                        root.and_then(|r| st::json_get(r, d.path))
                    };
                    (d, st::fmt_value(v, d.kind))
                })
                .collect()
        }
        Mode::Item { kind, item, .. } => {
            let defs = match kind {
                ItemKind::Device => {
                    let tt = item
                        .get("transport")
                        .map(|t| js(t, "type"))
                        .unwrap_or("modbus_tcp")
                        .to_string();
                    st::device_fields(&tt)
                }
                ItemKind::Channel => st::channel_fields(),
                ItemKind::Tier => st::tier_fields(false),
                ItemKind::Dump => st::tier_fields(true),
            };
            defs.into_iter()
                .map(|d| {
                    let v = st::json_get(item, d.path);
                    (d, st::fmt_value(v, d.kind))
                })
                .collect()
        }
    }
}

/// Push the whole Settings page state into the UI. Call on the UI thread.
fn push_settings_ui(ui: &AppWindow, shared: &Shared) {
    let st = shared.settings.lock().unwrap();
    let section = st.section;
    let loaded = *shared.config_loaded.lock().unwrap();
    let (title, note) = match &st.mode {
        Mode::Section => (
            st::SECTION_TITLES[section].to_string(),
            st::section_note(section).to_string(),
        ),
        Mode::Item { kind, index, .. } => {
            let what = match kind {
                ItemKind::Device => "device",
                ItemKind::Channel => "alert channel",
                ItemKind::Tier => "shed tier",
                ItemKind::Dump => "dump load",
            };
            (
                format!(
                    "{} {}",
                    if *index < 0 { "Add" } else { "Edit" },
                    what
                ),
                "Save stages the entry into the draft — press Save again on the section to write it to the Pi. Discard drops the edit.".to_string(),
            )
        }
    };
    let (rows, testable, can_add) = match &st.mode {
        Mode::Section => section_rows(shared, &st),
        Mode::Item { .. } => (Vec::new(), false, false),
    };
    let fields: Vec<SettingField> = fields_for_state(&st)
        .into_iter()
        .map(|(d, value)| SettingField {
            label: d.label.into(),
            key: d.path.into(),
            value: value.into(),
            kind: d.kind.into(),
            hint: d.hint.into(),
        })
        .collect();
    let safety_unsafe = section == 2
        && st
            .draft_config
            .as_ref()
            .map(|c| {
                !jb(c, "read_only_mode")
                    || c.get("control")
                        .and_then(|cc| cc.get("allow_unverified_register_writes"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
            })
            .unwrap_or(false);
    let can_save = loaded && section <= 10;
    let rows_title = match section {
        1 => "Devices",
        5 => "Shed tiers & dump loads",
        6 => "Alert channels",
        11 => "Hardware profiles",
        _ => "",
    };
    let rows_title = match &st.mode {
        Mode::Section => rows_title.to_string(),
        Mode::Item { .. } => String::new(),
    };
    let dirty = st.dirty;
    drop(st);
    ui.set_set_section(section as i32);
    ui.set_set_title(title.into());
    ui.set_set_note(note.into());
    ui.set_set_rows_title(rows_title.into());
    ui.set_set_rows(ModelRc::new(VecModel::from(
        rows.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    )));
    ui.set_set_fields(ModelRc::new(VecModel::from(fields)));
    ui.set_set_dirty(dirty);
    ui.set_set_safety_unsafe(safety_unsafe);
    ui.set_set_can_save(can_save);
    ui.set_set_can_add(can_add && matches!(shared.settings.lock().unwrap().mode, Mode::Section));
    ui.set_set_rows_testable(testable);
    // System status line for the OTA section.
    if section == 10 {
        let sys = shared.sys_status.lock().unwrap().clone();
        let text = match sys {
            Some(s) => {
                let ota = s.get("ota");
                let wifi = s.get("wifi");
                format!(
                    "OTA active: {} · previous: {} · watchdog: {}s · last: {}\nHDMI: {} · LAN: {} · SSID: {}\n{}",
                    ota.map(|o| js(o, "active_version")).unwrap_or("—"),
                    ota.map(|o| js(o, "previous_version")).unwrap_or("—"),
                    ota.map(|o| jf(o, "watchdog_seconds") as i64).unwrap_or(0),
                    ota.map(|o| js(o, "last_event")).unwrap_or(""),
                    s.get("hdmi").map(|h| js(h, "active_mode")).unwrap_or("—"),
                    wifi.map(|w| js(w, "lan_ip")).unwrap_or("—"),
                    wifi.map(|w| js(w, "active_ssid")).unwrap_or("—"),
                    ota.map(|o| js(o, "last_event")).unwrap_or(""),
                )
            }
            None => "System status unavailable — sign in as Edge Admin, then tap Refresh Status."
                .to_string(),
        };
        ui.set_set_sys_text(text.into());
    }
}

/// Apply one field edit to the draft (or to the item being edited).
fn apply_field_edit(shared: &Shared, idx: usize, text: &str) {
    let mut st = shared.settings.lock().unwrap();
    let defs: Vec<st::FieldDef> = match &st.mode {
        Mode::Section => st::section_fields(st.section),
        Mode::Item { kind, item, .. } => match kind {
            ItemKind::Device => {
                let tt = item
                    .get("transport")
                    .map(|t| js(t, "type"))
                    .unwrap_or("modbus_tcp")
                    .to_string();
                st::device_fields(&tt)
            }
            ItemKind::Channel => st::channel_fields(),
            ItemKind::Tier => st::tier_fields(false),
            ItemKind::Dump => st::tier_fields(true),
        },
    };
    let Some(def) = defs.get(idx) else {
        return;
    };
    let def = *def;
    let value = st::parse_value(&def, text);
    let transport_type_changed = def.path == "transport.type";
    match &mut st.mode {
        Mode::Section => {
            let section = st.section;
            match section {
                6 => {
                    if let Some(og) = st.draft_offgrid.as_mut() {
                        st::json_set(og, def.path, value);
                    }
                }
                9 => {
                    if let Some(p) = st.draft_plugins.as_mut() {
                        st::json_set(p, def.path, value);
                    }
                }
                3 | 4 | 5 | 7 => {
                    if let Some(og) = st.draft_offgrid.as_mut() {
                        st::json_set(og, def.path, value);
                    }
                }
                _ => {
                    if let Some(c) = st.draft_config.as_mut() {
                        st::json_set(c, def.path, value);
                    }
                }
            }
        }
        Mode::Item { item, .. } => {
            // Transport-type switch rebuilds the transport object the way
            // web Settings.svelte does (TCP <-> serial shapes).
            if transport_type_changed {
                if let Some(t) = value.as_str() {
                    let prev = item.get("transport").cloned().unwrap_or(Value::Null);
                    let host = prev
                        .get("host")
                        .and_then(|v| v.as_str())
                        .unwrap_or("127.0.0.1");
                    let port_n = prev.get("port").and_then(|v| v.as_i64()).unwrap_or(15020);
                    let port_s = prev
                        .get("port")
                        .and_then(|v| v.as_str())
                        .unwrap_or("/dev/serial/by-id/");
                    let unit = prev.get("unit_id").and_then(|v| v.as_i64()).unwrap_or(1);
                    let nt = match t {
                        "modbus_tcp" => {
                            serde_json::json!({"type":"modbus_tcp","host":host,"port":port_n,"unit_id":unit})
                        }
                        "rtu_over_tcp" => {
                            serde_json::json!({"type":"rtu_over_tcp","host":host,"port":port_n,"unit_id":unit})
                        }
                        "modbus_rtu" => {
                            serde_json::json!({"type":"modbus_rtu","port":port_s,"baud_rate":9600,"unit_id":unit})
                        }
                        _ => {
                            serde_json::json!({"type":"passive_rs485","port":port_s,"baud_rate":9600,"unit_id":unit})
                        }
                    };
                    st::json_set(item, "transport", nt);
                }
            } else {
                st::json_set(item, def.path, value);
            }
        }
    }
    st.dirty = true;
    let _ = transport_type_changed;
}

// ---------------------------------------------------------------------------
// Refresh workers (each spawns a thread; UI updates via invoke_from_event_loop)
// ---------------------------------------------------------------------------

fn spawn_refresh_energy(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let hist = api.history(24, 300).ok();
        let totals = api.totals().ok();
        let fc = api.forecast().ok();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            // Hourly bars, last 24 h.
            let mut bars: Vec<EnBar> = Vec::new();
            if let Some(h) = &hist {
                if let Some(points) = h.get("points").and_then(|p| p.as_array()) {
                    let mut buckets: [(f64, f64, usize); 24] = [(0.0, 0.0, 0); 24];
                    let now = chrono::Local::now();
                    let today_start = now.date_naive().and_hms_opt(0, 0, 0).unwrap();
                    let _ = today_start;
                    for p in points {
                        let ts = p.get("ts").and_then(|v| v.as_i64()).unwrap_or(0);
                        let Some(dt) = chrono::DateTime::from_timestamp(ts, 0) else {
                            continue;
                        };
                        let local = dt.with_timezone(&chrono::Local);
                        let hour = local.hour() as usize;
                        let age_h = (now.timestamp() - ts) / 3600;
                        if !(0..24).contains(&age_h) {
                            continue;
                        }
                        buckets[hour].0 += p.get("pv_w").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        buckets[hour].1 += p.get("load_w").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        buckets[hour].2 += 1;
                    }
                    let mut avgs: Vec<(f64, f64)> = buckets
                        .iter()
                        .map(|(pv, load, n)| {
                            if *n == 0 {
                                (0.0, 0.0)
                            } else {
                                (pv / *n as f64, load / *n as f64)
                            }
                        })
                        .collect();
                    // Order buckets oldest-first starting at the current hour + 1.
                    let start = (now.hour() as usize + 1) % 24;
                    let mut ordered: Vec<(f64, f64)> = Vec::new();
                    for i in 0..24 {
                        ordered.push(avgs[(start + i) % 24]);
                    }
                    let _ = &mut avgs;
                    let max = ordered
                        .iter()
                        .fold(0.0f64, |m, (p, l)| m.max(*p).max(*l))
                        .max(1.0);
                    for (i, (pv, load)) in ordered.iter().enumerate() {
                        bars.push(EnBar {
                            pv: (*pv / max) as f32,
                            load: (*load / max) as f32,
                            hour: format!("{:02}", (start + i) % 24).into(),
                        });
                    }
                }
            }
            if bars.is_empty() {
                let h = chrono::Local::now().hour() as usize;
                for i in 0..24 {
                    bars.push(EnBar {
                        pv: 0.0,
                        load: 0.0,
                        hour: format!("{:02}", (h + 1 + i) % 24).into(),
                    });
                }
            }
            ui.set_en_bars(ModelRc::new(VecModel::from(bars)));
            if let Some(t) = &totals {
                let day = t
                    .get("days")
                    .and_then(|d| d.as_array())
                    .and_then(|d| d.last());
                ui.set_en_today_pv(
                    day.map(|d| fmt_kwh(jf(d, "pv_kwh")))
                        .unwrap_or_else(|| "—".to_string())
                        .into(),
                );
                ui.set_en_today_load(
                    day.map(|d| fmt_kwh(jf(d, "load_kwh")))
                        .unwrap_or_else(|| "—".to_string())
                        .into(),
                );
                ui.set_en_gen_today(
                    day.map(|d| fmt_kwh(jf(d, "generator_kwh")))
                        .unwrap_or_else(|| "—".to_string())
                        .into(),
                );
                let week = t
                    .get("weekly")
                    .and_then(|w| w.as_array())
                    .and_then(|w| w.first())
                    .map(|w| fmt_kwh(jf(w, "pv_kwh")))
                    .unwrap_or_else(|| "—".to_string());
                let month = t
                    .get("monthly")
                    .and_then(|w| w.as_array())
                    .and_then(|w| w.first())
                    .map(|w| fmt_kwh(jf(w, "pv_kwh")))
                    .unwrap_or_else(|| "—".to_string());
                let ytd = t
                    .get("ytd")
                    .map(|w| fmt_kwh(jf(w, "pv_kwh")))
                    .unwrap_or_else(|| "—".to_string());
                ui.set_en_week_pv(week.into());
                ui.set_en_month_pv(month.into());
                ui.set_en_ytd_pv(ytd.into());
            }
            if let Some(f) = &fc {
                ui.set_en_forecast_text(
                    format!(
                        "Forecast ({}): today {:.1} kWh total, {:.1} kWh remaining, peak {:.2} kW; tomorrow {:.1} kWh.{}",
                        js(f, "provider_used"),
                        jf(f, "today_total_kwh"),
                        jf(f, "remaining_today_kwh"),
                        jf(f, "peak_kw_today"),
                        jf(f, "tomorrow_total_kwh"),
                        match f.get("note").and_then(|n| n.as_str()) {
                            Some(n) if !n.is_empty() => format!(" Note: {n}"),
                            _ => String::new(),
                        }
                    )
                    .into(),
                );
            }
            ui.set_en_note(
                "History caps (daemon): one request covers at most 7 days / 5,000 points; raw telemetry is kept ~30 days, older data is downsampled. Bars show the last 24 h as hourly averages.".into(),
            );
        });
    });
}

fn spawn_refresh_forecast(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let _ = api.refresh_forecast();
        let fc = api.forecast().ok();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match fc {
                Some(f) => ui.set_en_forecast_text(
                    format!(
                        "Forecast ({}): today {:.1} kWh total, {:.1} kWh remaining, peak {:.2} kW; tomorrow {:.1} kWh.",
                        js(&f, "provider_used"),
                        jf(&f, "today_total_kwh"),
                        jf(&f, "remaining_today_kwh"),
                        jf(&f, "peak_kw_today"),
                        jf(&f, "tomorrow_total_kwh"),
                    )
                    .into(),
                ),
                None => ui.set_msg_text("Forecast refresh failed — is the daemon up?".into()),
            }
        });
    });
}

fn spawn_refresh_devices(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let snap = api.metrics();
        let sys = api.sys_status().ok();
        let og = api.offgrid_status().ok();
        let remote = api.remote_status().ok();
        if let Some(s) = &sys {
            *shared.sys_status.lock().unwrap() = Some(s.clone());
        }
        if let Some(o) = &og {
            *shared.offgrid_status.lock().unwrap() = Some(o.clone());
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match &snap {
                Some(s) => {
                    let mut inv_lines = Vec::new();
                    if let Some(invs) = s.get("inverters").and_then(|v| v.as_array()) {
                        for inv in invs {
                            inv_lines.push(format!(
                                "{} ({}) — {} · PV {} · AC out {} · mode {} · temp {}°C · {}",
                                js(inv, "name"),
                                js(inv, "model"),
                                if jb(inv, "online") {
                                    "online"
                                } else {
                                    "OFFLINE"
                                },
                                fmt_watts(jf(inv, "pv_total_power_w")),
                                fmt_watts(jf(inv, "grid_power_w")),
                                js(inv, "device_mode"),
                                jf(inv, "inverter_temp_c"),
                                match inv.get("last_error").and_then(|e| e.as_str()) {
                                    Some(e) if !e.is_empty() => format!("last error: {e}"),
                                    _ => "no errors".to_string(),
                                }
                            ));
                        }
                    }
                    if inv_lines.is_empty() {
                        inv_lines.push("No inverters in the live snapshot.".into());
                    }
                    ui.set_dev_inverters_text(inv_lines.join("\n").into());
                    let bank = s.get("battery_bank");
                    let totals = s.get("totals");
                    let mut blines = Vec::new();
                    if let Some(b) = bank {
                        blines.push(format!(
                            "SoC {:.0}% · {:.1} V · {} · {:.1} / {:.1} kWh · {} packs",
                            totals.map(|t| jf(t, "battery_soc_pct")).unwrap_or(0.0),
                            totals.map(|t| jf(t, "battery_voltage_v")).unwrap_or(0.0),
                            if totals.map(|t| jf(t, "battery_power_w")).unwrap_or(0.0) > 20.0 {
                                "charging"
                            } else if totals.map(|t| jf(t, "battery_power_w")).unwrap_or(0.0)
                                < -20.0
                            {
                                "discharging"
                            } else {
                                "idle"
                            },
                            b.get("remaining_kwh")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            b.get("full_capacity_kwh")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0),
                            b.get("packs")
                                .and_then(|v| v.as_array())
                                .map(|p| p.len())
                                .unwrap_or(0),
                        ));
                        if let Some(packs) = b.get("packs").and_then(|v| v.as_array()) {
                            for (i, p) in packs.iter().enumerate() {
                                blines.push(format!(
                                    "Pack {} — SoC {:.0}% · {:.1} V · {:.1} A · {:.1}°C · cells {:.0}–{:.0} mV",
                                    i + 1,
                                    jf(p, "soc_pct"),
                                    jf(p, "voltage_v"),
                                    jf(p, "current_a"),
                                    jf(p, "temp_c"),
                                    jf(p, "cell_min_mv"),
                                    jf(p, "cell_max_mv"),
                                ));
                            }
                        }
                    }
                    ui.set_dev_battery_text(blines.join("\n").into());
                    // Pi health from the snapshot system block + sys status.
                    let sysm = s.get("system");
                    let mut pi = String::new();
                    if let Some(m) = sysm {
                        let keys = [
                            "cpu_temp_c",
                            "cpu_load",
                            "ram_used_mb",
                            "uptime_s",
                            "disk_free_mb",
                        ];
                        let mut parts = Vec::new();
                        for k in keys {
                            if let Some(v) = m.get(k) {
                                parts.push(format!("{k}: {v}"));
                            }
                        }
                        if !parts.is_empty() {
                            pi.push_str(&parts.join(" · "));
                            pi.push('\n');
                        }
                    }
                    if let Some(sy) = &sys {
                        pi.push_str(&format!(
                            "LAN {} · SSID {} · HDMI {} · OTA {} (prev {})",
                            sy.get("wifi").map(|w| js(w, "lan_ip")).unwrap_or("—"),
                            sy.get("wifi").map(|w| js(w, "active_ssid")).unwrap_or("—"),
                            sy.get("hdmi").map(|h| js(h, "active_mode")).unwrap_or("—"),
                            sy.get("ota")
                                .map(|o| js(o, "active_version"))
                                .unwrap_or("—"),
                            sy.get("ota")
                                .map(|o| js(o, "previous_version"))
                                .unwrap_or("—"),
                        ));
                    } else {
                        pi.push_str(
                            "Pi system status needs an Edge Admin sign-in (Settings → Security).",
                        );
                    }
                    ui.set_dev_pi_text(pi.into());
                    ui.set_side_pi_text(
                        format!(
                            "Pi {} · OTA {}",
                            sys.as_ref()
                                .and_then(|s| s.get("wifi"))
                                .map(|w| js(w, "lan_ip"))
                                .unwrap_or("—"),
                            sys.as_ref()
                                .and_then(|s| s.get("ota"))
                                .map(|o| js(o, "active_version"))
                                .unwrap_or("—"),
                        )
                        .into(),
                    );
                }
                None => {
                    ui.set_dev_inverters_text("No live snapshot — is the daemon running?".into());
                    ui.set_dev_battery_text("—".into());
                    ui.set_dev_pi_text("—".into());
                }
            }
            match &og {
                Some(o) => {
                    let ags = o.get("ags");
                    ui.set_dev_gen_text(
                        format!(
                            "AGS {} · state {} · relay {} · run {:.0} min · total {:.1} h · oil change in {:.0} h · {}",
                            ags.map(|a| if jb(a, "enabled") { "enabled" } else { "disabled" }).unwrap_or("—"),
                            ags.map(|a| js(a, "state")).unwrap_or("—"),
                            ags.map(|a| if jb(a, "relay_energized") { "energized" } else { "off" }).unwrap_or("—"),
                            ags.map(|a| jf(a, "current_run_minutes")).unwrap_or(0.0),
                            ags.and_then(|a| a.get("stats")).map(|s| jf(s, "total_runtime_hours")).unwrap_or(0.0),
                            ags.map(|a| jf(a, "hours_until_oil_change")).unwrap_or(0.0),
                            ags.map(|a| js(a, "active_reason")).unwrap_or(""),
                        )
                        .into(),
                    );
                }
                None => ui.set_dev_gen_text("Generator status needs an Edge Admin sign-in.".into()),
            }
            match &remote {
                Some(r) => {
                    ui.set_dev_remote_text(
                        format!(
                            "Mode: {} · relay: {} · claim code: {} · Tailscale: {} · Cloudflare: {} · SSH: {}",
                            js(r, "mode"),
                            js(r, "relay_url"),
                            js(r, "claim_code"),
                            if jb(r, "tailscale_enabled") { "on" } else { "off" },
                            if jb(r, "cloudflare_tunnel_configured") { "configured" } else { "not configured" },
                            if jb(r, "ssh_enabled") { "enabled" } else { "disabled" },
                        )
                        .into(),
                    );
                }
                None => ui.set_dev_remote_text("Remote status needs an Edge Admin sign-in.".into()),
            }
        });
    });
}

fn spawn_refresh_controls(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let og = api.offgrid_status().ok();
        let autos = api.automations().ok();
        let ev = api.ev_status().ok();
        let settings = api.settings_list().ok();
        if let Some(o) = &og {
            *shared.offgrid_status.lock().unwrap() = Some(o.clone());
        }
        if let Some(a) = &autos {
            if let Some(rules) = a.get("rules").and_then(|r| r.as_array()) {
                *shared.automations.lock().unwrap() = rules.clone();
            }
        }
        let read_only = shared.read_only();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_ctl_readonly(read_only);
            match &og {
                Some(o) => {
                    let ags = o.get("ags");
                    ui.set_ctl_ags_text(
                        format!(
                            "AGS {} · state {} · relay {} · reason: {} · run {:.0} min · est. gen power {} · oil change in {:.0} h{}",
                            ags.map(|a| if jb(a, "enabled") { "enabled" } else { "disabled" }).unwrap_or("—"),
                            ags.map(|a| js(a, "state")).unwrap_or("—"),
                            ags.map(|a| if jb(a, "relay_energized") { "energized" } else { "off" }).unwrap_or("—"),
                            ags.map(|a| js(a, "active_reason")).unwrap_or(""),
                            ags.map(|a| jf(a, "current_run_minutes")).unwrap_or(0.0),
                            fmt_watts(ags.map(|a| jf(a, "estimated_gen_power_w")).unwrap_or(0.0)),
                            ags.map(|a| jf(a, "hours_until_oil_change")).unwrap_or(0.0),
                            if ags.map(|a| jb(a, "oil_change_due")).unwrap_or(false) { " · OIL CHANGE DUE" } else { "" },
                        )
                        .into(),
                    );
                    // Tier rows for the override buttons.
                    let mut rows: Vec<SharedString> = Vec::new();
                    let mut tiers_text = String::new();
                    if let Some(ls) = o.get("config").and_then(|c| c.get("load_shedding")) {
                        if let Some(tiers) = ls.get("tiers").and_then(|t| t.as_array()) {
                            for t in tiers {
                                rows.push(
                                    format!(
                                        "TIER {} — shed <{:.0}% restore >{:.0}% · {}",
                                        js(t, "name"),
                                        jf(t, "shed_below_soc_pct"),
                                        jf(t, "restore_above_soc_pct"),
                                        js(t, "endpoint")
                                    )
                                    .into(),
                                );
                            }
                        }
                        if let Some(dumps) = ls.get("dump_loads").and_then(|t| t.as_array()) {
                            for t in dumps {
                                rows.push(
                                    format!(
                                        "DUMP {} — on >{:.0}% off <{:.0}% · {}",
                                        js(t, "name"),
                                        jf(t, "enable_above_soc_pct"),
                                        jf(t, "disable_below_soc_pct"),
                                        js(t, "endpoint")
                                    )
                                    .into(),
                                );
                            }
                        }
                        tiers_text = format!(
                            "Load shedding {} · {} tiers · {} dump loads.",
                            if jb(ls, "enabled") {
                                "enabled"
                            } else {
                                "disabled"
                            },
                            ls.get("tiers")
                                .and_then(|t| t.as_array())
                                .map(|a| a.len())
                                .unwrap_or(0),
                            ls.get("dump_loads")
                                .and_then(|t| t.as_array())
                                .map(|a| a.len())
                                .unwrap_or(0),
                        );
                    }
                    ui.set_ctl_rows(ModelRc::new(VecModel::from(rows)));
                    ui.set_ctl_tiers_text(tiers_text.into());
                }
                None => {
                    ui.set_ctl_ags_text(
                        "Off-grid status needs an Edge Admin sign-in (Settings → Security).".into(),
                    );
                    ui.set_ctl_tiers_text(String::new().into());
                }
            }
            match &autos {
                Some(a) => {
                    let rules = a.get("rules").and_then(|r| r.as_array());
                    let states = a.get("states").and_then(|r| r.as_array());
                    let mut lines = Vec::new();
                    let mut rows: Vec<SharedString> = Vec::new();
                    if let Some(rs) = rules {
                        for r in rs {
                            let id = js(r, "id");
                            let state =
                                states.and_then(|ss| ss.iter().find(|s| js(s, "rule_id") == id));
                            lines.push(format!(
                                "{} — {} · last eval: {}",
                                js(r, "name"),
                                if jb(r, "enabled") {
                                    "enabled"
                                } else {
                                    "disabled"
                                },
                                state.map(|s| js(s, "last_evaluated_at")).unwrap_or("never"),
                            ));
                            rows.push(
                                format!(
                                    "{} — {}",
                                    js(r, "name"),
                                    if jb(r, "enabled") {
                                        "enabled"
                                    } else {
                                        "disabled"
                                    }
                                )
                                .into(),
                            );
                        }
                    }
                    if lines.is_empty() {
                        lines.push(
                            "No automation rules yet — build them in the web Automations tab."
                                .into(),
                        );
                    }
                    ui.set_ctl_auto_text(lines.join("\n").into());
                    ui.set_ctl_auto_rows(ModelRc::new(VecModel::from(rows)));
                }
                None => {
                    ui.set_ctl_auto_text("Automations need an Edge Admin sign-in.".into());
                }
            }
            match &ev {
                Some(e) => {
                    ui.set_ctl_ev_text(
                        format!(
                            "EV charger {} · {} · {} · {:.1} A · {} · {}",
                            js(e, "kind"),
                            if jb(e, "online") { "online" } else { "offline" },
                            if jb(e, "charging") {
                                "charging"
                            } else {
                                "not charging"
                            },
                            jf(e, "current_amps"),
                            fmt_watts(jf(e, "power_w")),
                            e.get("recommendation")
                                .map(|r| js(r, "reason"))
                                .unwrap_or(""),
                        )
                        .into(),
                    );
                }
                None => ui.set_ctl_ev_text("EV charger status unavailable.".into()),
            }
            match &settings {
                Some(s) => {
                    let list = s.get("settings").and_then(|v| v.as_array());
                    let mut lines = Vec::new();
                    lines.push(format!(
                        "Read-only: {} · {} device settings · daily cap {} · dry-run {}",
                        if jb(s, "read_only_mode") { "ON" } else { "OFF" },
                        list.map(|l| l.len()).unwrap_or(0),
                        s.get("control")
                            .map(|c| jf(c, "default_daily_write_cap") as i64)
                            .unwrap_or(0),
                        if s.get("control")
                            .map(|c| jb(c, "global_dry_run"))
                            .unwrap_or(false)
                        {
                            "on"
                        } else {
                            "off"
                        },
                    ));
                    if let Some(l) = list {
                        for item in l.iter().take(6) {
                            lines.push(format!(
                                "{}.{} = {} {}",
                                js(item, "device_id"),
                                js(item, "key"),
                                item.get("current_value")
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "—".into()),
                                if jb(item, "writable") {
                                    ""
                                } else {
                                    "(read-only)"
                                },
                            ));
                        }
                    }
                    ui.set_ctl_settings_text(lines.join("\n").into());
                }
                None => {
                    ui.set_ctl_settings_text("Device settings need an Edge Admin sign-in.".into());
                }
            }
        });
    });
}

fn spawn_refresh_alerts(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let events = api.alert_events().ok();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match events {
                Some(Value::Array(list)) => {
                    let rows: Vec<SharedString> = list
                        .iter()
                        .map(|e| {
                            format!(
                                "{} [{}] {} — {}{}",
                                js(e, "timestamp"),
                                js(e, "severity"),
                                js(e, "title"),
                                js(e, "message"),
                                if jb(e, "resolved") { " (resolved)" } else { "" },
                            )
                            .into()
                        })
                        .collect();
                    if rows.is_empty() {
                        ui.set_al_rows(ModelRc::new(VecModel::from(vec![SharedString::from(
                            "No alert events recorded yet.",
                        )])));
                    } else {
                        ui.set_al_rows(ModelRc::new(VecModel::from(rows)));
                    }
                }
                _ => {
                    ui.set_al_rows(ModelRc::new(VecModel::from(vec![SharedString::from(
                        "Alert events need an Edge Admin sign-in (Settings → Security).",
                    )])));
                }
            }
        });
    });
}

fn spawn_refresh_settings_data(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let cfg = api.config().ok();
        let og = api.offgrid_config().ok();
        let profs = api.profiles().ok();
        let custom = api.custom_profiles().ok();
        let sys = api.sys_status().ok();
        let bridge = api.mqtt_bridge().unwrap_or_default();
        let mut msg: Option<String> = None;
        {
            let mut st = shared.settings.lock().unwrap();
            if st.draft_config.is_none() {
                if let Some(c) = cfg {
                    st.draft_config = Some(c);
                } else {
                    msg = Some(
                        "Could not load config — sign in as Edge Admin (Settings → Security)."
                            .to_string(),
                    );
                }
            }
            if st.draft_offgrid.is_none() {
                if let Some(o) = og {
                    st.draft_offgrid = Some(o);
                }
            }
            if st.draft_plugins.is_none() {
                if let Some(c) = st.draft_config.as_ref() {
                    if let Some(p) = c.get("plugins") {
                        st.draft_plugins = Some(p.clone());
                    }
                }
            }
            if st.draft_config.is_some() {
                *shared.config_loaded.lock().unwrap() = true;
            }
        }
        if let Some(p) = profs {
            if let Some(arr) = p.as_array() {
                *shared.profiles.lock().unwrap() = arr.clone();
            }
        }
        if let Some(c) = custom {
            if let Some(arr) = c.get("profiles").and_then(|v| v.as_array()) {
                *shared.custom_profiles.lock().unwrap() = arr.clone();
            }
        }
        if let Some(s) = sys {
            *shared.sys_status.lock().unwrap() = Some(s);
        }
        *shared.mqtt_bridge.lock().unwrap() = bridge;
        let weak2 = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak2.upgrade() else { return };
            if let Some(m) = msg {
                ui.set_msg_text(m.into());
            }
            push_settings_ui(&ui, &shared);
            ui.set_ctl_readonly(shared.read_only());
        });
    });
}

fn spawn_auth_status(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let st = api.auth_status().ok();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match st {
                Some(s) => {
                    let setup = jb(&s, "setup_required");
                    *shared.setup_required.lock().unwrap() = setup;
                    let authed = jb(&s, "authenticated") && api.token.is_some();
                    ui.set_auth_logged_in(authed);
                    ui.set_auth_totp_state(if jb(&s, "totp_enabled") { 1 } else { 0 });
                    ui.set_auth_state_text(
                        if setup {
                            "No Edge admin yet — first-boot setup: enter a new admin password below and tap Sign In."
                                .to_string()
                        } else if authed {
                            format!(
                                "Signed in as Edge Admin. Two-factor sign-in is {}.",
                                if jb(&s, "totp_enabled") { "ON" } else { "OFF" }
                            )
                        } else {
                            "Not signed in — reads are public, writes and settings need the Edge Admin password."
                                .to_string()
                        }
                        .into(),
                    );
                }
                None => {
                    ui.set_auth_totp_state(-1);
                    ui.set_auth_state_text("Could not reach the daemon auth endpoint.".into());
                }
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Settings: item commit / delete / save workers
// ---------------------------------------------------------------------------

fn new_default_item(shared: &Shared, kind: ItemKind) -> Value {
    match kind {
        ItemKind::Device => {
            let profiles = shared.profiles.lock().unwrap();
            let default_profile = profiles
                .iter()
                .find(|p| js(p, "id") == "ruixu_rx12k_saj_h2")
                .or_else(|| profiles.first())
                .map(|p| js(p, "id").to_string())
                .unwrap_or_default();
            serde_json::json!({
                "id": "",
                "name": "",
                "profile_id": default_profile,
                "enabled": true,
                "allow_writes": false,
                "transport": {"type": "modbus_tcp", "host": "127.0.0.1", "port": 15020, "unit_id": 1}
            })
        }
        ItemKind::Channel => serde_json::json!({
            "id": format!("channel-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
            "name": "",
            "kind": "ntfy",
            "endpoint": "https://ntfy.sh/opensolarpi-alerts",
            "token_or_secret": Value::Null,
            "enabled": true
        }),
        ItemKind::Tier => {
            let n = shared
                .settings
                .lock()
                .unwrap()
                .draft_offgrid
                .as_ref()
                .and_then(|o| o.get("load_shedding"))
                .and_then(|l| l.get("tiers"))
                .and_then(|t| t.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            serde_json::json!({
                "id": format!("tier-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
                "name": "",
                "priority": n + 1,
                "shed_below_soc_pct": 40,
                "restore_above_soc_pct": 52,
                "min_dwell_seconds": 300,
                "relay_kind": "shelly_gen2",
                "endpoint": "",
                "estimated_watts": 0
            })
        }
        ItemKind::Dump => serde_json::json!({
            "id": format!("dump-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
            "name": "",
            "enable_above_soc_pct": 92,
            "disable_below_soc_pct": 86,
            "min_surplus_w": 1500,
            "min_dwell_seconds": 300,
            "relay_kind": "shelly_gen2",
            "endpoint": "",
            "estimated_watts": 0
        }),
    }
}

/// Commit the item being edited into the draft (web "Stage Entry").
/// Returns an error message on validation failure.
fn commit_item(shared: &Shared) -> Result<(), String> {
    let mut st = shared.settings.lock().unwrap();
    let Mode::Item {
        kind,
        index,
        mut item,
    } = st.mode.clone()
    else {
        return Err("Not editing an item.".into());
    };
    let section = st.section;
    match kind {
        ItemKind::Device => {
            let siblings: Vec<Value> = st
                .draft_config
                .as_ref()
                .and_then(|c| c.get("devices"))
                .and_then(|d| d.as_array())
                .cloned()
                .unwrap_or_default();
            st::validate_device(&item, index < 0, &siblings)?;
            if let Some(c) = st.draft_config.as_mut() {
                let list = c.get_mut("devices").and_then(|d| d.as_array_mut());
                if let Some(list) = list {
                    let id = js(&item, "id").to_string();
                    if let Some(pos) = list.iter().position(|d| js(d, "id") == id) {
                        list[pos] = item;
                    } else {
                        list.push(item);
                    }
                }
            }
        }
        ItemKind::Channel => {
            st::validate_channel(&item)?;
            // Blank token on a new channel means "no token" (null), not "***".
            if index < 0 && item.get("token_or_secret").and_then(|v| v.as_str()) == Some("***") {
                item["token_or_secret"] = Value::Null;
            }
            if let Some(c) = st.draft_config.as_mut() {
                if let Some(list) = c.get_mut("alert_channels").and_then(|d| d.as_array_mut()) {
                    let id = js(&item, "id").to_string();
                    if let Some(pos) = list.iter().position(|d| js(d, "id") == id) {
                        list[pos] = item;
                    } else {
                        list.push(item);
                    }
                }
            }
        }
        ItemKind::Tier | ItemKind::Dump => {
            st::validate_tier(&item)?;
            if let Some(og) = st.draft_offgrid.as_mut() {
                let key = if kind == ItemKind::Tier {
                    "tiers"
                } else {
                    "dump_loads"
                };
                if let Some(list) = og
                    .get_mut("load_shedding")
                    .and_then(|l| l.get_mut(key))
                    .and_then(|d| d.as_array_mut())
                {
                    if index >= 0 && (index as usize) < list.len() {
                        list[index as usize] = item;
                    } else {
                        list.push(item);
                    }
                }
            }
        }
    }
    let _ = section;
    st.mode = Mode::Section;
    st.dirty = true;
    Ok(())
}

fn spawn_save_settings(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let (section, cfg, og, plugins) = {
            let st = shared.settings.lock().unwrap();
            (
                st.section,
                st.draft_config.clone(),
                st.draft_offgrid.clone(),
                st.draft_plugins.clone(),
            )
        };
        let api = shared.api();
        let label = st::SECTION_TITLES[section];
        let res: Result<String, String> = (|| match section {
            0 | 1 | 2 | 8 | 10 => {
                let c = cfg.ok_or("Config not loaded yet — sign in first.")?;
                let saved = api.save_config(&c)?;
                let mut st = shared.settings.lock().unwrap();
                st.draft_config = Some(saved);
                Ok(format!("{label} saved."))
            }
            3 | 4 | 5 | 7 => {
                let o = og.ok_or("Off-grid config not loaded yet — sign in first.")?;
                let saved = api.save_offgrid_config(&o)?;
                let mut st = shared.settings.lock().unwrap();
                st.draft_offgrid = Some(saved);
                Ok(format!("{label} saved."))
            }
            6 => {
                let mut notes = Vec::new();
                if let Some(c) = cfg {
                    let saved = api.save_config(&c)?;
                    shared.settings.lock().unwrap().draft_config = Some(saved);
                    notes.push("alert channels saved");
                }
                if let Some(o) = og {
                    let saved = api.save_offgrid_config(&o)?;
                    shared.settings.lock().unwrap().draft_offgrid = Some(saved);
                    notes.push("local alerts saved");
                }
                if notes.is_empty() {
                    return Err("Nothing loaded to save — sign in first.".into());
                }
                Ok(format!("{}: {}.", label, notes.join(", ")))
            }
            9 => {
                let p = plugins.ok_or("Plugins config not loaded yet — sign in first.")?;
                let saved = api.save_plugins(&p)?;
                let mut st = shared.settings.lock().unwrap();
                st.draft_plugins = Some(saved.clone());
                if let Some(c) = st.draft_config.as_mut() {
                    c["plugins"] = saved;
                }
                Ok(format!("{label} saved."))
            }
            _ => Err("Nothing to save in this section.".into()),
        })();
        match res {
            Ok(m) => {
                shared.settings.lock().unwrap().dirty = false;
                let weak2 = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak2.upgrade() {
                        ui.set_msg_text(m.clone().into());
                        push_settings_ui(&ui, &shared);
                        ui.set_ctl_readonly(shared.read_only());
                        spawn_refresh_controls(&shared, ui.as_weak());
                    }
                });
            }
            Err(e) => set_msg(&weak, format!("Save failed: {e}")),
        }
    });
}

// ---------------------------------------------------------------------------
// Auth workers
// ---------------------------------------------------------------------------

fn spawn_login(
    shared: &std::sync::Arc<Shared>,
    weak: slint::Weak<AppWindow>,
    password: String,
    totp: String,
) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let setup = *shared.setup_required.lock().unwrap();
        let api = shared.api();
        let res = if setup {
            api.post(
                "/api/v1/auth/setup",
                &serde_json::json!({ "password": password }),
            )
        } else {
            let code = if totp.trim().is_empty() {
                None
            } else {
                Some(totp.trim())
            };
            api.login(&password, code)
        };
        match res {
            Ok(body) => {
                if let Some(tok) = body.get("token").and_then(|t| t.as_str()) {
                    api::save_token(tok);
                    shared.api.lock().unwrap().token = Some(tok.to_string());
                }
                let weak2 = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak2.upgrade() {
                        ui.set_auth_logged_in(true);
                        ui.set_auth_pass("".into());
                        ui.set_auth_totp_code("".into());
                        ui.set_msg_text(
                            if setup {
                                "Edge admin created — signed in."
                            } else {
                                "Signed in as Edge Admin."
                            }
                            .into(),
                        );
                        spawn_auth_status(&shared, ui.as_weak());
                        spawn_refresh_settings_data(&shared, ui.as_weak());
                    }
                });
            }
            Err(e) => {
                let msg = if e.contains("totp") || e.contains("TOTP") || e.contains("code") {
                    "Two-factor code required or wrong — enter the 6-digit code and sign in again."
                        .to_string()
                } else {
                    format!("Sign-in failed: {e}")
                };
                set_msg(&weak, msg);
            }
        }
    });
}

fn spawn_logout(shared: &std::sync::Arc<Shared>, weak: slint::Weak<AppWindow>) {
    let shared = std::sync::Arc::clone(shared);
    std::thread::spawn(move || {
        let api = shared.api();
        let _ = api.logout();
        api::clear_token();
        shared.api.lock().unwrap().token = None;
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_auth_logged_in(false);
                ui.set_auth_totp_state(-1);
                ui.set_auth_state_text("Signed out.".into());
                ui.set_msg_text("Signed out.".into());
                ui.set_ctl_readonly(true);
            }
        });
    });
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fn main() -> Result<(), slint::PlatformError> {
    let mut base =
        std::env::var("OPENSOLAR_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let mut fullscreen = false;
    let mut initial_view: i32 = 0;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    base = u;
                }
            }
            "--fullscreen" => fullscreen = true,
            // QA shortcut: open straight on a view by name.
            "--view" => {
                if let Some(v) = args.next() {
                    initial_view = match v.as_str() {
                        "power" => 0,
                        "energy" => 1,
                        "devices" => 2,
                        "controls" => 3,
                        "alerts" => 4,
                        "settings" => 5,
                        _ => 0,
                    };
                }
            }
            _ => {}
        }
    }
    let base = Arc::new(base.trim_end_matches('/').to_string());
    let shared = Arc::new(Shared::new(Api::new((*base).clone(), api::load_token())));
    // Current view, shared between the UI callbacks and the polling
    // thread (which only fetches history while on the Energy view).
    let view_state = Arc::new(Mutex::new(initial_view));

    let ui = AppWindow::new()?;
    ui.set_view(initial_view);
    // bound width/height pins the Window's logical size, so a later
    // maximize/resize leaves the layout at 1024x600. Set from Rust,
    // the size is free to track the real window afterwards (and the
    // .slint scale factor s follows it).
    ui.window().set_size(slint::LogicalSize::new(1024.0, 600.0));
    // LCARS sounds: off by default; the Settings toggle (LCARS only) is the
    // only way to turn them on. Sounds only play while the LCARS theme
    // is active — apply_theme keeps sound_lcars in sync.
    let sound_enabled = Arc::new(AtomicBool::new(false));
    let sound_lcars = Arc::new(AtomicBool::new(false));
    let start_theme = api::load_theme().unwrap_or_else(|| "victron".to_string());
    apply_theme(&ui, &start_theme, &sound_lcars);
    if fullscreen {
        ui.window().set_fullscreen(true);
    }

    // --- theme / sound / quit (unchanged behaviour) ---
    ui.on_select_theme({
        let ui_weak = ui.as_weak();
        let sound_enabled = std::sync::Arc::clone(&sound_enabled);
        let sound_lcars = std::sync::Arc::clone(&sound_lcars);
        move |id| {
            if let Some(ui) = ui_weak.upgrade() {
                apply_theme(&ui, &id, &sound_lcars);
                api::save_theme(&id);
                if sound_enabled.load(Ordering::Relaxed) && sound_lcars.load(Ordering::Relaxed) {
                    sound::view();
                }
            }
        }
    });
    // Energy graphs start on demo data so the first paint is never
    // empty; live history replaces them once fetched. The live args
    // are 0 here and unused: with live=false the "now" notes come
    // from the series' last point.
    apply_chart_update(
        &ui,
        &chart_update(
            &demo_series(),
            false,
            "PV today — · Load today — · Battery —".to_string(),
            0.0,
            0.0,
            0.0,
        ),
    );
    ui.on_toggle_sound({
        let ui_weak = ui.as_weak();
        let sound_enabled = std::sync::Arc::clone(&sound_enabled);
        let sound_lcars = std::sync::Arc::clone(&sound_lcars);
        move || {
            let on = !sound_enabled.load(Ordering::Relaxed);
            sound_enabled.store(on, Ordering::Relaxed);
            if on && sound_lcars.load(Ordering::Relaxed) {
                sound::blip();
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_sound_on(on);
            }
        }
    });
    ui.on_quit(|| {
        std::process::exit(0);
    });

    // --- navigation ---
    ui.on_nav({
        let shared = std::sync::Arc::clone(&shared);
        let view_state = Arc::clone(&view_state);
        let ui_weak = ui.as_weak();
        let sound_enabled = std::sync::Arc::clone(&sound_enabled);
        let sound_lcars = std::sync::Arc::clone(&sound_lcars);
        move |v| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_view(v);
                *view_state.lock().unwrap() = v;
                if sound_enabled.load(Ordering::Relaxed) && sound_lcars.load(Ordering::Relaxed) {
                    sound::view();
                }
                let w = ui.as_weak();
                match v {
                    1 => spawn_refresh_energy(&shared, w),
                    2 => spawn_refresh_devices(&shared, w),
                    3 => spawn_refresh_controls(&shared, w),
                    4 => spawn_refresh_alerts(&shared, w),
                    5 => {
                        push_settings_ui(&ui, &shared);
                        if !*shared.config_loaded.lock().unwrap() {
                            spawn_refresh_settings_data(&shared, w);
                        }
                    }
                    _ => {}
                }
            }
        }
    });

    // --- energy ---
    ui.on_en_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_energy(&shared, ui_weak.clone())
    });
    ui.on_en_refresh_forecast({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_forecast(&shared, ui_weak.clone())
    });

    // --- devices / remote ---
    ui.on_dev_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_devices(&shared, ui_weak.clone())
    });
    ui.on_dev_rotate_claim({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.rotate_claim_code() {
                    Ok(v) => set_msg(
                        &weak2,
                        format!(
                            "New claim code: {} (rotate again to replace it)",
                            js(&v, "claim_code")
                        ),
                    ),
                    Err(e) => set_msg(&weak2, format!("Rotate claim code failed: {e}")),
                }
            });
        }
    });
    ui.on_dev_tailscale({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let key = ui_weak
                .upgrade()
                .map(|u| u.get_rem_ts_key().to_string())
                .unwrap_or_default();
            if key.trim().is_empty() {
                set_msg_ui(
                    &ui_weak.upgrade().unwrap(),
                    "Enter a Tailscale auth key first.",
                );
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.tailscale_connect(&key, None) {
                    Ok(v) => set_msg(&weak2, format!("Tailscale: {}", js(&v, "message"))),
                    Err(e) => set_msg(&weak2, format!("Tailscale connect failed: {e}")),
                }
            });
        }
    });
    ui.on_dev_cloudflare({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let token = ui_weak
                .upgrade()
                .map(|u| u.get_rem_cf_token().to_string())
                .unwrap_or_default();
            if token.trim().is_empty() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Enter a Cloudflare tunnel token first.");
                }
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.cloudflare_connect(&token) {
                    Ok(v) => set_msg(&weak2, format!("Cloudflare: {}", js(&v, "message"))),
                    Err(e) => set_msg(&weak2, format!("Cloudflare connect failed: {e}")),
                }
            });
        }
    });

    // --- controls ---
    ui.on_ctl_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_controls(&shared, ui_weak.clone())
    });
    ui.on_ctl_ags({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |cmd: SharedString| {
            let cmd = cmd.to_string();
            if shared.read_only() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Read-only mode is ON — AGS commands are blocked. See Settings → Write Safety.");
                }
                return;
            }
            // Two-step: starting the generator always asks twice; stop /
            // exercise / auto run immediately (same as the web Off-Grid tab).
            if cmd == "start" {
                let armed = shared.ags_armed.lock().unwrap().clone();
                if armed.as_deref() != Some("start") {
                    *shared.ags_armed.lock().unwrap() = Some("start".to_string());
                    if let Some(u) = ui_weak.upgrade() {
                        u.set_ctl_ags_armed(true);
                        set_msg_ui(&u, "Tap START again to confirm — this will start the generator.");
                    }
                    return;
                }
                *shared.ags_armed.lock().unwrap() = None;
                if let Some(u) = ui_weak.upgrade() {
                    u.set_ctl_ags_armed(false);
                }
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.ags_command(&cmd, None) {
                    Ok(v) => {
                        set_msg(&weak2, format!("AGS: {}", js(&v, "message")));
                        spawn_refresh_controls(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("AGS command failed: {e}")),
                }
            });
        }
    });
    ui.on_ctl_row_action({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32, mode: SharedString| {
            let mode = mode.to_string();
            if shared.read_only() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Read-only mode is ON — load overrides are blocked. See Settings → Write Safety.");
                }
                return;
            }
            // Resolve the row to (kind, id) from the off-grid config.
            let (kind, id, is_dump) = {
                let st = shared.settings.lock().unwrap();
                let og = st.draft_offgrid.clone();
                let og = og.or_else(|| shared.offgrid_status.lock().unwrap().as_ref().and_then(|o| o.get("config").cloned()));
                let mut out: Option<(String, String, bool)> = None;
                if let Some(o) = og {
                    if let Some(ls) = o.get("load_shedding") {
                        let tiers = ls.get("tiers").and_then(|t| t.as_array()).cloned().unwrap_or_default();
                        let dumps = ls.get("dump_loads").and_then(|t| t.as_array()).cloned().unwrap_or_default();
                        let i = idx as usize;
                        if i < tiers.len() {
                            out = Some(("shed".to_string(), js(&tiers[i], "id").to_string(), false));
                        } else if i - tiers.len() < dumps.len() {
                            out = Some(("dump".to_string(), js(&dumps[i - tiers.len()], "id").to_string(), true));
                        }
                    }
                }
                match out {
                    Some(o) => o,
                    None => {
                        if let Some(u) = ui_weak.upgrade() {
                            set_msg_ui(&u, "Load entry not found — refresh Controls and try again.");
                        }
                        return;
                    }
                }
            };
            let daemon_mode = match (is_dump, mode.as_str()) {
                (_, "auto") => "auto",
                (false, "shed") => "shed",
                (false, "restore") => "restore",
                (true, "shed") => "force_off",
                (true, "restore") => "force_on",
                _ => "auto",
            };
            // Two-step for shedding (cutting power to a load).
            if daemon_mode == "shed" || daemon_mode == "force_off" {
                let armed = shared.load_armed.lock().unwrap().clone();
                if armed.as_ref() != Some(&(kind.clone(), id.clone())) {
                    *shared.load_armed.lock().unwrap() = Some((kind.clone(), id.clone()));
                    if let Some(u) = ui_weak.upgrade() {
                        set_msg_ui(&u, "Tap Shed again to confirm cutting power to this load.");
                    }
                    return;
                }
                *shared.load_armed.lock().unwrap() = None;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.load_override(&kind, &id, daemon_mode) {
                    Ok(v) => {
                        set_msg(&weak2, format!("Load: {}", js(&v, "message")));
                        spawn_refresh_controls(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("Load override failed: {e}")),
                }
            });
        }
    });
    ui.on_ctl_auto_toggle({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32| {
            let rules = shared.automations.lock().unwrap().clone();
            let Some(rule) = rules.get(idx as usize).cloned() else {
                return;
            };
            let id = js(&rule, "id").to_string();
            let mut toggled = rule.clone();
            toggled["enabled"] = Value::Bool(!jb(&rule, "enabled"));
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.update_automation(&id, &toggled) {
                    Ok(_) => {
                        set_msg(
                            &weak2,
                            format!("Automation {} toggled.", js(&toggled, "name")),
                        );
                        spawn_refresh_controls(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("Automation toggle failed: {e}")),
                }
            });
        }
    });
    ui.on_ctl_auto_evaluate({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.evaluate_automations() {
                    Ok(v) => {
                        let n = v
                            .get("previews")
                            .and_then(|p| p.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        set_msg(&weak2, format!("Evaluated {n} automation rule(s)."));
                    }
                    Err(e) => set_msg(&weak2, format!("Evaluate failed: {e}")),
                }
            });
        }
    });
    ui.on_ctl_ev({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |mode: SharedString| {
            let mode = mode.to_string();
            if shared.read_only() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Read-only mode is ON — EV control is blocked. See Settings → Write Safety.");
                }
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.ev_control(&mode, None) {
                    Ok(v) => {
                        set_msg(&weak2, format!("EV: {}", js(&v, "message")));
                        spawn_refresh_controls(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("EV control failed: {e}")),
                }
            });
        }
    });
    let write_fn = |dry_run_first: bool,
                    shared: std::sync::Arc<Shared>,
                    ui_weak: slint::Weak<AppWindow>| {
        move || {
            if shared.read_only() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Read-only mode is ON — setting writes are blocked. See Settings → Write Safety.");
                }
                return;
            }
            let Some(u) = ui_weak.upgrade() else { return };
            let device = u.get_ctl_w_device().to_string();
            let key = u.get_ctl_w_key().to_string();
            let value_s = u.get_ctl_w_value().to_string();
            let dry = dry_run_first || u.get_ctl_w_dryrun();
            if device.trim().is_empty() || key.trim().is_empty() {
                set_msg_ui(&u, "Enter a device id and a setting key first.");
                return;
            }
            let Ok(value) = value_s.trim().parse::<f64>() else {
                set_msg_ui(&u, "Value must be a number.");
                return;
            };
            if !dry {
                let armed = *shared.write_armed.lock().unwrap();
                if !armed {
                    *shared.write_armed.lock().unwrap() = true;
                    set_msg_ui(
                        &u,
                        "Tap Apply Write again to confirm — this writes to the inverter.",
                    );
                    return;
                }
                *shared.write_armed.lock().unwrap() = false;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.write_setting(&device, &key, value, dry) {
                    Ok(v) => {
                        let status = js(&v, "status").to_string();
                        let key = js(&v, "setting_key").to_string();
                        let message = js(&v, "message").to_string();
                        let status2 = status.clone();
                        let message2 = message.clone();
                        let weak3 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak3.upgrade() {
                                ui.set_ctl_settings_text(
                                    format!("Write {status}: {key} — {message}").into(),
                                );
                            }
                        });
                        set_msg(&weak2, format!("Write {status2}: {message2}"));
                    }
                    Err(e) => set_msg(&weak2, format!("Write failed: {e}")),
                }
            });
        }
    };
    ui.on_ctl_write_dryrun(write_fn(true, std::sync::Arc::clone(&shared), ui.as_weak()));
    ui.on_ctl_write_apply(write_fn(
        false,
        std::sync::Arc::clone(&shared),
        ui.as_weak(),
    ));
    ui.on_ctl_backup_run({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let pass = u.get_ctl_backup_pass().to_string();
            if pass.is_empty() {
                set_msg_ui(&u, "Enter the backup passphrase first.");
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.run_backup(&pass) {
                    Ok(v) => {
                        let weak3 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak3.upgrade() {
                                ui.set_ctl_backup_text(
                                    format!(
                                        "Backup: {} · {} bytes · sha256 {}",
                                        js(&v, "path"),
                                        v.get("size_bytes").and_then(|x| x.as_i64()).unwrap_or(0),
                                        js(&v, "sha256_hex"),
                                    )
                                    .into(),
                                );
                            }
                        });
                        set_msg(&weak2, "Encrypted backup written.".to_string());
                    }
                    Err(e) => set_msg(&weak2, format!("Backup failed: {e}")),
                }
            });
        }
    });

    // --- alerts ---
    ui.on_al_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_alerts(&shared, ui_weak.clone())
    });
    ui.on_al_test({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let ch = {
                let st = shared.settings.lock().unwrap();
                st.draft_config
                    .as_ref()
                    .and_then(|c| c.get("alert_channels"))
                    .and_then(|a| a.as_array())
                    .and_then(|chs| chs.iter().find(|c| jb(c, "enabled")).cloned())
            };
            let Some(mut ch) = ch else {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(
                        &u,
                        "No enabled alert channel — add one in Settings → Alerts.",
                    );
                }
                return;
            };
            // The stored token is never sent back to the UI; test without it
            // (same as the web list-level Test button).
            ch["token_or_secret"] = Value::Null;
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.test_alert_channel(&ch) {
                    Ok(v) => {
                        let ok = jb(&v, "ok");
                        set_msg(
                            &weak2,
                            if ok {
                                "Test notification delivered.".to_string()
                            } else {
                                format!("Test failed: {}", js(&v, "error"))
                            },
                        );
                    }
                    Err(e) => set_msg(&weak2, format!("Test failed: {e}")),
                }
            });
        }
    });
    ui.on_al_dispatch({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |channel: SharedString| {
            let channel = channel.to_string();
            let Some(u) = ui_weak.upgrade() else { return };
            let msg_text = u.get_al_msg_text().to_string();
            if msg_text.trim().is_empty() {
                set_msg_ui(&u, "Type the alert message first.");
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.dispatch_local_alert(&channel, "warning", &msg_text) {
                    Ok(v) => set_msg(&weak2, format!("Local alert sent: {}", js(&v, "message"))),
                    Err(e) => set_msg(&weak2, format!("Local alert failed: {e}")),
                }
            });
        }
    });
    ui.on_al_silence({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.silence_beacon() {
                    Ok(v) => set_msg(&weak2, format!("Beacon: {}", js(&v, "message"))),
                    Err(e) => set_msg(&weak2, format!("Silence failed: {e}")),
                }
            });
        }
    });

    // --- settings ---
    ui.on_set_section_sel({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |s: i32| {
            {
                let mut st = shared.settings.lock().unwrap();
                st.section = (s as usize).min(13);
                st.mode = Mode::Section;
                *shared.pending_delete.lock().unwrap() = None;
            }
            if let Some(u) = ui_weak.upgrade() {
                push_settings_ui(&u, &shared);
                if !*shared.config_loaded.lock().unwrap() {
                    spawn_refresh_settings_data(&shared, u.as_weak());
                }
            }
        }
    });
    ui.on_set_field_edited({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32, text: SharedString| {
            // Only a transport-type switch changes the field list itself;
            // rebuilding the model on every keystroke would steal focus.
            let is_transport_type = {
                let st = shared.settings.lock().unwrap();
                match &st.mode {
                    Mode::Item {
                        kind: ItemKind::Device,
                        item,
                        ..
                    } => {
                        let tt = item
                            .get("transport")
                            .map(|t| js(t, "type"))
                            .unwrap_or("modbus_tcp")
                            .to_string();
                        st::device_fields(&tt)
                            .get(idx as usize)
                            .map(|d| d.path == "transport.type")
                            .unwrap_or(false)
                    }
                    _ => false,
                }
            };
            apply_field_edit(&shared, idx as usize, &text);
            if is_transport_type {
                if let Some(u) = ui_weak.upgrade() {
                    push_settings_ui(&u, &shared);
                }
            } else if let Some(u) = ui_weak.upgrade() {
                let (dirty, unsafe_now) = {
                    let st = shared.settings.lock().unwrap();
                    let dirty = st.dirty;
                    let unsafe_now = st.section == 2
                        && st
                            .draft_config
                            .as_ref()
                            .map(|c| {
                                !jb(c, "read_only_mode")
                                    || c.get("control")
                                        .and_then(|cc| cc.get("allow_unverified_register_writes"))
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false)
                            })
                            .unwrap_or(false);
                    (dirty, unsafe_now)
                };
                u.set_set_dirty(dirty);
                u.set_set_safety_unsafe(unsafe_now);
            }
        }
    });
    ui.on_set_save({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let is_item = matches!(shared.settings.lock().unwrap().mode, Mode::Item { .. });
            if is_item {
                match commit_item(&shared) {
                    Ok(()) => {
                        if let Some(u) = ui_weak.upgrade() {
                            set_msg_ui(&u, "Entry staged — press Save to write it to the Pi.");
                            push_settings_ui(&u, &shared);
                        }
                    }
                    Err(e) => {
                        if let Some(u) = ui_weak.upgrade() {
                            set_msg_ui(&u, &e);
                        }
                    }
                }
                return;
            }
            // Safety gate: the Save button is disabled in the UI unless the
            // ack is ticked, but enforce it here too — never trust the UI.
            let (section, unsafe_now, ack) = {
                let st = shared.settings.lock().unwrap();
                let unsafe_now = st.section == 2
                    && st
                        .draft_config
                        .as_ref()
                        .map(|c| {
                            !jb(c, "read_only_mode")
                                || c.get("control")
                                    .and_then(|cc| cc.get("allow_unverified_register_writes"))
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false)
                        })
                        .unwrap_or(false);
                (
                    st.section,
                    unsafe_now,
                    ui_weak
                        .upgrade()
                        .map(|u| u.get_set_safety_ack())
                        .unwrap_or(false),
                )
            };
            if unsafe_now && !ack {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(
                        &u,
                        "Tick the acknowledgement first — this enables hardware writes.",
                    );
                }
                return;
            }
            let _ = section;
            spawn_save_settings(&shared, ui_weak.clone());
        }
    });
    ui.on_set_discard({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            {
                let mut st = shared.settings.lock().unwrap();
                if matches!(st.mode, Mode::Item { .. }) {
                    st.mode = Mode::Section;
                    if let Some(u) = ui_weak.upgrade() {
                        set_msg_ui(&u, "Edit discarded.");
                        push_settings_ui(&u, &shared);
                    }
                    return;
                }
            }
            // Drop the draft first, then reload from the daemon.
            {
                let mut st = shared.settings.lock().unwrap();
                st.draft_config = None;
                st.draft_offgrid = None;
                st.draft_plugins = None;
                st.dirty = false;
            }
            spawn_refresh_settings_data(&shared, ui_weak.clone());
            if let Some(u) = ui_weak.upgrade() {
                set_msg_ui(&u, "Reloading saved settings from the Pi…");
            }
        }
    });
    ui.on_set_row_edit({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32| {
            let (section, kind, index, item) = {
                let st = shared.settings.lock().unwrap();
                let section = st.section;
                let mut out: Option<(ItemKind, i64, Value)> = None;
                match section {
                    1 => {
                        if let Some(list) = st
                            .draft_config
                            .as_ref()
                            .and_then(|c| c.get("devices"))
                            .and_then(|d| d.as_array())
                        {
                            if let Some(d) = list.get(idx as usize) {
                                out = Some((ItemKind::Device, idx as i64, d.clone()));
                            }
                        }
                    }
                    5 => {
                        if let Some(og) = st.draft_offgrid.as_ref() {
                            let tiers = og
                                .get("load_shedding")
                                .and_then(|l| l.get("tiers"))
                                .and_then(|t| t.as_array())
                                .cloned()
                                .unwrap_or_default();
                            let dumps = og
                                .get("load_shedding")
                                .and_then(|l| l.get("dump_loads"))
                                .and_then(|t| t.as_array())
                                .cloned()
                                .unwrap_or_default();
                            let i = idx as usize;
                            if i < tiers.len() {
                                out = Some((ItemKind::Tier, i as i64, tiers[i].clone()));
                            } else if i - tiers.len() < dumps.len() {
                                out = Some((ItemKind::Dump, (i - tiers.len()) as i64, dumps[i - tiers.len()].clone()));
                            }
                        }
                    }
                    6 => {
                        if let Some(list) = st
                            .draft_config
                            .as_ref()
                            .and_then(|c| c.get("alert_channels"))
                            .and_then(|d| d.as_array())
                        {
                            if let Some(d) = list.get(idx as usize) {
                                out = Some((ItemKind::Channel, idx as i64, d.clone()));
                            }
                        }
                    }
                    11 => {
                        if let Some(u) = ui_weak.upgrade() {
                            set_msg_ui(&u, "Shipped profiles are read-only. Custom profiles are managed as files — edit their YAML in the Profile Studio below, then save as a new profile.");
                        }
                        return;
                    }
                    _ => {}
                }
                match out {
                    Some((kind, index, item)) => (section, Some(kind), Some(index), Some(item)),
                    None => (section, None, None, None),
                }
            };
            let _ = section;
            if let (Some(kind), Some(index), Some(item)) = (kind, index, item) {
                shared.settings.lock().unwrap().mode = Mode::Item { kind, index, item };
                if let Some(u) = ui_weak.upgrade() {
                    push_settings_ui(&u, &shared);
                }
            }
        }
    });
    ui.on_set_add_item({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let kind = {
                let st = shared.settings.lock().unwrap();
                match st.section {
                    1 => Some(ItemKind::Device),
                    5 => Some(ItemKind::Tier),
                    6 => Some(ItemKind::Channel),
                    _ => None,
                }
            };
            if let Some(kind) = kind {
                let item = new_default_item(&shared, kind);
                shared.settings.lock().unwrap().mode = Mode::Item {
                    kind,
                    index: -1,
                    item,
                };
                if let Some(u) = ui_weak.upgrade() {
                    push_settings_ui(&u, &shared);
                }
            }
        }
    });
    ui.on_set_row_delete({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32| {
            let (section, row) = {
                let st = shared.settings.lock().unwrap();
                (st.section, idx as usize)
            };
            // Profiles section: delete is a live API call, not a staged draft.
            if section == 11 {
                let n_shipped = shared.profiles.lock().unwrap().len();
                if row < n_shipped {
                    if let Some(u) = ui_weak.upgrade() {
                        set_msg_ui(&u, "Shipped profiles cannot be deleted.");
                    }
                    return;
                }
                let custom_idx = row - n_shipped;
                let id = shared
                    .custom_profiles
                    .lock()
                    .unwrap()
                    .get(custom_idx)
                    .map(|p| js(p, "id").to_string());
                let Some(id) = id else { return };
                let pending = *shared.pending_delete.lock().unwrap();
                if pending != Some((11, row)) {
                    *shared.pending_delete.lock().unwrap() = Some((11, row));
                    if let Some(u) = ui_weak.upgrade() {
                        set_msg_ui(
                            &u,
                            &format!(
                                "Tap Delete again to confirm removing custom profile \"{id}\"."
                            ),
                        );
                    }
                    return;
                }
                *shared.pending_delete.lock().unwrap() = None;
                let shared2 = std::sync::Arc::clone(&shared);
                let weak2 = ui_weak.clone();
                std::thread::spawn(move || {
                    let api = shared2.api();
                    match api.delete_custom_profile(&id) {
                        Ok(v) => {
                            set_msg(&weak2, format!("Profile deleted: {}", js(&v, "message")));
                            spawn_refresh_settings_data(&shared2, weak2);
                        }
                        Err(e) => set_msg(&weak2, format!("Delete failed: {e}")),
                    }
                });
                return;
            }
            let pending = *shared.pending_delete.lock().unwrap();
            if pending != Some((section, row)) {
                *shared.pending_delete.lock().unwrap() = Some((section, row));
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(
                        &u,
                        "Tap Delete again to confirm — then press Save to apply.",
                    );
                }
                return;
            }
            *shared.pending_delete.lock().unwrap() = None;
            {
                let mut st = shared.settings.lock().unwrap();
                match section {
                    1 => {
                        if let Some(list) = st
                            .draft_config
                            .as_mut()
                            .and_then(|c| c.get_mut("devices"))
                            .and_then(|d| d.as_array_mut())
                        {
                            if row < list.len() {
                                list.remove(row);
                                st.dirty = true;
                            }
                        }
                    }
                    5 => {
                        if let Some(og) = st.draft_offgrid.as_mut() {
                            let tiers_len = og
                                .get("load_shedding")
                                .and_then(|l| l.get("tiers"))
                                .and_then(|t| t.as_array())
                                .map(|a| a.len())
                                .unwrap_or(0);
                            let key = if row < tiers_len {
                                "tiers"
                            } else {
                                "dump_loads"
                            };
                            let i = if row < tiers_len {
                                row
                            } else {
                                row - tiers_len
                            };
                            if let Some(list) = og
                                .get_mut("load_shedding")
                                .and_then(|l| l.get_mut(key))
                                .and_then(|d| d.as_array_mut())
                            {
                                if i < list.len() {
                                    list.remove(i);
                                    st.dirty = true;
                                }
                            }
                        }
                    }
                    6 => {
                        if let Some(list) = st
                            .draft_config
                            .as_mut()
                            .and_then(|c| c.get_mut("alert_channels"))
                            .and_then(|d| d.as_array_mut())
                        {
                            if row < list.len() {
                                list.remove(row);
                                st.dirty = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(u) = ui_weak.upgrade() {
                set_msg_ui(&u, "Entry staged for removal — press Save to apply.");
                push_settings_ui(&u, &shared);
            }
        }
    });
    ui.on_set_row_test({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move |idx: i32| {
            let ch = {
                let st = shared.settings.lock().unwrap();
                st.draft_config
                    .as_ref()
                    .and_then(|c| c.get("alert_channels"))
                    .and_then(|a| a.as_array())
                    .and_then(|chs| chs.get(idx as usize).cloned())
            };
            let Some(mut ch) = ch else { return };
            ch["token_or_secret"] = Value::Null;
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.test_alert_channel(&ch) {
                    Ok(v) => set_msg(
                        &weak2,
                        if jb(&v, "ok") {
                            "Test notification delivered.".to_string()
                        } else {
                            format!("Test failed: {}", js(&v, "error"))
                        },
                    ),
                    Err(e) => set_msg(&weak2, format!("Test failed: {e}")),
                }
            });
        }
    });
    ui.on_set_ota_rotate({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let key = u.get_set_ota_key().to_string();
            if key.trim().len() != 64 {
                set_msg_ui(&u, "OTA key must be 64 hex characters.");
                return;
            }
            let armed = *shared.ota_armed.lock().unwrap();
            if !armed {
                *shared.ota_armed.lock().unwrap() = true;
                set_msg_ui(
                    &u,
                    "Tap Rotate OTA Key again to confirm — this replaces the signing key.",
                );
                return;
            }
            *shared.ota_armed.lock().unwrap() = false;
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.rotate_ota_key(key.trim()) {
                    Ok(v) => {
                        set_msg(&weak2, format!("OTA key rotated: {}", js(&v, "message")));
                        spawn_refresh_settings_data(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("OTA key rotation failed: {e}")),
                }
            });
        }
    });
    ui.on_set_ota_rollback({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.rollback_ota() {
                    Ok(v) => {
                        set_msg(&weak2, format!("OTA rollback: {}", js(&v, "message")));
                        spawn_refresh_settings_data(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("OTA rollback failed: {e}")),
                }
            });
        }
    });
    ui.on_set_sys_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_settings_data(&shared, ui_weak.clone())
    });
    ui.on_set_yaml_edited({
        let shared = std::sync::Arc::clone(&shared);
        move |t: SharedString| {
            *shared.yaml.lock().unwrap() = t.to_string();
        }
    });
    ui.on_set_profile_validate({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let yaml = shared.yaml.lock().unwrap().clone();
            if yaml.trim().is_empty() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Paste a profile YAML first.");
                }
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.validate_profile_yaml(&yaml) {
                    Ok(v) => set_msg(&weak2, format!("Profile YAML: {}", js(&v, "message"))),
                    Err(e) => set_msg(&weak2, format!("Validate failed: {e}")),
                }
            });
        }
    });
    ui.on_set_profile_save({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let yaml = shared.yaml.lock().unwrap().clone();
            if yaml.trim().is_empty() {
                if let Some(u) = ui_weak.upgrade() {
                    set_msg_ui(&u, "Paste a profile YAML first.");
                }
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.save_custom_profile_yaml(&yaml) {
                    Ok(v) => {
                        set_msg(&weak2, format!("Profile saved: {}", js(&v, "message")));
                        spawn_refresh_settings_data(&shared2, weak2);
                    }
                    Err(e) => set_msg(&weak2, format!("Save profile failed: {e}")),
                }
            });
        }
    });
    ui.on_set_profile_refresh({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_refresh_settings_data(&shared, ui_weak.clone())
    });

    // --- auth ---
    ui.on_auth_login({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let pass = u.get_auth_pass().to_string();
            let totp = u.get_auth_totp_code().to_string();
            if pass.is_empty() {
                set_msg_ui(&u, "Enter the Edge admin password first.");
                return;
            }
            spawn_login(&shared, ui_weak.clone(), pass, totp);
        }
    });
    ui.on_auth_logout({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || spawn_logout(&shared, ui_weak.clone())
    });
    ui.on_auth_totp_setup({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.setup_totp() {
                    Ok(v) => {
                        let weak3 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak3.upgrade() {
                                ui.set_auth_totp_secret(
                                    format!(
                                        "Secret (enter manually in your authenticator app — this display cannot show the QR code): {}",
                                        js(&v, "secret")
                                    )
                                    .into(),
                                );
                                ui.set_auth_totp_uri(js(&v, "otpauth_uri").into());
                                ui.set_msg_text(
                                    "Scan the secret above, then enter a 6-digit code to enable 2FA.".into(),
                                );
                            }
                        });
                    }
                    Err(e) => set_msg(&weak2, format!("TOTP setup failed: {e}")),
                }
            });
        }
    });
    ui.on_auth_totp_enable({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let code = u.get_auth_totp_enable_code().to_string();
            if code.trim().len() != 6 {
                set_msg_ui(&u, "Enter the 6-digit code from your authenticator app.");
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.enable_totp(code.trim()) {
                    Ok(v) => {
                        if let Some(tok) = v.get("token").and_then(|t| t.as_str()) {
                            api::save_token(tok);
                            shared2.api.lock().unwrap().token = Some(tok.to_string());
                        }
                        let weak3 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak3.upgrade() {
                                ui.set_auth_totp_state(1);
                                ui.set_auth_totp_secret("".into());
                                ui.set_auth_totp_uri("".into());
                                ui.set_auth_totp_enable_code("".into());
                                ui.set_msg_text(
                                    "Two-factor sign-in enabled for the Edge admin.".into(),
                                );
                            }
                        });
                    }
                    Err(e) => set_msg(&weak2, format!("Enable 2FA failed: {e}")),
                }
            });
        }
    });
    ui.on_auth_totp_disable({
        let shared = std::sync::Arc::clone(&shared);
        let ui_weak = ui.as_weak();
        move || {
            let Some(u) = ui_weak.upgrade() else { return };
            let pass = u.get_auth_totp_disable_pass().to_string();
            if pass.is_empty() {
                set_msg_ui(&u, "Enter the admin password to turn 2FA off.");
                return;
            }
            let shared2 = std::sync::Arc::clone(&shared);
            let weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let api = shared2.api();
                match api.disable_totp(&pass) {
                    Ok(v) => {
                        if let Some(tok) = v.get("token").and_then(|t| t.as_str()) {
                            api::save_token(tok);
                            shared2.api.lock().unwrap().token = Some(tok.to_string());
                        }
                        let weak3 = weak2.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak3.upgrade() {
                                ui.set_auth_totp_state(0);
                                ui.set_auth_totp_disable_pass("".into());
                                ui.set_msg_text("Two-factor sign-in disabled.".into());
                            }
                        });
                    }
                    Err(e) => set_msg(&weak2, format!("Disable 2FA failed: {e}")),
                }
            });
        }
    });

    // Polling thread: daemon snapshot every 3 s, push into the UI thread.
    let ui_weak = ui.as_weak();
    let poll_base = Arc::clone(&base);
    let poll_view_state = Arc::clone(&view_state);
    let poll_sound_enabled = Arc::clone(&sound_enabled);
    let poll_sound_lcars = Arc::clone(&sound_lcars);
    std::thread::spawn(move || {
        // Edge-triggered alert state: one chirp per transition.
        let mut prev_alert = (false, false, false); // (batt low, grid out, fault)
        // Last good live history: a failed fetch reuses it instead of
        // flashing back to demo data.
        let mut last_live_series: Option<HistorySeries> = None;
        loop {
        let now = Local::now();
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        if let Some(s) = fetch_sample(&poll_base) {
            // (batt_meta is built with the remain line below, so the
            // pack count fits the narrowed battery box.)
            // The right-hand box is the backup generator: Running
            // means the gen-port is producing, not the grid port.
            let gen_running = s.gen_w > 50.0;
            let gen_meta = if gen_running {
                "Running".to_string()
            } else {
                "Standby".to_string()
            };
            let pv_meta = match s.pv_today_kwh {
                Some(kwh) => format!("{:.1} kWh today", kwh),
                None => "PV array".to_string(),
            };
            let load_meta = match s.load_today_kwh {
                Some(kwh) => format!("{:.1} kWh today", kwh),
                None => "Split-phase".to_string(),
            };
            let status = format!(
                "● {} · updated {}",
                if s.live { "Live" } else { "History" },
                now.format("%H:%M:%S")
            );
            let pv_text = fmt_watts(s.pv_w);
            let load_text = fmt_watts(s.load_w);
            let batt_text = format!("{:.0}%", s.soc);
            let gen_text = fmt_watts(s.gen_w);
            let soc_frac = (s.soc.clamp(0.0, 100.0) / 100.0) as f32;
            let pv_active = s.pv_w > 20.0;
            let batt_charging = s.batt_w > 20.0;
            let batt_discharging = s.batt_w < -20.0;
            let load_active = s.load_w > 20.0;
            // Soft alert chirp on status transitions — battery low
            // (SOC < 20%), grid outage, or a new inverter fault. One
            // chirp per transition; only while sounds are on + LCARS.
            let batt_low = s.soc < 20.0;
            let grid_out = s.grid_present == Some(false);
            let fault = s.fault;
            if (batt_low && !prev_alert.0)
                || (grid_out && !prev_alert.1)
                || (fault && !prev_alert.2)
            {
                if poll_sound_enabled.load(Ordering::Relaxed)
                    && poll_sound_lcars.load(Ordering::Relaxed)
                {
                    sound::alert();
                }
            }
            prev_alert = (batt_low, grid_out, fault);
            // Warp Core extras: per-string rows, status pills, core fill.
            let max_str_w = s
                .strings
                .iter()
                .map(|(_, p, _)| *p)
                .fold(0.0f64, f64::max)
                .max(1.0);
            let mut str_texts = Vec::new();
            let mut str_fracs = Vec::new();
            for i in 0..4 {
                match s.strings.get(i) {
                    Some((label, p, v)) => {
                        str_texts.push(format!(
                            "{} · {} · {:.0} V",
                            label,
                            fmt_watts(*p),
                            v
                        ));
                        str_fracs.push((*p / max_str_w) as f32);
                    }
                    None => {
                        str_texts.push(format!("STR-0{} · —", i + 1));
                        str_fracs.push(0.0);
                    }
                }
            }
            let solar_pill = if pv_active { "GENERATING" } else { "IDLE" };
            let gen_pill = if gen_running {
                "RUNNING"
            } else {
                "STANDBY"
            };
            let batt_pill = if batt_charging {
                "CHARGING"
            } else if batt_discharging {
                "DISCHARGING"
            } else {
                "STANDBY"
            };
            // Core-box inverter stats: live value / RX-12K rating.
            // AC out is the live load power (max 11.4 kW), PV is the
            // live PV total (max 17.1 kW), battery is the live battery
            // current (max 228 A), MPPT is the live tracker count (4).
            let stat_out = format!("AC OUT {} / 11.4 kW", fmt_kw(s.load_w));
            let stat_pv = format!("PV {} / 17.1 kW", fmt_kw(s.inv_pv_w));
            let stat_batt = match s.inv_batt_a {
                Some(a) => format!("BATT {:.1} / 228 A", a.abs()),
                None => "BATT — / 228 A".to_string(),
            };
            let stat_mppt = if s.live && s.inv_mppt_count > 0 {
                format!("MPPT {} / 4", s.inv_mppt_count)
            } else {
                "MPPT — / 4".to_string()
            };
            let stat_extra = {
                let mut parts: Vec<String> = Vec::new();
                if !s.mode.is_empty() && s.mode != "—" {
                    parts.push(s.mode.clone());
                }
                if let Some(v) = s.dc_bus_v {
                    parts.push(format!("DC {:.0} V", v));
                }
                if let Some(t) = s.inv_temp_c {
                    parts.push(format!("{:.0}°C", t));
                }
                parts.join(" · ")
            };
            let core_frac = (s.load_pct.clamp(0.0, 100.0) / 100.0) as f32;
            // Narrowed battery box: remain line is just the kWh pair;
            // the pack count moves to the meta line so both fit.
            let batt_remain = match (s.batt_remaining_kwh, s.batt_full_kwh) {
                (Some(rem), Some(full)) => format!("{:.1} / {:.1} kWh", rem, full),
                _ => String::new(),
            };
            let batt_meta = format!(
                "{} · {:.1} V{}",
                fmt_watts(s.batt_w),
                s.batt_v,
                if s.batt_packs > 0 {
                    format!(" · {} packs", s.batt_packs)
                } else {
                    String::new()
                }
            );
            // Energy graphs: only fetched while on the Energy view.
            let chart = if *poll_view_state.lock().unwrap() == 1 {
                let (series, live) = match fetch_history_series(&poll_base) {
                    Some(series) => {
                        last_live_series = Some(series.clone());
                        (series, true)
                    }
                    None => match &last_live_series {
                        Some(series) => (series.clone(), true),
                        None => (demo_series(), false),
                    },
                };
                Some(chart_update(
                    &series,
                    live,
                    totals_text(&s),
                    s.pv_w / 1000.0,
                    s.load_w / 1000.0,
                    s.soc,
                ))
            } else {
                None
            };
            let weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                if let Some(c) = &chart {
                    apply_chart_update(&ui, c);
                }
                ui.set_pv_text(pv_text.into());
                ui.set_load_text(load_text.into());
                ui.set_batt_text(batt_text.into());
                ui.set_gen_text(gen_text.into());
                ui.set_soc_frac(soc_frac);
                ui.set_pv_meta(pv_meta.into());
                ui.set_load_meta(load_meta.into());
                ui.set_batt_meta(batt_meta.into());
                ui.set_gen_meta(gen_meta.into());
                ui.set_batt_remain_text(batt_remain.into());
                ui.set_solar_pill_text(solar_pill.into());
                ui.set_gen_pill_text(gen_pill.into());
                ui.set_batt_pill_text(batt_pill.into());
                ui.set_str1_text(str_texts[0].clone().into());
                ui.set_str2_text(str_texts[1].clone().into());
                ui.set_str3_text(str_texts[2].clone().into());
                ui.set_str4_text(str_texts[3].clone().into());
                ui.set_str1_frac(str_fracs[0]);
                ui.set_str2_frac(str_fracs[1]);
                ui.set_str3_frac(str_fracs[2]);
                ui.set_str4_frac(str_fracs[3]);
                ui.set_inv_name_text(s.inv_name.clone().into());
                ui.set_stat_out_text(stat_out.into());
                ui.set_stat_pv_text(stat_pv.into());
                ui.set_stat_batt_text(stat_batt.into());
                ui.set_stat_mppt_text(stat_mppt.into());
                ui.set_stat_extra_text(stat_extra.into());
                ui.set_core_frac(core_frac);
                ui.set_status_text(status.into());
                ui.set_clock_text(clock.into());
                ui.set_pv_active(pv_active);
                ui.set_batt_charging(batt_charging);
                ui.set_batt_discharging(batt_discharging);
                ui.set_gen_running(gen_running);
                ui.set_load_active(load_active);
            });
        } else {
            let clock2 = clock.clone();
            let weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_clock_text(clock2.into());
                    ui.set_status_text(
                        "Waiting for telemetry… (is the daemon running?)".into(),
                    );
                }
            });
        }
        std::thread::sleep(Duration::from_secs(3));
        }
    });

    // Slow refresh thread: view data every 30 s (best effort, auth-gated
    // calls degrade to "sign in" text when no token is present).
    {
        let shared_slow = std::sync::Arc::clone(&shared);
        let ui_slow = ui.as_weak();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(30));
            spawn_refresh_energy(&shared_slow, ui_slow.clone());
            spawn_refresh_devices(&shared_slow, ui_slow.clone());
            spawn_refresh_controls(&shared_slow, ui_slow.clone());
            spawn_refresh_alerts(&shared_slow, ui_slow.clone());
        });
    }

    // Initial loads.
    spawn_auth_status(&shared, ui.as_weak());
    spawn_refresh_energy(&shared, ui.as_weak());
    spawn_refresh_devices(&shared, ui.as_weak());
    if shared.api.lock().unwrap().token.is_some() {
        spawn_refresh_settings_data(&shared, ui.as_weak());
    }

    ui.run()
}
