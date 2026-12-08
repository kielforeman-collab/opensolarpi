//! AGC wireframe screens: static green-on-black layouts, no animations.
//!
//! Layout rules (Dec 8, 2026 — fixing the preview defects, not carrying
//! them over):
//! - Title bar must not overflow at 1280 px: the right-hand pills are
//!   measured from their text and right-aligned; the grid pylon sits
//!   centred over the inverter column, clear of SYSTEM NOMINAL.
//! - No SAMPLE DATA badge anywhere.
//! - SYSTEM NOMINAL sits on the right, CPU temp is in the title bar.
//! - Every screen fits 1280x800: content area is y 80..784. The
//!   framebuffer records any clipped draw, and the host renderer asserts
//!   no screen clips.

use crate::fb::{Fb, DIM, GREEN};
use crate::font;
use open_solar_esp32_model as m;

pub const TITLE_H: i32 = 64;
pub const CONTENT_TOP: i32 = 80;
pub const CONTENT_BOTTOM: i32 = 784;
pub const MARGIN: i32 = 16;
pub const RIGHT: i32 = 1264;

/// The eight AGC screens. Order is the menu order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgcScreen {
    Flow,
    Battery,
    Solar,
    Generator,
    HomeLoad,
    Inverter,
    Network,
    Settings,
}

