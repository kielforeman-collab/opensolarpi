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

mod sound;

use chrono::{Local, Timelike};
use slint::Color;
use std::sync::Arc;
use std::sync::Mutex;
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
const PLOT_H: f64 = 66.0;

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

fn chart_update(series: &HistorySeries, live: bool, totals: String, soc_fallback: f64) -> ChartUpdate {
    let pv: Vec<f64> = series.iter().map(|p| p.0).collect();
    let load: Vec<f64> = series.iter().map(|p| p.1).collect();
    let soc: Vec<f64> = series.iter().map(|p| p.2).collect();
    let pv_max = pv.iter().fold(0.0f64, |a, &b| a.max(b));
    let load_max = load.iter().fold(0.0f64, |a, &b| a.max(b));
    let pv_now = pv.last().copied().unwrap_or(0.0);
    let load_now = load.last().copied().unwrap_or(0.0);
    let soc_now = soc.last().copied().unwrap_or(soc_fallback);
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
    grid_w: f64,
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
            grid_w: f("grid_power_w"),
            soc: f("battery_soc_pct"),
            batt_v: f("battery_voltage_v"),
            pv_today_kwh: t
                .get("pv_energy_today_kwh")
                .and_then(|v| v.as_f64()),
            load_today_kwh: t
                .get("load_energy_today_kwh")
                .and_then(|v| v.as_f64()),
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
        grid_w: f("grid_w"),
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

fn main() -> Result<(), slint::PlatformError> {
    let mut base = std::env::var("OPENSOLAR_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let mut fullscreen = false;
    let mut initial_view = "power".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    base = u;
                }
            }
            "--fullscreen" => fullscreen = true,
            // QA shortcut: open straight on the graphs or settings.
            "--view" => {
                if let Some(v) = args.next() {
                    if v == "energy" || v == "settings" {
                        initial_view = v.to_string();
                    }
                }
            }
            _ => {}
        }
    }
    let base = Arc::new(base.trim_end_matches('/').to_string());
    // Current view, shared between the UI callbacks and the polling
    // thread (which only fetches history while on the Energy view).
    let view_state = Arc::new(Mutex::new(initial_view.clone()));

    let ui = AppWindow::new()?;
    ui.set_view(initial_view.clone().into());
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
    apply_theme(&ui, "victron", &sound_lcars);
    if fullscreen {
        ui.window().set_fullscreen(true);
    }

    ui.on_select_theme({
        let ui_weak = ui.as_weak();
        let sound_enabled = Arc::clone(&sound_enabled);
        let sound_lcars = Arc::clone(&sound_lcars);
        move |id| {
            if let Some(ui) = ui_weak.upgrade() {
                apply_theme(&ui, &id, &sound_lcars);
                if sound_enabled.load(Ordering::Relaxed)
                    && sound_lcars.load(Ordering::Relaxed)
                {
                    // Theme change is a view change: two-note chirp.
                    sound::view();
                }
            }
        }
    });
    ui.on_select_view({
        let ui_weak = ui.as_weak();
        let view_state = Arc::clone(&view_state);
        move |id| {
            *view_state.lock().unwrap() = id.to_string();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_view(id.into());
            }
        }
    });
    // Energy graphs start on demo data so the first paint is never
    // empty; live history replaces them once fetched.
    apply_chart_update(
        &ui,
        &chart_update(
            &demo_series(),
            false,
            "PV today — · Load today — · Battery —".to_string(),
            0.0,
        ),
    );
    ui.on_toggle_sound({
        let ui_weak = ui.as_weak();
        let sound_enabled = Arc::clone(&sound_enabled);
        let sound_lcars = Arc::clone(&sound_lcars);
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
        // No slint::quit() in Slint 1.19; a kiosk quit is a plain exit.
        std::process::exit(0);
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
            let grid_meta = if s.grid_w > 20.0 {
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
            let grid_text = fmt_watts(s.grid_w.abs());
            let soc_frac = (s.soc.clamp(0.0, 100.0) / 100.0) as f32;
            let pv_active = s.pv_w > 20.0;
            let batt_charging = s.batt_w > 20.0;
            let batt_discharging = s.batt_w < -20.0;
            let grid_importing = s.grid_w > 20.0;
            let grid_exporting = s.grid_w < -20.0;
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
            let grid_pill = if grid_importing {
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
            let chart = if *poll_view_state.lock().unwrap() == "energy" {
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
                Some(chart_update(&series, live, totals_text(&s), s.soc))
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
                ui.set_grid_text(grid_text.into());
                ui.set_soc_frac(soc_frac);
                ui.set_pv_meta(pv_meta.into());
                ui.set_load_meta(load_meta.into());
                ui.set_batt_meta(batt_meta.into());
                ui.set_grid_meta(grid_meta.into());
                ui.set_batt_remain_text(batt_remain.into());
                ui.set_solar_pill_text(solar_pill.into());
                ui.set_grid_pill_text(grid_pill.into());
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
                ui.set_grid_importing(grid_importing);
                ui.set_grid_exporting(grid_exporting);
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

    ui.run()
}
