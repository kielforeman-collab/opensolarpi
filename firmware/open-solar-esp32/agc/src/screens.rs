//! AGC wireframe screens: static green-on-black layouts, no animations.
//!
//! Text-only UI (Dec 8, 2026): no bar graphs, no charts — values are
//! text. Body text is scale 3 (21 px tall, ~4 mm on either panel) by
//! default; nothing on screen uses scale 1 or 2 for content text.
//! The only small text is the title-bar pills on the 800x480 panel,
//! where scale 3 cannot fit the full labels (see `Layout`).
//!
//! Two panel sizes, one layout engine: the 10.1-inch panel is 1280x800
//! and the 7-inch panel is 800x480. `Layout::for_size` derives every
//! coordinate from the framebuffer size, and the host renderer asserts
//! no screen clips a draw at either size.
//!
//! Layout rules (Dec 8, 2026 — fixing the preview defects, not carrying
//! them over):
//! - Title bar must not overflow: the right-hand pills are measured
//!   from their text and right-aligned; the grid pylon sits right of
//!   the clock, clear of the pills (it moved out of the inverter
//!   column so the scale-3 pills fit — see `render_title`).
//! - No SAMPLE DATA badge anywhere.
//! - SYSTEM NOMINAL sits on the right, CPU temp is in the title bar.
//! - The wordmark was dropped from the title bar: it blocked the
//!   larger title fonts and the device name is already in Settings.
//! - Every screen fits its panel: content area is y 80..784 at
//!   1280x800 and y 64..472 at 800x480. The framebuffer records any
//!   clipped draw, and the host renderer asserts no screen clips.

use crate::fb::{Fb, DIM, GREEN};
use crate::font;
use open_solar_esp32_model as m;

/// Geometry + font scales for one panel size, derived from the
/// framebuffer dimensions. All screen code lays out against this, never
/// against hardcoded 1280x800 coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub small: bool,
    pub title_h: i32,
    pub margin: i32,
    /// Right edge of the content area (w - margin).
    pub right: i32,
    pub content_top: i32,
    pub content_bottom: i32,
    /// Body text scale: 3 at both sizes (21 px glyphs, ~4 mm tall).
    pub body: u8,
    /// Card heading scale.
    pub head: u8,
    /// Hero number scale.
    pub hero: u8,
    /// Title-bar pill scale.
    pub pill: u8,
}

impl Layout {
    pub fn for_size(w: i32, h: i32) -> Self {
        if w <= 800 {
            Layout {
                w,
                h,
                small: true,
                title_h: 56,
                margin: 12,
                right: w - 12,
                content_top: 64,
                content_bottom: h - 8,
                body: 3,
                head: 3,
                hero: 4,
                pill: 3,
            }
        } else {
            Layout {
                w,
                h,
                small: false,
                title_h: 64,
                margin: 16,
                right: w - 16,
                content_top: 80,
                content_bottom: h - 16,
                body: 3,
                head: 4,
                hero: 5,
                pill: 3,
            }
        }
    }

    /// Pixel height of text at `scale` (7 px glyphs).
    pub fn text_h(scale: u8) -> i32 {
        7 * scale as i32
    }

    /// Y for text of `scale` vertically centred in a `h`-tall band at `y`.
    pub fn centred_y(y: i32, h: i32, scale: u8) -> i32 {
        y + (h - Self::text_h(scale)) / 2
    }
}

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

fn pill_w(text: &str, scale: u8, extra: i32) -> i32 {
    font::text_width(text, scale) as i32 + 32 + extra
}

pub fn title_pills(state: &m::SystemState, lay: &Layout) -> Pills {
    // At 800 px the full labels do not fit at scale 3, so the small
    // panel shortens them (NOMINAL keeps the green dot; the CPU load %
    // is still in Settings). Scale stays 3 — no tiny text anywhere.
    let (nom_txt, cpu_txt) = if lay.small {
        (
            "NOMINAL",
            match state.cpu_temp_c {
                Some(t) => format!("CPU {:.0}°", t),
                None => "CPU --".to_string(),
            },
        )
    } else {
        (
            "SYSTEM NOMINAL",
            match (state.cpu_temp_c, state.cpu_pct) {
                (Some(t), p) => format!("CPU {:.0}° {:>2}%", t, p),
                (None, p) => format!("CPU -- {:>2}%", p),
            },
        )
    };
    let sound_txt = if state.sound_on { "SOUND: ON" } else { "SOUND: OFF" };
    let w_nom = pill_w(nom_txt, lay.pill, 26);
    let w_cpu = pill_w(&cpu_txt, lay.pill, 0);
    let w_snd = pill_w(sound_txt, lay.pill, 0);
    let gap = if lay.small { 8 } else { 12 };
    let total = w_nom + w_cpu + w_snd + 2 * gap;
    let ph = if lay.small { 36 } else { 40 };
    let py = if lay.small { 10 } else { 12 };
    let mut x = lay.right - total;
    let nominal = Rect {
        x,
        y: py,
        w: w_nom,
        h: ph,
    };
    x += w_nom + gap;
    let cpu = Rect {
        x,
        y: py,
        w: w_cpu,
        h: ph,
    };
    x += w_cpu + gap;
    let sound = Rect {
        x,
        y: py,
        w: w_snd,
        h: ph,
    };
    Pills {
        nominal,
        cpu,
        sound,
    }
}

/// Grid pylon icon: two legs from the top point, one crossbar, one base.
/// Status only — never a toggle. Drawn right of the clock so it can
/// never collide with the scale-3 pills (the old centred-over-inverter
/// position overlapped them).
fn draw_pylon(fb: &mut Fb, cx: i32, top: i32, bot: i32, grid_on: bool) {
    let c = if grid_on { GREEN } else { DIM };
    let mid = top + (bot - top) / 2;
    fb.line(cx - 13, bot, cx, top, c, true);
    fb.line(cx + 13, bot, cx, top, c, true);
    fb.hline(cx - 9, cx + 9, mid, c);
    fb.hline(cx - 9, cx + 9, mid + 1, c);
    fb.hline(cx - 13, cx + 13, bot - 1, c);
    fb.hline(cx - 13, cx + 13, bot, c);
}