impl AgcScreen {
    pub const ALL: [AgcScreen; 8] = [
        AgcScreen::Flow,
        AgcScreen::Battery,
        AgcScreen::Solar,
        AgcScreen::Generator,
        AgcScreen::HomeLoad,
        AgcScreen::Inverter,
        AgcScreen::Network,
        AgcScreen::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            AgcScreen::Flow => "POWER FLOW",
            AgcScreen::Battery => "BATTERY",
            AgcScreen::Solar => "SOLAR",
            AgcScreen::Generator => "GENERATOR",
            AgcScreen::HomeLoad => "HOME LOAD",
            AgcScreen::Inverter => "INVERTER",
            AgcScreen::Network => "NETWORK",
            AgcScreen::Settings => "SETTINGS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    OpenMenu,
    CloseMenu,
    Goto(AgcScreen),
    Back,
    ToggleSound,
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Right-hand title pills, laid out from measured text widths and
/// right-aligned so the bar can never overflow. Shared by render and
/// hit-testing so the tap targets match what is drawn.
pub struct Pills {
    pub nominal: Rect,
    pub cpu: Rect,
    pub sound: Rect,
}

fn pill_w(text: &str, extra: i32) -> i32 {
    font::text_width(text, 2) as i32 + 32 + extra
}

pub fn title_pills(state: &m::SystemState) -> Pills {
    let cpu_txt = match (state.cpu_temp_c, state.cpu_pct) {
        (Some(t), p) => format!("CPU {:.0}° {:>2}%", t, p),
        (None, p) => format!("CPU -- {:>2}%", p),
    };
    let sound_txt = if state.sound_on { "SOUND: ON" } else { "SOUND: OFF" };
    let w_nom = pill_w("SYSTEM NOMINAL", 26);
    let w_cpu = pill_w(&cpu_txt, 0);
    let w_snd = pill_w(sound_txt, 0);
    let gap = 12;
    let total = w_nom + w_cpu + w_snd + 2 * gap;
    let mut x = RIGHT - total;
    let nominal = Rect {
        x,
        y: 12,
        w: w_nom,
        h: 40,
    };
    x += w_nom + gap;
    let cpu = Rect {
        x,
        y: 12,
        w: w_cpu,
        h: 40,
    };
    x += w_cpu + gap;
    let sound = Rect {
        x,
        y: 12,
        w: w_snd,
        h: 40,
    };
    Pills {
        nominal,
        cpu,
        sound,
    }
}

/// Grid pylon icon, centred over the inverter column (x 404..876).
fn draw_pylon(fb: &mut Fb, cx: i32, grid_on: bool) {
    let c = if grid_on { GREEN } else { DIM };
    // Two legs from the top point down to the base, one crossbar.
    fb.line(cx - 14, 56, cx, 12, c, true);
    fb.line(cx + 14, 56, cx, 12, c, true);
    fb.hline(cx - 10, cx + 10, 34, c);
    fb.hline(cx - 10, cx + 10, 35, c);
    fb.hline(cx - 14, cx + 14, 56, c);
    fb.hline(cx - 14, cx + 14, 57, c);
}

pub fn render_title(fb: &mut Fb, state: &m::SystemState) {
    // Hamburger.
    fb.rect(MARGIN, 8, 56, 48, GREEN);
    for y in [22, 31, 40] {
        fb.hline(28, 60, y, GREEN);
        fb.hline(28, 60, y + 1, GREEN);
    }
    fb.text(88, 25, "OPENSOLARPI ESP32", 2, GREEN);
    fb.text(300, 25, &state.clock_hhmm, 2, GREEN);
    // Pylon centred over the inverter column (404..876 -> centre 640).
    draw_pylon(fb, 640, state.grid_on);

    let pills = title_pills(state);
    // SYSTEM NOMINAL, with the status dot.
    fb.rect(pills.nominal.x, pills.nominal.y, pills.nominal.w, pills.nominal.h, GREEN);
    fb.disc(pills.nominal.x + 22, 32, 5, GREEN);
    fb.text(pills.nominal.x + 34, 25, "SYSTEM NOMINAL", 2, GREEN);
    // CPU temp + load.
    fb.rect(pills.cpu.x, pills.cpu.y, pills.cpu.w, pills.cpu.h, GREEN);
    let cpu_txt = match (state.cpu_temp_c, state.cpu_pct) {
        (Some(t), p) => format!("CPU {:.0}° {:>2}%", t, p),
        (None, p) => format!("CPU -- {:>2}%", p),
    };
    fb.text(pills.cpu.x + 16, 25, &cpu_txt, 2, GREEN);
    // Sound pill.
    fb.rect(pills.sound.x, pills.sound.y, pills.sound.w, pills.sound.h, GREEN);
    fb.text(
        pills.sound.x + 16,
        25,
        if state.sound_on { "SOUND: ON" } else { "SOUND: OFF" },
        2,
        GREEN,
    );
    // Title-bar bottom border.
    fb.hline(0, 1279, 62, GREEN);
    fb.hline(0, 1279, 63, GREEN);
}

/// Sub-screen header: BACK box + 2x title. Returns the BACK rect.
fn render_sub_header(fb: &mut Fb, title: &str) -> Rect {
    let back = Rect {
        x: MARGIN,
        y: 88,
        w: 104,
        h: 48,
    };
    fb.rect(back.x, back.y, back.w, back.h, GREEN);
    fb.text_center(back.x + back.w / 2, 103, "< BACK", 2, GREEN);
    fb.text(136, 101, title, 2, GREEN);
    fb.hline(MARGIN, RIGHT, 152, GREEN);
    fb.hline(MARGIN, RIGHT, 153, GREEN);
    back
}

fn opt1(v: Option<f32>, f: impl Fn(f32) -> String) -> String {
    match v {
        Some(x) => f(x),
        None => "--".to_string(),
    }
}

/// Sun icon: disc + 8 rays.
fn draw_sun(fb: &mut Fb, cx: i32, cy: i32) {
    fb.disc(cx, cy, 5, GREEN);
    for (dx, dy) in [
        (0, -11),
        (8, -8),
        (11, 0),
        (8, 8),
        (0, 11),
        (-8, 8),
        (-11, 0),
        (-8, -8),
    ] {
        fb.line(cx, cy, cx + dx, cy + dy, GREEN, false);
    }
}

/// Map a value into a polyline inside `r`, y inverted (higher = higher).
fn chart_points(vals: &[f32], max: f32, r: Rect) -> Vec<(i32, i32)> {
    let n = vals.len();
    if n < 2 {
        return Vec::new();
    }
    vals.iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = r.x + (i as i32 * (r.w - 1) / (n as i32 - 1));
            let f = (v / max).clamp(0.0, 1.0);
            let y = r.y + r.h - 1 - (f * (r.h - 1) as f32) as i32;
            (x, y)
        })
        .collect()
}

fn gen_curve_points(r: Rect) -> Vec<(i32, i32)> {
    let pts: Vec<(i32, i32)> = m::GEN_CURVE_POINTS
        .iter()
        .map(|&(x, y)| {
            let px = r.x + (x * r.w as f32 / m::GEN_CURVE_VIEWBOX.0) as i32;
            let py = r.y + r.h - 1 - (y * r.h as f32 / m::GEN_CURVE_VIEWBOX.1) as i32;
            (px, py)
        })
        .collect();
    pts
}

