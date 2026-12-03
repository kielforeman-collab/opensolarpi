//! OpenSolarPi native Pi kiosk (Slint prototype).
//!
//! Thin display client ONLY: it polls the edge daemon's HTTP API
//! (`/api/v1/history`, `/api/v1/totals` — both unauthenticated read-only
//! endpoints) and renders a Victron-style power-flow screen. It never
//! reimplements Modbus, drivers, or storage, and it never issues a write:
//! there is no auth token in this process and no write call anywhere.
//! Writes stay in the web UI behind admin auth + `read_only_mode: true`.

slint::include_modules!();

use chrono::{Local, Timelike};
use slint::Color;
use std::sync::Arc;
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

fn apply_theme(ui: &AppWindow, id: &str) {
    let t = theme(id);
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

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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
}

fn fetch_sample(base: &str) -> Option<Sample> {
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
    })
}

fn main() -> Result<(), slint::PlatformError> {
    let mut base = std::env::var("OPENSOLAR_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let mut fullscreen = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(u) = args.next() {
                    base = u;
                }
            }
            "--fullscreen" => fullscreen = true,
            _ => {}
        }
    }
    let base = Arc::new(base.trim_end_matches('/').to_string());

    let ui = AppWindow::new()?;
    apply_theme(&ui, "victron");
    if fullscreen {
        ui.window().set_fullscreen(true);
    }

    ui.on_select_theme({
        let ui_weak = ui.as_weak();
        move |id| {
            if let Some(ui) = ui_weak.upgrade() {
                apply_theme(&ui, &id);
            }
        }
    });
    ui.on_quit(|| {
        // No slint::quit() in Slint 1.19; a kiosk quit is a plain exit.
        std::process::exit(0);
    });

    // Polling thread: daemon history every 3 s, push into the UI thread.
    let ui_weak = ui.as_weak();
    let poll_base = Arc::clone(&base);
    std::thread::spawn(move || loop {
        let now = Local::now();
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        if let Some(s) = fetch_sample(&poll_base) {
            let batt_meta = format!("{} · {:.1} V", fmt_watts(s.batt_w), s.batt_v);
            let grid_meta = if s.grid_w < -20.0 {
                "Exporting".to_string()
            } else if s.grid_w > 20.0 {
                "Importing".to_string()
            } else {
                "Idle".to_string()
            };
            let pv_meta = match s.pv_today_kwh {
                Some(kwh) => format!("{:.1} kWh today", kwh),
                None => "PV array".to_string(),
            };
            let load_meta = match s.load_today_kwh {
                Some(kwh) => format!("{:.1} kWh today", kwh),
                None => "Split-phase".to_string(),
            };
            let status = format!("● History · updated {}", now.format("%H:%M:%S"));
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
            let weak = ui_weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                ui.set_pv_text(pv_text.into());
                ui.set_load_text(load_text.into());
                ui.set_batt_text(batt_text.into());
                ui.set_grid_text(grid_text.into());
                ui.set_soc_frac(soc_frac);
                ui.set_pv_meta(pv_meta.into());
                ui.set_load_meta(load_meta.into());
                ui.set_batt_meta(batt_meta.into());
                ui.set_grid_meta(grid_meta.into());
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
    });

    ui.run()
}