pub fn render_title(fb: &mut Fb, state: &m::SystemState, lay: &Layout) {
    // Hamburger.
    let (hx, hw, hh) = if lay.small {
        (lay.margin, 40, 44)
    } else {
        (lay.margin, 56, 48)
    };
    let hy = (lay.title_h - hh) / 2;
    fb.rect(hx, hy, hw, hh, GREEN);
    let mid = hx + hw / 2;
    for dy in [-9, 0, 9] {
        let y = hy + hh / 2 + dy;
        fb.hline(mid - 16, mid + 16, y, GREEN);
        fb.hline(mid - 16, mid + 16, y + 1, GREEN);
    }
    // Clock, scale 3 at both sizes. The wordmark was dropped (it blocked
    // the larger title fonts; the name is in Settings).
    let clock_x = hx + hw + 16;
    let clock_y = Layout::centred_y(0, lay.title_h, lay.body);
    fb.text(clock_x, clock_y, &state.clock_hhmm, lay.body, GREEN);
    // Pylon right of the clock.
    let pylon_cx = clock_x + font::text_width(&state.clock_hhmm, lay.body) as i32 + 32;
    let (py_top, py_bot) = if lay.small { (10, 50) } else { (12, 56) };
    draw_pylon(fb, pylon_cx, py_top, py_bot, state.grid_on);

    let pills = title_pills(state, lay);
    let ty = Layout::centred_y(pills.nominal.y, pills.nominal.h, lay.pill);
    // SYSTEM NOMINAL (NOMINAL on the small panel), with the status dot.
    fb.rect(pills.nominal.x, pills.nominal.y, pills.nominal.w, pills.nominal.h, GREEN);
    fb.disc(pills.nominal.x + 22, pills.nominal.y + pills.nominal.h / 2, 5, GREEN);
    fb.text(
        pills.nominal.x + 34,
        ty,
        if lay.small { "NOMINAL" } else { "SYSTEM NOMINAL" },
        lay.pill,
        GREEN,
    );
    // CPU temp + load.
    fb.rect(pills.cpu.x, pills.cpu.y, pills.cpu.w, pills.cpu.h, GREEN);
    let cpu_txt = if lay.small {
        match state.cpu_temp_c {
            Some(t) => format!("CPU {:.0}°", t),
            None => "CPU --".to_string(),
        }
    } else {
        match (state.cpu_temp_c, state.cpu_pct) {
            (Some(t), p) => format!("CPU {:.0}° {:>2}%", t, p),
            (None, p) => format!("CPU -- {:>2}%", p),
        }
    };
    fb.text(pills.cpu.x + 16, ty, &cpu_txt, lay.pill, GREEN);
    // Sound pill.
    fb.rect(pills.sound.x, pills.sound.y, pills.sound.w, pills.sound.h, GREEN);
    fb.text(
        pills.sound.x + 16,
        ty,
        if state.sound_on { "SOUND: ON" } else { "SOUND: OFF" },
        lay.pill,
        GREEN,
    );
    // Title-bar bottom border.
    let by = lay.title_h - 2;
    fb.hline(0, lay.w - 1, by, GREEN);
    fb.hline(0, lay.w - 1, by + 1, GREEN);
}

/// Sub-screen header: BACK box + title. Returns the BACK rect.
fn render_sub_header(fb: &mut Fb, lay: &Layout, title: &str) -> Rect {
    // Size the BACK box from its text so "< BACK" never overflows the
    // outline: at body scale 3 the text is 105 px wide, and the old
    // 88/104 px boxes clipped it (worst on the 800 px panel).
    let bw = font::text_width("< BACK", lay.body) as i32 + 32;
    let bh = if lay.small { 40 } else { 48 };
    let by = lay.content_top + 8;
    let back = Rect {
        x: lay.margin,
        y: by,
        w: bw,
        h: bh,
    };
    fb.rect(back.x, back.y, back.w, back.h, GREEN);
    fb.text_center(
        back.x + back.w / 2,
        Layout::centred_y(back.y, back.h, lay.body),
        "< BACK",
        lay.body,
        GREEN,
    );
    // Clear gap between the button and the title on its right.
    fb.text(
        back.x + back.w + 28,
        Layout::centred_y(back.y, back.h, lay.body),
        title,
        lay.body,
        GREEN,
    );
    let dy = lay.content_top + if lay.small { 52 } else { 72 };
    fb.hline(lay.margin, lay.right, dy, GREEN);
    fb.hline(lay.margin, lay.right, dy + 1, GREEN);
    back
}

fn opt1(v: Option<f32>, f: impl Fn(f32) -> String) -> String {
    match v {
        Some(x) => f(x),
        None => "--".to_string(),
    }
}

/// Label/value row: dim label on the left, value right-aligned at `x+w`.
/// Both at body scale.
fn kv(fb: &mut Fb, lay: &Layout, x: i32, y: i32, w: i32, label: &str, value: &str) {
    fb.text(x, y, label, lay.body, DIM);
    fb.text_right(x + w, y, value, lay.body, GREEN);
}

// ---------------------------------------------------------------------------
// Power Flow
// ---------------------------------------------------------------------------

fn render_flow(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    if lay.small {
        render_flow_small(fb, s, lay);
    } else {
        render_flow_large(fb, s, lay);
    }
}