// ---------------------------------------------------------------------------
// Power Flow
// ---------------------------------------------------------------------------

const COL_L_X: i32 = 16;
const COL_L_W: i32 = 364;
const COL_M_X: i32 = 404;
const COL_M_W: i32 = 472;
const COL_R_X: i32 = 900;
const COL_R_W: i32 = 364;

fn render_flow(fb: &mut Fb, s: &m::SystemState) {
    // --- Solar card ---
    fb.rect(COL_L_X, 80, COL_L_W, 468, GREEN);
    draw_sun(fb, 44, 108);
    fb.text(64, 100, "SOLAR", 3, GREEN);
    fb.text_right(364, 102, "PV ARRAY", 1, DIM);
    let solar = s.solar_kw.unwrap_or(0.0);
    fb.text(32, 140, &format!("{:.2}", solar), 4, GREEN);
    fb.text(32 + 4 * 24 + 8, 152, "KW", 2, GREEN);
    let rows_y = [216, 276, 336, 396];
    for (i, y) in rows_y.iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.text(32, y + 4, &format!("STRING {}", i + 1), 1, GREEN);
        fb.bar(120, *y, 160, 16, st.kw / 2.0, GREEN);
        fb.text_right(364, y + 2, &format!("{:.2} KW", st.kw), 2, GREEN);
    }
    fb.text(32, 468, &format!("TODAY {:.1} KWH", s.solar_today_kwh.unwrap_or(0.0)), 1, DIM);
    fb.text(32, 490, "MPPT 1 + 2 ACTIVE", 1, DIM);

    // --- Generator card ---
    fb.rect(COL_L_X, 564, COL_L_W, 220, GREEN);
    fb.text(32, 584, "GENERATOR", 3, GREEN);
    fb.text_right(364, 588, &s.gen_status().to_uppercase(), 2, GREEN);
    let curve = gen_curve_points(Rect {
        x: 32,
        y: 636,
        w: 332,
        h: 76,
    });
    fb.polyline(&curve, GREEN);
    fb.text(32, 732, &format!("LAST RUN: {} · 1 H 24 MIN", s.gen_last_run.to_uppercase()), 1, DIM);
    fb.text(
        32,
        754,
        &format!("STARTS: {} · RUNTIME: {} H · LOCKED", s.gen_starts, s.gen_runtime_h),
        1,
        DIM,
    );

    // --- Inverter card ---
    fb.rect(COL_M_X, 80, COL_M_W, 704, GREEN);
    fb.text(420, 96, "INVERTER · OFF-GRID MODE · 12 KW", 1, DIM);
    fb.text(420, 120, "RX-12K", 4, GREEN);
    fb.text_right(860, 126, "MPPT", 3, GREEN);
    fb.hline(420, 860, 168, GREEN);
    fb.hline(420, 860, 169, GREEN);
    let inv_rows_y = [184, 316, 448, 580];
    for (i, y) in inv_rows_y.iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.text(420, y + 8, &format!("STRING {}", i + 1), 2, GREEN);
        fb.bar(420, y + 44, 280, 14, st.kw / 2.0, GREEN);
        fb.text_right(860, y + 8, &format!("{:.0} V", st.volts), 3, GREEN);
        if i < 3 {
            fb.hline(420, 860, y + 116, DIM);
        }
    }
    fb.text(
        420,
        736,
        &format!(
            "AC {} · {} · INV {}",
            opt1(s.ac_v, |v| format!("{:.1} V", v)),
            opt1(s.ac_hz, |v| format!("{:.1} HZ", v)),
            opt1(s.inv_temp_c, |v| format!("{:.0}C", v)),
        ),
        1,
        DIM,
    );

    // --- Battery card ---
    fb.rect(COL_R_X, 80, COL_R_W, 468, GREEN);
    fb.text(916, 96, "BATTERY", 3, GREEN);
    fb.text_right(1248, 100, "10 X RX-LFP48100", 1, DIM);
    fb.text(916, 140, &format!("{:.0}", s.batt_soc.unwrap_or(0.0)), 4, GREEN);
    fb.text(916 + 2 * 24 + 8, 152, "%", 2, GREEN);
    fb.text_right(1248, 146, &format!("{:.1} V", s.batt_v.unwrap_or(0.0)), 3, GREEN);
    fb.text_right(1248, 178, "NOMINAL", 1, DIM);
    fb.bar(916, 208, 332, 16, s.batt_soc.unwrap_or(0.0) / 100.0, GREEN);
    fb.text(916, 240, "PACKS · VOLTAGE OFF NOMINAL", 1, GREEN);
    fb.text(916, 262, "< UNDER · NOMINAL · OVER >", 1, DIM);
    // Two aligned columns of 5 pack mini-bars (the preview staggered them).
    let pack_rows_y = [296, 330, 364, 398, 432];
    for row in 0..5 {
        for col in 0..2 {
            let i = col * 5 + row;
            let p = s.packs[i].unwrap_or(m::Pack {
                soc: 0.0,
                volts: 53.0,
                temp_c: 0.0,
                cycles: 0,
            });
            let lx = if col == 0 { 916 } else { 1108 };
            let bx = if col == 0 { 952 } else { 1144 };
            fb.text(lx, pack_rows_y[row] + 2, &format!("P{}", i + 1), 1, GREEN);
            fb.dev_bar(bx, pack_rows_y[row], 96, 14, p.deviation_v() / 0.5, p.deviation() == 0);
        }
    }
    fb.text(
        916,
        480,
        &format!(
            "{:.1} KWH BANK · {:+.2} KW",
            s.batt_kwh.unwrap_or(0.0),
            s.batt_kw.unwrap_or(0.0)
        ),
        1,
        DIM,
    );
    fb.text(
        916,
        502,
        &format!("CHARGING · {:.1} V", s.batt_v.unwrap_or(0.0)),
        1,
        DIM,
    );

    // --- Home Load card ---
    fb.rect(COL_R_X, 564, COL_R_W, 220, GREEN);
    fb.text(916, 584, "HOME LOAD", 3, GREEN);
    fb.text_right(1248, 588, "HOUSE", 1, DIM);
    if let Some(curve) = &s.load_curve {
        // Downsample 288 points to ~96 for the mini graph.
        let step = 3;
        let vals: Vec<f32> = curve.iter().step_by(step).copied().collect();
        let pts = chart_points(
            &vals,
            8.0,
            Rect {
                x: 916,
                y: 636,
                w: 332,
                h: 80,
            },
        );
        fb.polyline(&pts, GREEN);
    }
    fb.text(
        916,
        732,
        &format!(
            "TODAY {:.1} KWH · PEAK {:.1} KW",
            s.load_today_kwh.unwrap_or(0.0),
            s.load_peak_kw.unwrap_or(0.0)
        ),
        1,
        DIM,
    );
    fb.text(916, 754, "00  06  12  18  NOW", 1, DIM);
}

// ---------------------------------------------------------------------------
// Sub-screens
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(
        fb,
        "BATTERY BANK · 10 X RUIXU RX-LFP48100 · 51.2 KWH · 1000 AH AT 51.2 V",
    );
    let stats = [
        ("STATE OF CHARGE", format!("{:.0} %", s.batt_soc.unwrap_or(0.0))),
        ("BANK VOLTAGE", format!("{:.1} V", s.batt_v.unwrap_or(0.0))),
        (
            "CHARGE CURRENT",
            match (s.batt_kw, s.batt_v) {
                (Some(kw), Some(v)) if v > 0.0 => format!("{:+.0} A", kw * 1000.0 / v),
                _ => "-- A".to_string(),
            },
        ),
        ("ENERGY REMAINING", format!("{:.1} KWH", s.batt_kwh.unwrap_or(0.0))),
    ];
    for (i, (label, val)) in stats.iter().enumerate() {
        let x = 16 + i as i32 * 314;
        fb.rect(x, 168, 302, 124, GREEN);
        fb.text(x + 12, 184, label, 1, DIM);
        fb.text(x + 12, 210, val, 3, GREEN);
    }
    for row in 0..2 {
        for col in 0..5 {
            let i = row * 5 + col;
            let x = 16 + col as i32 * 252;
            let y = 308 + row as i32 * 232;
            let p = s.packs[i].unwrap_or(m::Pack {
                soc: 0.0,
                volts: 0.0,
                temp_c: 0.0,
                cycles: 0,
            });
            fb.rect(x, y, 240, 216, GREEN);
            fb.text(x + 12, y + 12, &format!("PACK {}", i + 1), 2, GREEN);
            fb.text_right(x + 228, y + 12, &format!("{:.0} %", p.soc), 3, GREEN);
            fb.bar(x + 12, y + 52, 216, 16, p.soc / 100.0, GREEN);
            fb.text(x + 12, y + 84, &format!("{:.1} V · {:.0} C", p.volts, p.temp_c), 1, GREEN);
            fb.text(
                x + 12,
                y + 106,
                &format!(
                    "{} CYCLES · {}",
                    p.cycles,
                    match p.deviation() {
                        -1 => "UNDER",
                        1 => "OVER",
                        _ => "NOMINAL",
                    }
                ),
                1,
                GREEN,
            );
        }
    }
}