fn render_flow_large(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    // --- Solar card ---
    fb.rect(16, 80, 364, 468, GREEN);
    fb.text(32, 96, "SOLAR", lay.head, GREEN);
    let solar = s.solar_kw.unwrap_or(0.0);
    fb.text(32, 132, &format!("{:.2}", solar), lay.hero, GREEN);
    fb.text(
        32 + font::text_width(&format!("{:.2}", solar), lay.hero) as i32 + 8,
        132 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    let rows_y = [216, 276, 336, 396];
    for (i, y) in rows_y.iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.text(32, y + 8, &format!("S{}  {:.2} KW", i + 1, st.kw), b, GREEN);
        fb.text_right(364, y + 8, &format!("{:.0} V", st.volts), b, GREEN);
    }
    fb.text(
        32,
        464,
        &format!("TODAY {:.1} KWH", s.solar_today_kwh.unwrap_or(0.0)),
        b,
        DIM,
    );
    fb.text(32, 490, "MPPT 1 + 2 ACTIVE", b, DIM);

    // --- Generator card ---
    fb.rect(16, 564, 364, 220, GREEN);
    fb.text(32, 580, "GENERATOR", lay.head, GREEN);
    fb.text(32, 624, &format!("{} · LOCKED", s.gen_status().to_uppercase()), b, GREEN);
    kv(fb, lay, 32, 656, 332, "STARTS", &format!("{}", s.gen_starts));
    kv(fb, lay, 32, 688, 332, "RUNTIME", &format!("{} H", s.gen_runtime_h));
    kv(
        fb,
        lay,
        32,
        720,
        332,
        "LAST RUN",
        &s.gen_last_run.to_uppercase(),
    );

    // --- Inverter card ---
    // Aggregate only: per-string detail lives on the Solar box.
    fb.rect(404, 80, 472, 704, GREEN);
    fb.text(420, 96, "INVERTER · OFF-GRID", b, DIM);
    fb.text(420, 120, "RX-12K", lay.hero, GREEN);
    fb.text_right(860, 126, "12 KW", lay.head, GREEN);
    fb.hline(420, 860, 168, GREEN);
    fb.hline(420, 860, 169, GREEN);
    kv(
        fb,
        lay,
        420,
        200,
        440,
        "SOLAR IN",
        &format!("{:.2} KW", s.solar_kw.unwrap_or(0.0)),
    );
    kv(
        fb,
        lay,
        420,
        252,
        440,
        "BATTERY",
        &format!("{:+.2} KW", s.batt_kw.unwrap_or(0.0)),
    );
    kv(
        fb,
        lay,
        420,
        304,
        440,
        "HOME OUT",
        &format!("{:.2} KW", s.load_kw.unwrap_or(0.0)),
    );
    kv(
        fb,
        lay,
        420,
        356,
        440,
        "GENERATOR",
        &format!("{:.2} KW", s.gen_kw.unwrap_or(0.0)),
    );
    fb.hline(420, 860, 408, DIM);
    kv(
        fb,
        lay,
        420,
        440,
        440,
        "AC",
        &opt1(s.ac_v, |v| format!("{:.1} V", v)),
    );
    kv(
        fb,
        lay,
        420,
        492,
        440,
        "FREQ",
        &opt1(s.ac_hz, |v| format!("{:.1} HZ", v)),
    );
    kv(
        fb,
        lay,
        420,
        544,
        440,
        "TEMP",
        &opt1(s.inv_temp_c, |v| format!("{:.0}C", v)),
    );
    kv(
        fb,
        lay,
        420,
        596,
        440,
        "MODE",
        if s.grid_on { "GRID-TIED" } else { "OFF-GRID" },
    );
    fb.text(420, 700, "MPPT 1 + 2 ACTIVE", b, DIM);

    // --- Battery card ---
    fb.rect(900, 80, 364, 468, GREEN);
    fb.text(916, 96, "BATTERY", lay.head, GREEN);
    fb.text(916, 132, &format!("{:.0}", s.batt_soc.unwrap_or(0.0)), lay.hero, GREEN);
    fb.text(
        916 + font::text_width(&format!("{:.0}", s.batt_soc.unwrap_or(0.0)), lay.hero) as i32 + 8,
        132 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "%",
        b,
        GREEN,
    );
    fb.text_right(1248, 140, &format!("{:.1} V", s.batt_v.unwrap_or(0.0)), lay.head, GREEN);
    fb.text_right(1248, 176, "NOMINAL 51.2 V", b, DIM);
    fb.text(
        916,
        208,
        &format!(
            "CHARGING {:+.1} KW",
            s.batt_kw.unwrap_or(0.0)
        ),
        b,
        GREEN,
    );
    fb.text(
        916,
        236,
        &format!("{:.1} KWH IN BANK", s.batt_kwh.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(916, 272, "PACK VOLTAGES", b, GREEN);
    fb.text(916, 296, "DIM = OFF NOMINAL", b, DIM);
    let pack_rows_y = [328, 360, 392, 424, 456];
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
            let c = if p.deviation() == 0 { GREEN } else { DIM };
            fb.text(lx, pack_rows_y[row], &format!("P{} {:.1}", i + 1, p.volts), b, c);
        }
    }
    fb.text(916, 500, "10 PACKS · 1000 AH", b, DIM);

    // --- Home Load card ---
    fb.rect(900, 564, 364, 220, GREEN);
    fb.text(916, 580, "HOME LOAD", lay.head, GREEN);
    fb.text(916, 620, &format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero, GREEN);
    fb.text(
        916 + font::text_width(&format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero) as i32 + 8,
        620 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    fb.text(
        916,
        692,
        &format!("TODAY {:.1} KWH", s.load_today_kwh.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        916,
        720,
        &format!("PEAK {:.1} KW", s.load_peak_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        916,
        748,
        &format!("AVERAGE {:.2} KW", s.load_avg_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
}

fn render_flow_small(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    // Two columns: solar + generator left, inverter + battery + home right.
    // --- Solar card ---
    fb.rect(12, 64, 384, 192, GREEN);
    fb.text(24, 76, "SOLAR", lay.head, GREEN);
    let solar = s.solar_kw.unwrap_or(0.0);
    fb.text(24, 104, &format!("{:.2}", solar), lay.hero, GREEN);
    fb.text(
        24 + font::text_width(&format!("{:.2}", solar), lay.hero) as i32 + 8,
        104 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    for (i, y) in [148, 172, 196, 220].iter().enumerate() {
        let st = s.strings[i].unwrap_or(m::PvString {
            kw: 0.0,
            volts: 0.0,
            amps: 0.0,
            mppt: 1,
        });
        fb.text(
            24,
            *y,
            &format!("S{} {:.2}KW {:.0}V", i + 1, st.kw, st.volts),
            b,
            GREEN,
        );
    }
    // --- Generator card ---
    fb.rect(12, 264, 384, 208, GREEN);
    fb.text(24, 276, "GENERATOR", lay.head, GREEN);
    fb.text(24, 308, "STANDBY · LOCKED", b, GREEN);
    kv(fb, lay, 24, 340, 360, "STARTS", &format!("{}", s.gen_starts));
    kv(fb, lay, 24, 372, 360, "RUNTIME", &format!("{} H", s.gen_runtime_h));
    kv(
        fb,
        lay,
        24,
        404,
        360,
        "LAST RUN",
        &s.gen_last_run.to_uppercase(),
    );
    // --- Inverter card ---
    // Aggregate only: per-string detail lives on the Solar box.
    fb.rect(404, 64, 384, 192, GREEN);
    fb.text(416, 76, "RX-12K", lay.head, GREEN);
    fb.text(416, 108, "OFF-GRID · 12 KW", b, GREEN);
    fb.text(
        416,
        134,
        &format!("SOLAR IN {:.2} KW", s.solar_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        416,
        158,
        &format!("BATTERY {:+.2} KW", s.batt_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        416,
        182,
        &format!("HOME OUT {:.2} KW", s.load_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        416,
        206,
        &format!("GENERATOR {:.2} KW", s.gen_kw.unwrap_or(0.0)),
        b,
        GREEN,
    );
    fb.text(
        416,
        230,
        &format!(
            "AC {} · {}",
            opt1(s.ac_v, |v| format!("{:.0} V", v)),
            opt1(s.ac_hz, |v| format!("{:.0} HZ", v)),
        ),
        b,
        DIM,
    );
    // --- Battery card ---
    fb.rect(404, 264, 384, 108, GREEN);
    fb.text(416, 276, "BATTERY", lay.head, GREEN);
    fb.text(
        416,
        304,
        &format!(
            "{:.0} % · {:.1} V",
            s.batt_soc.unwrap_or(0.0),
            s.batt_v.unwrap_or(0.0)
        ),
        lay.hero,
        GREEN,
    );
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    for p in s.packs.iter().flatten() {
        lo = lo.min(p.volts);
        hi = hi.max(p.volts);
    }
    let range = if lo <= hi {
        format!("PACKS {:.1}-{:.1} V", lo, hi)
    } else {
        "PACKS -- V".to_string()
    };
    fb.text(416, 340, &range, b, DIM);
    // --- Home Load card ---
    fb.rect(404, 380, 384, 92, GREEN);
    fb.text(416, 392, "HOME LOAD", lay.head, GREEN);
    fb.text(416, 420, &format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero, GREEN);
    fb.text(
        416 + font::text_width(&format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero) as i32 + 8,
        420 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    fb.text_right(776, 428, &format!("PEAK {:.1} KW", s.load_peak_kw.unwrap_or(0.0)), b, DIM);
}

// ---------------------------------------------------------------------------
// Sub-screens
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "BATTERY BANK");
        let labels = ["SOC", "VOLTS", "AMPS", "KWH"];
        let vals = [
            format!("{:.0}", s.batt_soc.unwrap_or(0.0)),
            format!("{:.1}", s.batt_v.unwrap_or(0.0)),
            match (s.batt_kw, s.batt_v) {
                (Some(kw), Some(v)) if v > 0.0 => format!("{:+.0}", kw * 1000.0 / v),
                _ => "--".to_string(),
            },
            format!("{:.1}", s.batt_kwh.unwrap_or(0.0)),
        ];
        for (i, (label, val)) in labels.iter().zip(vals.iter()).enumerate() {
            let x = 12 + i as i32 * 194;
            fb.rect(x, 128, 188, 64, GREEN);
            fb.text(x + 8, 136, label, b, DIM);
            fb.text(x + 8, 158, val, lay.head, GREEN);
        }
        for row in 0..2 {
            for col in 0..5 {
                let i = row * 5 + col;
                let x = 12 + col as i32 * 156;
                let y = 204 + row as i32 * 132;
                let p = s.packs[i].unwrap_or(m::Pack {
                    soc: 0.0,
                    volts: 0.0,
                    temp_c: 0.0,
                    cycles: 0,
                });
                fb.rect(x, y, 152, 128, GREEN);
                fb.text(x + 8, y + 8, &format!("P{}", i + 1), b, GREEN);
                fb.text_right(x + 144, y + 8, &format!("{:.0} %", p.soc), b, GREEN);
                fb.text(x + 8, y + 34, &format!("{:.1} V", p.volts), b, GREEN);
                fb.text(x + 8, y + 58, &format!("{:.0} C", p.temp_c), b, GREEN);
                fb.text(x + 8, y + 82, &format!("{} CYC", p.cycles), b, GREEN);
                let dev = match p.deviation() {
                    -1 => "UNDER",
                    1 => "OVER",
                    _ => "NOMINAL",
                };
                let c = if p.deviation() == 0 { GREEN } else { DIM };
                fb.text(x + 8, y + 98, dev, b, c);
            }
        }
        return;
    }
    render_sub_header(fb, lay, "BATTERY BANK · 10 X RX-LFP48100 · 51.2 KWH");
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
        fb.text(x + 12, 184, label, b, DIM);
        fb.text(x + 12, 214, val, lay.head, GREEN);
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
            fb.text(x + 12, y + 12, &format!("PACK {}", i + 1), b, GREEN);
            fb.text(x + 12, y + 56, &format!("{:.1} V", p.volts), b, GREEN);
            fb.text_right(x + 228, y + 56, &format!("{:.0} %", p.soc), b, GREEN);
            fb.text(x + 12, y + 88, &format!("{:.0} C", p.temp_c), b, GREEN);
            fb.text(x + 12, y + 120, &format!("{} CYCLES", p.cycles), b, GREEN);
            let dev = match p.deviation() {
                -1 => "UNDER",
                1 => "OVER",
                _ => "NOMINAL",
            };
            let c = if p.deviation() == 0 { GREEN } else { DIM };
            fb.text(x + 12, y + 152, dev, b, c);
        }
    }
}

fn render_solar(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "SOLAR ARRAY");
        for (i, (cx, cy)) in [(12, 128), (404, 128), (12, 304), (404, 304)].iter().enumerate() {
            let st = s.strings[i].unwrap_or(m::PvString {
                kw: 0.0,
                volts: 0.0,
                amps: 0.0,
                mppt: 1,
            });
            fb.rect(*cx, *cy, 384, 168, GREEN);
            fb.text(
                *cx + 12,
                *cy + 10,
                &format!("STRING {} · MPPT {}", i + 1, st.mppt),
                b,
                GREEN,
            );
            fb.text(*cx + 12, *cy + 38, &format!("{:.2}", st.kw), lay.hero, GREEN);
            fb.text(
                *cx + 12 + font::text_width(&format!("{:.2}", st.kw), lay.hero) as i32 + 8,
                *cy + 38 + Layout::text_h(lay.hero) - Layout::text_h(b),
                "KW",
                b,
                GREEN,
            );
            fb.text(
                *cx + 12,
                *cy + 78,
                &format!("{:.0} V · {:.1} A", st.volts, st.amps),
                b,
                GREEN,
            );
            fb.text(
                *cx + 12,
                *cy + 104,
                &format!("TODAY {:.1} KWH", s.solar_today_kwh.unwrap_or(0.0) / 4.0),
                b,
                DIM,
            );
        }
        return;
    }
    render_sub_header(
        fb,
        lay,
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
        fb.text(*cx + 16, *cy + 16, &format!("STRING {} · MPPT {}", i + 1, st.mppt), b, GREEN);
        fb.text(*cx + 16, *cy + 56, &format!("{:.2}", st.kw), lay.hero, GREEN);
        fb.text(
            *cx + 16 + font::text_width(&format!("{:.2}", st.kw), lay.hero) as i32 + 8,
            *cy + 56 + Layout::text_h(lay.hero) - Layout::text_h(b),
            "KW",
            b,
            GREEN,
        );
        fb.text(
            *cx + 16,
            *cy + 128,
            &format!("{:.0} V · {:.1} A", st.volts, st.amps),
            b,
            GREEN,
        );
        fb.text(
            *cx + 16,
            *cy + 164,
            &format!("TODAY {:.1} KWH", s.solar_today_kwh.unwrap_or(0.0) / 4.0),
            b,
            DIM,
        );
    }
}

fn render_generator(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "GENERATOR");
        fb.rect(12, 128, 384, 128, GREEN);
        fb.text(24, 136, "STATUS", b, DIM);
        fb.text(24, 160, &s.gen_status().to_uppercase(), lay.head, GREEN);
        fb.text(24, 196, "LOCKED", b, GREEN);
        fb.rect(404, 128, 384, 128, GREEN);
        fb.text(416, 136, "SETTINGS", b, DIM);
        fb.text(416, 160, &format!("START {} %", s.gen.start_soc), b, GREEN);
        fb.text(416, 184, &format!("STOP {} %", s.gen.stop_soc), b, GREEN);
        fb.text(416, 208, &format!("MIN RUN {} H", s.gen.min_run_h), b, GREEN);
        fb.text(416, 228, &format!("AUTO {}", if s.gen.auto_start { "ON" } else { "OFF" }), b, GREEN);
        fb.rect(12, 264, 776, 96, GREEN);
        fb.text(24, 276, "OUTPUT", b, DIM);
        fb.text(24, 300, "0.0 KW", lay.head, GREEN);
        fb.text(24, 332, "0 V AC · STANDBY", b, DIM);
        fb.rect(12, 368, 776, 104, GREEN);
        fb.text(24, 380, "RUNTIME", b, DIM);
        fb.text(
            24,
            404,
            &format!("{} H · {} STARTS", s.gen_runtime_h, s.gen_starts),
            lay.head,
            GREEN,
        );
        fb.text(
            24,
            436,
            &format!("LAST RUN {}", s.gen_last_run.to_uppercase()),
            b,
            GREEN,
        );
        return;
    }
    render_sub_header(fb, lay, "GENERATOR · STANDBY · LOCKED");
    fb.rect(16, 168, 612, 200, GREEN);
    fb.text(32, 184, "STATUS", b, DIM);
    fb.text(32, 210, &s.gen_status().to_uppercase(), lay.head, GREEN);
    fb.text(32, 256, "START/STOP LOCKED", b, GREEN);
    fb.text(32, 282, "UNTIL MODBUS VERIFIED", b, GREEN);
    fb.rect(652, 168, 612, 200, GREEN);
    fb.text(668, 184, "SETTINGS", b, DIM);
    fb.text(668, 210, &format!("START AT {} %", s.gen.start_soc), b, GREEN);
    fb.text(668, 244, &format!("STOP AT {} %", s.gen.stop_soc), b, GREEN);
    fb.text(668, 278, &format!("MIN RUNTIME {} H", s.gen.min_run_h), b, GREEN);
    fb.text(668, 312, &format!("AUTO-START {}", if s.gen.auto_start { "ON" } else { "OFF" }), b, GREEN);
    fb.rect(16, 384, 1248, 180, GREEN);
    fb.text(32, 400, "OUTPUT", b, DIM);
    fb.text(32, 426, "0.0 KW", lay.head, GREEN);
    fb.text(32, 474, "0 V AC", b, GREEN);
    fb.text(32, 506, "OUTPUT IS ZERO WHILE STANDBY", b, DIM);
    fb.rect(16, 580, 1248, 196, GREEN);
    fb.text(32, 596, "RUNTIME", b, DIM);
    fb.text(
        32,
        622,
        &format!("{} H TOTAL · {} STARTS", s.gen_runtime_h, s.gen_starts),
        lay.head,
        GREEN,
    );
    fb.text(
        32,
        668,
        &format!(
            "LAST RUN {} · {} MIN",
            s.gen_last_run.to_uppercase(),
            s.gen_last_run_h
        ),
        b,
        GREEN,
    );
    fb.text(32, 700, "GENERATOR VOLTAGE SHOWN WHEN RUNNING", b, DIM);
    fb.text(32, 726, &opt1(s.gen_v, |v| format!("{:.0} V AC", v)), b, GREEN);
}

fn render_home_load(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "HOME LOAD · 24 HOUR");
        fb.text(24, 136, &format!("NOW {:.2} KW", s.load_kw.unwrap_or(0.0)), lay.head, GREEN);
        let labels = ["NOW KW", "TODAY KWH", "PEAK KW", "AVG KW"];
        let vals = [
            format!("{:.2}", s.load_kw.unwrap_or(0.0)),
            format!("{:.1}", s.load_today_kwh.unwrap_or(0.0)),
            format!("{:.1}", s.load_peak_kw.unwrap_or(0.0)),
            format!("{:.2}", s.load_avg_kw.unwrap_or(0.0)),
        ];
        for (i, (label, val)) in labels.iter().zip(vals.iter()).enumerate() {
            let x = 12 + i as i32 * 194;
            fb.rect(x, 176, 188, 64, GREEN);
            fb.text(x + 8, 184, label, b, DIM);
            fb.text(x + 8, 206, val, lay.head, GREEN);
        }
        fb.text(24, 256, "HOURLY KW", b, DIM);
        hourly_table(fb, s, lay, 24, 284, 6, 128, 36);
        fb.text(24, 428, "5-MIN SAMPLES · 288 POINTS", b, DIM);
        return;
    }
    render_sub_header(fb, lay, "HOME LOAD · HOUSE · 24 HOUR");
    fb.rect(16, 168, 1248, 420, GREEN);
    fb.text(32, 184, "NOW", b, DIM);
    fb.text(32, 210, &format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero, GREEN);
    fb.text(
        32 + font::text_width(&format!("{:.2}", s.load_kw.unwrap_or(0.0)), lay.hero) as i32 + 8,
        210 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    fb.text(32, 272, "HOURLY KW · 5-MIN SAMPLES", b, DIM);
    hourly_table(fb, s, lay, 32, 296, 6, 200, 36);
    fb.text(
        32,
        448,
        &format!(
            "TODAY {:.1} KWH · PEAK {:.1} KW · AVG {:.2} KW",
            s.load_today_kwh.unwrap_or(0.0),
            s.load_peak_kw.unwrap_or(0.0),
            s.load_avg_kw.unwrap_or(0.0)
        ),
        b,
        GREEN,
    );
    let stats = [
        ("NOW", format!("{:.2} KW", s.load_kw.unwrap_or(0.0))),
        ("TODAY", format!("{:.1} KWH", s.load_today_kwh.unwrap_or(0.0))),
        ("PEAK", format!("{:.1} KW", s.load_peak_kw.unwrap_or(0.0))),
        ("AVERAGE", format!("{:.2} KW", s.load_avg_kw.unwrap_or(0.0))),
    ];
    for (i, (label, val)) in stats.iter().enumerate() {
        let x = 16 + i as i32 * 314;
        fb.rect(x, 604, 302, 172, GREEN);
        fb.text(x + 12, 620, label, b, DIM);
        fb.text(x + 12, 650, val, lay.head, GREEN);
    }
}