fn render_solar(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(
        fb,
        &format!(
            "SOLAR ARRAY · 4 STRINGS · 2 MPPT · TOTAL {:.2} KW",
            s.solar_kw.unwrap_or(0.0)
        ),
    );
    for (i, (cx, cy)) in [(16, 168), (652, 168), (16, 480), (652, 480)].iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.rect(*cx, *cy, 612, 296, GREEN);
        fb.text(*cx + 16, *cy + 16, &format!("STRING {} · MPPT {}", i + 1, st.mppt), 2, GREEN);
        fb.text(*cx + 16, *cy + 64, &format!("{:.2}", st.kw), 4, GREEN);
        fb.text(*cx + 16 + 4 * 24 + 8, *cy + 76, "KW", 2, GREEN);
        fb.bar(*cx + 16, *cy + 120, 300, 16, st.kw / 2.0, GREEN);
        fb.text(
            *cx + 16,
            *cy + 160,
            &format!("{:.0} V · {:.1} A", st.volts, st.amps),
            2,
            GREEN,
        );
        fb.text(
            *cx + 16,
            *cy + 200,
            &format!("TODAY {:.1} KWH", s.solar_today_kwh.unwrap_or(0.0) / 4.0),
            1,
            DIM,
        );
    }
}

fn render_generator(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(fb, "GENERATOR · STANDBY · LOCKED");
    fb.rect(16, 168, 612, 200, GREEN);
    fb.text(32, 184, "STATUS", 1, DIM);
    fb.text(32, 210, &s.gen_status().to_uppercase(), 3, GREEN);
    fb.text(32, 260, "START/STOP LOCKED UNTIL MODBUS VERIFIED", 1, DIM);
    fb.text(32, 282, "AUTO-START IS A DISPLAY-ONLY SETTING WHILE LOCKED", 1, DIM);
    fb.rect(652, 168, 612, 200, GREEN);
    fb.text(668, 184, "SETTINGS", 1, DIM);
    fb.text(668, 210, &format!("START AT {} %", s.gen.start_soc), 2, GREEN);
    fb.text(668, 244, &format!("STOP AT {} %", s.gen.stop_soc), 2, GREEN);
    fb.text(668, 278, &format!("MIN RUNTIME {} H", s.gen.min_run_h), 2, GREEN);
    fb.text(668, 312, &format!("AUTO-START {}", if s.gen.auto_start { "ON" } else { "OFF" }), 2, GREEN);
    fb.rect(16, 384, 1248, 180, GREEN);
    fb.text(32, 400, "OUTPUT CURVE", 1, DIM);
    let curve = gen_curve_points(Rect {
        x: 32,
        y: 424,
        w: 1216,
        h: 120,
    });
    fb.polyline(&curve, GREEN);
    fb.rect(16, 580, 1248, 196, GREEN);
    fb.text(32, 596, "RUNTIME", 1, DIM);
    fb.text(
        32,
        622,
        &format!(
            "{} H TOTAL · {} STARTS · LAST RUN {} · 1 H 24 MIN",
            s.gen_runtime_h,
            s.gen_starts,
            s.gen_last_run.to_uppercase()
        ),
        2,
        GREEN,
    );
    fb.text(32, 700, "GENERATOR VOLTAGE SHOWN WHEN RUNNING", 1, DIM);
    fb.text(32, 722, &opt1(s.gen_v, |v| format!("{:.0} V AC", v)), 2, GREEN);
}