/// Hourly load as plain text: 24 entries, `cols` per row, one sample
/// per hour (every 12th 5-min point). Replaces the old line chart.
fn hourly_table(fb: &mut Fb, s: &m::SystemState, lay: &Layout, x: i32, y: i32, cols: i32, col_w: i32, pitch: i32) {
    let b = lay.body;
    for h in 0..24 {
        let v = s
            .load_curve
            .as_ref()
            .and_then(|c| c.get(h as usize * 12).copied());
        let txt = match v {
            Some(v) => format!("{:02} {:.1}", h, v),
            None => format!("{:02} --", h),
        };
        let cx = x + (h % cols) * col_w;
        let cy = y + (h / cols) * pitch;
        fb.text(cx, cy, &txt, b, GREEN);
    }
}

fn render_inverter(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "INVERTER · RX-12K");
        fb.rect(12, 128, 384, 168, GREEN);
        fb.text(24, 140, "RX-12K", lay.head, GREEN);
        fb.text(24, 172, "SAJ H2 · 12 KW", b, GREEN);
        kv(fb, lay, 24, 204, 360, "AC", &opt1(s.ac_v, |v| format!("{:.1} V", v)));
        kv(fb, lay, 24, 232, 360, "FREQ", &opt1(s.ac_hz, |v| format!("{:.1} HZ", v)));
        kv(fb, lay, 24, 260, 360, "TEMP", &opt1(s.inv_temp_c, |v| format!("{:.0}C", v)));
        fb.rect(404, 128, 384, 168, GREEN);
        fb.text(416, 140, "MPPT", lay.head, GREEN);
        fb.text(416, 172, "1 + 2 ACTIVE", b, GREEN);
        fb.text(
            416,
            200,
            &format!("SOLAR IN {:.2} KW", s.solar_kw.unwrap_or(0.0)),
            b,
            GREEN,
        );
        fb.text(416, 228, "STRINGS 4 · MPPT 2", b, GREEN);
        fb.rect(12, 304, 776, 168, GREEN);
        fb.text(24, 316, "POWER FLOW", b, DIM);
        fb.text(24, 344, &format!("SOLAR {:.2} KW IN", s.solar_kw.unwrap_or(0.0)), b, GREEN);
        fb.text(24, 372, &format!("BATTERY {:+.2} KW", s.batt_kw.unwrap_or(0.0)), b, GREEN);
        fb.text(24, 400, &format!("HOME {:.2} KW OUT", s.load_kw.unwrap_or(0.0)), b, GREEN);
        fb.text(24, 428, &format!("GENERATOR {:.2} KW", s.gen_kw.unwrap_or(0.0)), b, GREEN);
        return;
    }
    render_sub_header(fb, lay, "INVERTER · RX-12K · OFF-GRID MODE");
    fb.rect(16, 168, 612, 296, GREEN);
    fb.text(32, 184, "RX-12K", lay.hero, GREEN);
    fb.text(32, 240, "SAJ H2 FAMILY · 12 KW", b, GREEN);
    kv(fb, lay, 32, 280, 580, "AC", &opt1(s.ac_v, |v| format!("{:.1} V", v)));
    kv(fb, lay, 32, 312, 580, "FREQ", &opt1(s.ac_hz, |v| format!("{:.1} HZ", v)));
    kv(fb, lay, 32, 344, 580, "TEMP", &opt1(s.inv_temp_c, |v| format!("{:.0}C", v)));
    kv(
        fb,
        lay,
        32,
        376,
        580,
        "MODE",
        if s.grid_on { "GRID-TIED" } else { "OFF-GRID" },
    );
    fb.rect(652, 168, 612, 296, GREEN);
    fb.text(668, 184, "MPPT", lay.head, GREEN);
    fb.text(668, 240, "1 + 2 ACTIVE", b, GREEN);
    kv(
        fb,
        lay,
        668,
        292,
        580,
        "SOLAR IN",
        &format!("{:.2} KW", s.solar_kw.unwrap_or(0.0)),
    );
    kv(fb, lay, 668, 344, 580, "STRINGS", "4");
    kv(fb, lay, 668, 396, 580, "TRACKERS", "2");
    fb.rect(16, 480, 1248, 296, GREEN);
    fb.text(32, 496, "POWER FLOW", b, DIM);
    fb.text(32, 528, &format!("SOLAR {:.2} KW IN", s.solar_kw.unwrap_or(0.0)), b, GREEN);
    fb.text(32, 560, &format!("BATTERY {:+.2} KW", s.batt_kw.unwrap_or(0.0)), b, GREEN);
    fb.text(32, 592, &format!("HOME {:.2} KW OUT", s.load_kw.unwrap_or(0.0)), b, GREEN);
    fb.text(32, 624, &format!("GENERATOR {:.2} KW", s.gen_kw.unwrap_or(0.0)), b, GREEN);
    fb.text(32, 668, "ALL POWER FLOWS THROUGH THE INVERTER", b, DIM);
    fb.text(32, 692, "DC FROM BATTERY BECOMES AC FOR THE HOME", b, DIM);
}