fn render_home_load(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(fb, "HOME LOAD · HOUSE · 24 HOUR");
    fb.rect(16, 168, 1248, 420, GREEN);
    fb.text(32, 184, "LOAD CURVE · 5-MIN SAMPLES · 288 POINTS", 1, DIM);
    if let Some(curve) = &s.load_curve {
        let vals: Vec<f32> = curve.iter().step_by(3).copied().collect();
        let pts = chart_points(
            &vals,
            8.0,
            Rect {
                x: 32,
                y: 216,
                w: 1216,
                h: 340,
            },
        );
        fb.polyline(&pts, GREEN);
    }
    fb.text(32, 566, "00      06      12      18      NOW", 1, DIM);
    let stats = [
        ("NOW", format!("{:.2} KW", s.load_kw.unwrap_or(0.0))),
        ("TODAY", format!("{:.1} KWH", s.load_today_kwh.unwrap_or(0.0))),
        ("PEAK", format!("{:.1} KW", s.load_peak_kw.unwrap_or(0.0))),
        ("AVERAGE", format!("{:.2} KW", s.load_avg_kw.unwrap_or(0.0))),
    ];
    for (i, (label, val)) in stats.iter().enumerate() {
        let x = 16 + i as i32 * 314;
        fb.rect(x, 604, 302, 172, GREEN);
        fb.text(x + 12, 620, label, 1, DIM);
        fb.text(x + 12, 646, val, 3, GREEN);
    }
}

fn render_inverter(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(fb, "INVERTER · RX-12K · OFF-GRID MODE");
    fb.rect(16, 168, 612, 296, GREEN);
    fb.text(32, 184, "RX-12K", 4, GREEN);
    fb.text(32, 240, "SAJ H2 FAMILY · 12 KW", 1, DIM);
    fb.text(32, 280, &format!("AC {}", opt1(s.ac_v, |v| format!("{:.1} V", v))), 2, GREEN);
    fb.text(32, 314, &opt1(s.ac_hz, |v| format!("{:.1} HZ", v)), 2, GREEN);
    fb.text(32, 348, &format!("TEMP {}", opt1(s.inv_temp_c, |v| format!("{:.0}C", v))), 2, GREEN);
    fb.text(32, 392, &format!("MODE {}", if s.grid_on { "GRID-TIED" } else { "OFF-GRID" }), 2, GREEN);
    fb.rect(652, 168, 612, 296, GREEN);
    fb.text(668, 184, "MPPT", 3, GREEN);
    for (i, y) in [240, 296, 352, 408].iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.text(668, *y, &format!("STRING {} · MPPT {}", i + 1, st.mppt), 1, GREEN);
        fb.text_right(1248, *y, &format!("{:.0} V · {:.2} KW · {:.1} A", st.volts, st.kw, st.amps), 2, GREEN);
    }
    fb.rect(16, 480, 1248, 296, GREEN);
    fb.text(32, 496, "POWER FLOW", 1, DIM);
    fb.text(32, 522, &format!("SOLAR {:.2} KW IN", s.solar_kw.unwrap_or(0.0)), 2, GREEN);
    fb.text(32, 556, &format!("BATTERY {:+.2} KW", s.batt_kw.unwrap_or(0.0)), 2, GREEN);
    fb.text(32, 590, &format!("HOME {:.2} KW OUT", s.load_kw.unwrap_or(0.0)), 2, GREEN);
    fb.text(32, 624, &format!("GENERATOR {:.2} KW", s.gen_kw.unwrap_or(0.0)), 2, GREEN);
    fb.text(32, 668, "ALL POWER FLOWS THROUGH THE INVERTER", 1, DIM);
    fb.text(32, 690, "DC FROM BATTERY BECOMES AC FOR THE HOME", 1, DIM);
}

fn render_network(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(fb, "NETWORK · ETHERNET 100 MBPS");
    let rows: Vec<(String, String)> = vec![
        ("LINK".to_string(), if s.link_up { "UP".into() } else { "DOWN".into() }),
        (
            "CURRENT IP".to_string(),
            s.current_ip.map(m::fmt_ip).unwrap_or_else(|| "--".to_string()),
        ),
        ("DHCP".to_string(), if s.net.dhcp { "ON".into() } else { "OFF".into() }),
        ("STATIC IP".to_string(), m::fmt_ip(s.net.ip)),
        ("MASK".to_string(), m::fmt_ip(s.net.mask)),
        ("GATEWAY".to_string(), m::fmt_ip(s.net.gateway)),
        ("DNS".to_string(), m::fmt_ip(s.net.dns)),
    ];
    for (i, (k, v)) in rows.iter().enumerate() {
        let y = 168 + i as i32 * 64;
        fb.rect(16, y, 1248, 56, GREEN);
        fb.text(32, y + 18, k, 2, DIM);
        fb.text_right(1248, y + 18, v, 2, GREEN);
    }
    fb.text(16, 640, "STATIC FIELDS UNLOCK WHEN DHCP IS OFF", 1, DIM);
    fb.text(16, 664, "ON-SCREEN KEYPAD EDITS THE STATIC FIELDS", 1, DIM);
}