fn render_network(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "NETWORK");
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
            let y = 128 + i as i32 * 48;
            fb.rect(12, y, 776, 40, GREEN);
            fb.text(24, y + 10, k, b, DIM);
            fb.text_right(776, y + 10, v, b, GREEN);
        }
        return;
    }
    render_sub_header(fb, lay, "NETWORK · ETHERNET 100 MBPS");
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
        fb.text(32, y + 18, k, b, DIM);
        fb.text_right(1248, y + 18, v, b, GREEN);
    }
    fb.text(16, 640, "STATIC FIELDS UNLOCK WHEN DHCP IS OFF", b, DIM);
    fb.text(16, 664, "ON-SCREEN KEYPAD EDITS THE STATIC FIELDS", b, DIM);
}

fn render_settings(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "SETTINGS");
        let rows: Vec<(String, String)> = settings_rows(s);
        for (i, (k, v)) in rows.iter().enumerate() {
            let y = 128 + i as i32 * 34;
            fb.rect(12, y, 776, 30, GREEN);
            fb.text(24, y + 5, k, b, GREEN);
            fb.text_right(776, y + 5, v, b, GREEN);
        }
        return;
    }
    render_sub_header(fb, lay, "SETTINGS");
    let rows: Vec<(String, String)> = settings_rows(s);
    for (i, (k, v)) in rows.iter().enumerate() {
        let y = 168 + i as i32 * 60;
        fb.rect(16, y, 1248, 52, GREEN);
        fb.text(32, y + 16, k, b, GREEN);
        fb.text_right(1248, y + 16, v, b, GREEN);
    }
}