fn render_settings(fb: &mut Fb, s: &m::SystemState) {
    render_sub_header(fb, "SETTINGS");
    let rows: Vec<(String, String)> = vec![
        ("SYSTEM".to_string(), "OPENSOLARPI ESP32 · AGC VARIANT".into()),
        ("DEVICES".to_string(), "RX-12K · 10 X RX-LFP48100".into()),
        ("POWER".to_string(), "OFF-GRID · 12 KW · 51.2 KWH".into()),
        ("SAFETY".to_string(), format!("GENERATOR {}", if s.gen_locked { "LOCKED" } else { "UNLOCKED" })),
        ("ALERTS".to_string(), "STALE DATA 5 S · WATCHDOG ON".into()),
        ("CONNECTIONS".to_string(), "ETHERNET · MODBUS RS485".into()),
        ("DISPLAY".to_string(), "AGC GREEN WIRE FRAME · STATIC".into()),
        ("SECURITY".to_string(), "NO PASSWORD · TAILSCALE ONLY".into()),
        ("SOUND".to_string(), if s.sound_on { "ON".into() } else { "OFF".into() }),
        (
            "CPU".to_string(),
            format!(
                "{} · {}%",
                opt1(s.cpu_temp_c, |v| format!("{:.0}°", v)),
                s.cpu_pct
            ),
        ),
    ];
    for (i, (k, v)) in rows.iter().enumerate() {
        let y = 168 + i as i32 * 60;
        if y + 52 > CONTENT_BOTTOM {
            break;
        }
        fb.rect(16, y, 1248, 52, GREEN);
        fb.text(32, y + 16, k, 2, GREEN);
        fb.text_right(1248, y + 16, v, 2, GREEN);
    }
}

/// Hamburger menu overlay: lists all eight screens.
fn render_menu(fb: &mut Fb, current: AgcScreen) {
    fb.fill_rect(0, 0, 1280, 800, 0x0000);
    fb.text(16, 24, "MENU", 4, GREEN);
    fb.rect(1100, 16, 164, 48, GREEN);
    fb.text_center(1182, 31, "X CLOSE", 2, GREEN);
    for (i, sc) in AgcScreen::ALL.iter().enumerate() {
        let y = 96 + i as i32 * 72;
        fb.rect(16, y, 1248, 60, GREEN);
        let marker = if *sc == current { "> " } else { "  " };
        fb.text(32, y + 18, &format!("{}{}", marker, sc.title()), 2, GREEN);
        fb.text_right(1248, y + 18, &format!("{}", i + 1), 2, DIM);
    }
    fb.text(16, 688, "TAP A ROW TO OPEN · TAP X TO CLOSE", 1, DIM);
}

pub fn render(fb: &mut Fb, s: &m::SystemState, screen: AgcScreen, menu_open: bool) {
    fb.clear();
    render_title(fb, s);
    if menu_open {
        render_menu(fb, screen);
        return;
    }
    match screen {
        AgcScreen::Flow => render_flow(fb, s),
        AgcScreen::Battery => render_battery(fb, s),
        AgcScreen::Solar => render_solar(fb, s),
        AgcScreen::Generator => render_generator(fb, s),
        AgcScreen::HomeLoad => render_home_load(fb, s),
        AgcScreen::Inverter => render_inverter(fb, s),
        AgcScreen::Network => render_network(fb, s),
        AgcScreen::Settings => render_settings(fb, s),
    }
}

// ---------------------------------------------------------------------------
// Hit-testing (tap targets match what is drawn)
// ---------------------------------------------------------------------------

const HAMBURGER: Rect = Rect {
    x: 16,
    y: 8,
    w: 56,
    h: 48,
};
const MENU_CLOSE: Rect = Rect {
    x: 1100,
    y: 16,
    w: 164,
    h: 48,
};
const BACK_BTN: Rect = Rect {
    x: 16,
    y: 88,
    w: 104,
    h: 48,
};