fn settings_rows(s: &m::SystemState) -> Vec<(String, String)> {
    vec![
        ("SYSTEM".to_string(), "OPENSOLARPI ESP32 · AGC VARIANT".into()),
        ("DEVICES".to_string(), "RX-12K · 10 X RX-LFP48100".into()),
        ("POWER".to_string(), "OFF-GRID · 12 KW · 51.2 KWH".into()),
        ("SAFETY".to_string(), format!("GENERATOR {}", if s.gen_locked { "LOCKED" } else { "UNLOCKED" })),
        ("ALERTS".to_string(), "STALE DATA 5 S · WATCHDOG ON".into()),
        ("CONNECTIONS".to_string(), "ETHERNET · MODBUS RS485".into()),
        ("DISPLAY".to_string(), "AGC GREEN WIREFRAME · STATIC".into()),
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
    ]
}

/// Hamburger menu overlay: lists all eight screens.
fn render_menu(fb: &mut Fb, current: AgcScreen, lay: &Layout) {
    let b = lay.body;
    fb.fill_rect(0, 0, lay.w, lay.h, 0x0000);
    if lay.small {
        fb.text(12, 16, "MENU", lay.head, GREEN);
        fb.rect(636, 12, 140, 40, GREEN);
        fb.text_center(706, 23, "X CLOSE", b, GREEN);
        for (i, sc) in AgcScreen::ALL.iter().enumerate() {
            let y = 72 + i as i32 * 44;
            fb.rect(12, y, 776, 36, GREEN);
            let marker = if *sc == current { "> " } else { "  " };
            fb.text(24, y + 8, &format!("{}{}", marker, sc.title()), b, GREEN);
            fb.text_right(776, y + 8, &format!("{}", i + 1), b, DIM);
        }
        fb.text(12, 436, "TAP A ROW TO OPEN", b, DIM);
        return;
    }
    fb.text(16, 24, "MENU", lay.head, GREEN);
    fb.rect(1100, 16, 164, 48, GREEN);
    fb.text_center(1182, 31, "X CLOSE", b, GREEN);
    for (i, sc) in AgcScreen::ALL.iter().enumerate() {
        let y = 96 + i as i32 * 72;
        fb.rect(16, y, 1248, 60, GREEN);
        let marker = if *sc == current { "> " } else { "  " };
        fb.text(32, y + 18, &format!("{}{}", marker, sc.title()), b, GREEN);
        fb.text_right(1248, y + 18, &format!("{}", i + 1), b, DIM);
    }
    fb.text(16, 688, "TAP A ROW TO OPEN · TAP X TO CLOSE", b, DIM);
}