pub fn hit(x: i32, y: i32, s: &m::SystemState, screen: AgcScreen, menu_open: bool) -> Option<Action> {
    if menu_open {
        if MENU_CLOSE.contains(x, y) {
            return Some(Action::CloseMenu);
        }
        for (i, sc) in AgcScreen::ALL.iter().enumerate() {
            let row = Rect {
                x: 16,
                y: 96 + i as i32 * 72,
                w: 1248,
                h: 60,
            };
            if row.contains(x, y) {
                return Some(Action::Goto(*sc));
            }
        }
        return None;
    }
    if HAMBURGER.contains(x, y) {
        return Some(Action::OpenMenu);
    }
    let pills = title_pills(s);
    if pills.sound.contains(x, y) {
        return Some(Action::ToggleSound);
    }
    match screen {
        AgcScreen::Flow => {
            for (r, target) in [
                (Rect { x: COL_L_X, y: 80, w: COL_L_W, h: 468 }, AgcScreen::Solar),
                (Rect { x: COL_L_X, y: 564, w: COL_L_W, h: 220 }, AgcScreen::Generator),
                (Rect { x: COL_M_X, y: 80, w: COL_M_W, h: 704 }, AgcScreen::Inverter),
                (Rect { x: COL_R_X, y: 80, w: COL_R_W, h: 468 }, AgcScreen::Battery),
                (Rect { x: COL_R_X, y: 564, w: COL_R_W, h: 220 }, AgcScreen::HomeLoad),
            ] {
                if r.contains(x, y) {
                    return Some(Action::Goto(target));
                }
            }
            None
        }
        _ => {
            if BACK_BTN.contains(x, y) {
                return Some(Action::Back);
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> m::SystemState {
        m::sample_state()
    }

    #[test]
    fn title_pills_fit_without_overflow() {
        let s = state();
        let p = title_pills(&s);
        // Right group starts clear of the pylon (ends x 656) and ends at 1264.
        assert!(p.nominal.x > 656);
        assert_eq!(p.sound.x + p.sound.w, RIGHT);
        // Pills do not overlap each other.
        assert!(p.nominal.x + p.nominal.w < p.cpu.x);
        assert!(p.cpu.x + p.cpu.w < p.sound.x);
    }

    #[test]
    fn every_screen_renders_without_clipping() {
        let s = state();
        for sc in AgcScreen::ALL {
            let mut fb = Fb::new();
            render(&mut fb, &s, sc, false);
            assert!(!fb.clipped, "screen {:?} clipped a draw", sc);
        }
        // Menu overlay too.
        let mut fb = Fb::new();
        render(&mut fb, &s, AgcScreen::Flow, true);
        assert!(!fb.clipped, "menu clipped a draw");
    }

    #[test]
    fn hit_testing_matches_layout() {
        let s = state();
        // Hamburger opens the menu; SOUND pill toggles sound.
        assert_eq!(
            hit(40, 30, &s, AgcScreen::Flow, false),
            Some(Action::OpenMenu)
        );
        let pills = title_pills(&s);
        assert_eq!(
            hit(pills.sound.x + 10, pills.sound.y + 10, &s, AgcScreen::Flow, false),
            Some(Action::ToggleSound)
        );
        // Harness tap coordinates (esp-emulator-perf-harness): the
        // SOUND tap must land in the sound pill, not the CPU pill.
        assert_eq!(
            hit(1195, 32, &s, AgcScreen::Flow, false),
            Some(Action::ToggleSound)
        );
        assert_eq!(
            hit(35, 30, &s, AgcScreen::Flow, false),
            Some(Action::OpenMenu)
        );
        // Flow cards navigate.
        assert_eq!(
            hit(100, 200, &s, AgcScreen::Flow, false),
            Some(Action::Goto(AgcScreen::Solar))
        );
        assert_eq!(
            hit(600, 400, &s, AgcScreen::Flow, false),
            Some(Action::Goto(AgcScreen::Inverter))
        );
        assert_eq!(
            hit(1000, 200, &s, AgcScreen::Flow, false),
            Some(Action::Goto(AgcScreen::Battery))
        );
        // BACK returns from a sub-screen.
        assert_eq!(
            hit(60, 110, &s, AgcScreen::Battery, false),
            Some(Action::Back)
        );
    }
}