pub fn render(fb: &mut Fb, s: &m::SystemState, screen: AgcScreen, menu_open: bool) {
    let lay = Layout::for_size(fb.width() as i32, fb.height() as i32);
    fb.clear();
    render_title(fb, s, &lay);
    if menu_open {
        render_menu(fb, screen, &lay);
        return;
    }
    match screen {
        AgcScreen::Flow => render_flow(fb, s, &lay),
        AgcScreen::Battery => render_battery(fb, s, &lay),
        AgcScreen::Solar => render_solar(fb, s, &lay),
        AgcScreen::Generator => render_generator(fb, s, &lay),
        AgcScreen::HomeLoad => render_home_load(fb, s, &lay),
        AgcScreen::Inverter => render_inverter(fb, s, &lay),
        AgcScreen::Network => render_network(fb, s, &lay),
        AgcScreen::Settings => render_settings(fb, s, &lay),
    }
}

// ---------------------------------------------------------------------------
// Hit-testing (tap targets match what is drawn)
// ---------------------------------------------------------------------------

pub fn hit(x: i32, y: i32, s: &m::SystemState, screen: AgcScreen, menu_open: bool) -> Option<Action> {
    let lay = Layout::for_size(1280, 800);
    hit_at(x, y, s, screen, menu_open, &lay)
}

pub fn hit_at(x: i32, y: i32, s: &m::SystemState, screen: AgcScreen, menu_open: bool, lay: &Layout) -> Option<Action> {
    let (hw, hh) = if lay.small { (40, 44) } else { (56, 48) };
    let hy = (lay.title_h - hh) / 2;
    let hamburger = Rect {
        x: lay.margin,
        y: hy,
        w: hw,
        h: hh,
    };
    let menu_close = if lay.small {
        Rect { x: 636, y: 12, w: 140, h: 40 }
    } else {
        Rect { x: 1100, y: 16, w: 164, h: 48 }
    };
    if menu_open {
        if menu_close.contains(x, y) {
            return Some(Action::CloseMenu);
        }
        let (row_y, row_pitch, row_h) = if lay.small { (72, 44, 36) } else { (96, 72, 60) };
        for (i, sc) in AgcScreen::ALL.iter().enumerate() {
            let row = Rect {
                x: lay.margin,
                y: row_y + i as i32 * row_pitch,
                w: lay.right - lay.margin,
                h: row_h,
            };
            if row.contains(x, y) {
                return Some(Action::Goto(*sc));
            }
        }
        return None;
    }
    if hamburger.contains(x, y) {
        return Some(Action::OpenMenu);
    }
    let pills = title_pills(s, lay);
    if pills.sound.contains(x, y) {
        return Some(Action::ToggleSound);
    }
    match screen {
        AgcScreen::Flow => {
            let cards: [(Rect, AgcScreen); 5] = if lay.small {
                [
                    (Rect { x: 12, y: 64, w: 384, h: 192 }, AgcScreen::Solar),
                    (Rect { x: 12, y: 264, w: 384, h: 208 }, AgcScreen::Generator),
                    (Rect { x: 404, y: 64, w: 384, h: 192 }, AgcScreen::Inverter),
                    (Rect { x: 404, y: 264, w: 384, h: 108 }, AgcScreen::Battery),
                    (Rect { x: 404, y: 380, w: 384, h: 92 }, AgcScreen::HomeLoad),
                ]
            } else {
                [
                    (Rect { x: 16, y: 80, w: 364, h: 468 }, AgcScreen::Solar),
                    (Rect { x: 16, y: 564, w: 364, h: 220 }, AgcScreen::Generator),
                    (Rect { x: 404, y: 80, w: 472, h: 704 }, AgcScreen::Inverter),
                    (Rect { x: 900, y: 80, w: 364, h: 468 }, AgcScreen::Battery),
                    (Rect { x: 900, y: 564, w: 364, h: 220 }, AgcScreen::HomeLoad),
                ]
            };
            for (r, target) in cards {
                if r.contains(x, y) {
                    return Some(Action::Goto(target));
                }
            }
            None
        }
        _ => {
            // Same geometry as render_sub_header's BACK box.
            let bw = font::text_width("< BACK", lay.body) as i32 + 32;
            let back = Rect {
                x: lay.margin,
                y: lay.content_top + 8,
                w: bw,
                h: if lay.small { 40 } else { 48 },
            };
            if back.contains(x, y) {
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
        for (w, h) in [(1280, 800), (800, 480)] {
            let lay = Layout::for_size(w, h);
            let s = state();
            let p = title_pills(&s, &lay);
            // Pills end at the right edge and do not overlap each other.
            assert_eq!(p.sound.x + p.sound.w, lay.right);
            assert!(p.nominal.x + p.nominal.w < p.cpu.x);
            assert!(p.cpu.x + p.cpu.w < p.sound.x);
            // Pills start clear of the clock + pylon (pylon ends ~x 203
            // at 800 px, ~x 223 at 1280 px).
            assert!(p.nominal.x > 210, "pills start {} at {}x{}", p.nominal.x, w, h);
        }
    }

    #[test]
    fn body_text_is_never_tiny() {
        // The whole point of the text-only UI: default body text is
        // scale 3 at both panel sizes, and no screen uses scale 1 or 2
        // for content text.
        for (w, h) in [(1280, 800), (800, 480)] {
            let lay = Layout::for_size(w, h);
            assert_eq!(lay.body, 3, "body scale at {}x{}", w, h);
            assert!(lay.head >= 3);
            assert!(lay.hero >= 4);
            assert!(lay.pill >= 3);
        }
    }

    #[test]
    fn every_screen_renders_without_clipping_at_both_sizes() {
        let s = state();
        for (w, h) in [(1280, 800), (800, 480)] {
            for sc in AgcScreen::ALL {
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &s, sc, false);
                assert!(!fb.clipped, "screen {:?} clipped a draw at {}x{}", sc, w, h);
            }
            let mut fb = Fb::new_sized(w, h);
            render(&mut fb, &s, AgcScreen::Flow, true);
            assert!(!fb.clipped, "menu clipped a draw at {}x{}", w, h);
        }
    }

    #[test]
    fn hit_testing_matches_layout() {
        let s = state();
        // Hamburger opens the menu; SOUND pill toggles sound.
        assert_eq!(
            hit(40, 30, &s, AgcScreen::Flow, false),
            Some(Action::OpenMenu)
        );
        let lay = Layout::for_size(1280, 800);
        let pills = title_pills(&s, &lay);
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
        // Small panel: hamburger, sound pill, and flow cards hit too.
        let small = Layout::for_size(800, 480);
        assert_eq!(
            hit_at(30, 28, &s, AgcScreen::Flow, false, &small),
            Some(Action::OpenMenu)
        );
        let sp = title_pills(&s, &small);
        assert_eq!(
            hit_at(sp.sound.x + 10, sp.sound.y + 10, &s, AgcScreen::Flow, false, &small),
            Some(Action::ToggleSound)
        );
        assert_eq!(
            hit_at(100, 150, &s, AgcScreen::Flow, false, &small),
            Some(Action::Goto(AgcScreen::Solar))
        );
        assert_eq!(
            hit_at(500, 150, &s, AgcScreen::Flow, false, &small),
            Some(Action::Goto(AgcScreen::Inverter))
        );
        assert_eq!(
            hit_at(500, 300, &s, AgcScreen::Flow, false, &small),
            Some(Action::Goto(AgcScreen::Battery))
        );
        assert_eq!(
            hit_at(50, 85, &s, AgcScreen::Battery, false, &small),
            Some(Action::Back)
        );
    }
}
