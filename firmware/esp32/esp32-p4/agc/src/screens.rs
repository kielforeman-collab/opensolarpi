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

use open_solar_esp32_common::fb::Fb;
use open_solar_esp32_common::font::{BitmapFont, Font};
use open_solar_esp32_common::selection::BrandSelection;
use open_solar_esp32_model as m;

use crate::network::{self, NetAction, NetGeom, NetUi};

/// Phosphor green #33FF66 as RGB565.
pub const GREEN: u16 = 0x37ec;
/// Dim green for secondary labels (half brightness, channel-wise).
pub const DIM: u16 = 0x1be6;

fn sel(s: &m::SystemState) -> BrandSelection {
    BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand))
}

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
    /// Settings INVERTER row: cycle the installed inverter brand.
    CycleInverter,
    /// Settings BATTERY row: cycle the installed battery brand.
    CycleBattery,
    /// Ninth menu row: switch to the clean-room CrowPanel UI.
    SwitchToCrow,
    /// Network screen tap (tabs/fields/keyboard, `network.rs`).
    Net(NetAction),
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
    BitmapFont.text_width(text, scale) as i32 + 32 + extra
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
    let sound_txt = if state.sound_on {
        "SOUND: ON"
    } else {
        "SOUND: OFF"
    };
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
    let pylon_cx = clock_x + BitmapFont.text_width(&state.clock_hhmm, lay.body) as i32 + 32;
    let (py_top, py_bot) = if lay.small { (10, 50) } else { (12, 56) };
    draw_pylon(fb, pylon_cx, py_top, py_bot, state.grid_on);

    let pills = title_pills(state, lay);
    let ty = Layout::centred_y(pills.nominal.y, pills.nominal.h, lay.pill);
    // SYSTEM NOMINAL (NOMINAL on the small panel), with the status dot.
    fb.rect(
        pills.nominal.x,
        pills.nominal.y,
        pills.nominal.w,
        pills.nominal.h,
        GREEN,
    );
    fb.disc(
        pills.nominal.x + 22,
        pills.nominal.y + pills.nominal.h / 2,
        5,
        GREEN,
    );
    fb.text(
        pills.nominal.x + 34,
        ty,
        if lay.small {
            "NOMINAL"
        } else {
            "SYSTEM NOMINAL"
        },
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
    fb.rect(
        pills.sound.x,
        pills.sound.y,
        pills.sound.w,
        pills.sound.h,
        GREEN,
    );
    fb.text(
        pills.sound.x + 16,
        ty,
        if state.sound_on {
            "SOUND: ON"
        } else {
            "SOUND: OFF"
        },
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
    let bw = BitmapFont.text_width("< BACK", lay.body) as i32 + 32;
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

/// One PV string row: ("S1  1.72 KW", "342 V") or ("S1  -- KW", "-- V")
/// when the string has no live reading.
fn string_kw(i: usize, st: Option<m::PvString>) -> (String, String) {
    match st {
        Some(st) => (
            format!("S{}  {:.2} KW", i + 1, st.kw),
            format!("{:.0} V", st.volts),
        ),
        None => (format!("S{}  -- KW", i + 1), "-- V".to_string()),
    }
}

/// Battery direction as a word (mockup rule R1): "CHARGING +3.2 KW",
/// "DISCHARGING -1.5 KW", "IDLE +0.0 KW", or "BATTERY -- KW" with no
/// live reading — never a bare sign and never a zero for missing data.
fn batt_kw_line(batt_kw: Option<f32>) -> String {
    match batt_kw {
        Some(kw) if kw > 0.05 => format!("CHARGING {:+.1} KW", kw),
        Some(kw) if kw < -0.05 => format!("DISCHARGING {:+.1} KW", kw),
        Some(kw) => format!("IDLE {:+.1} KW", kw),
        None => "BATTERY -- KW".to_string(),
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
    let solar = opt1(s.solar_kw, |x| format!("{:.2}", x));
    fb.text(32, 132, &solar, lay.hero, GREEN);
    fb.text(
        32 + BitmapFont.text_width(&solar, lay.hero) as i32 + 8,
        132 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    let rows_y = [216, 276, 336, 396];
    for (i, y) in rows_y.iter().enumerate() {
        let (kw_line, v_line) = string_kw(i, s.strings[i]);
        fb.text(32, y + 8, &kw_line, b, GREEN);
        fb.text_right(364, y + 8, &v_line, b, GREEN);
    }
    fb.text(
        32,
        488,
        &format!(
            "TODAY {} KWH",
            opt1(s.solar_today_kwh, |x| format!("{:.1}", x))
        ),
        b,
        GREEN,
    );

    // --- Generator card ---
    fb.rect(16, 564, 364, 220, GREEN);
    fb.text(32, 580, "GENERATOR", lay.head, GREEN);
    fb.text(
        32,
        624,
        &format!("{} · LOCKED", s.gen_status().to_uppercase()),
        b,
        GREEN,
    );
    kv(
        fb,
        lay,
        32,
        656,
        332,
        "STARTS",
        &format!("{}", s.gen_starts),
    );
    kv(
        fb,
        lay,
        32,
        688,
        332,
        "RUNTIME",
        &format!("{} H", s.gen_runtime_h),
    );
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
    // The inverter's own readings only. Per-string detail lives on the
    // Solar box, the power-flow values live on their own cards, and the
    // MPPT status lives on the Inverter subscreen — no doubled-up values.
    fb.rect(404, 80, 472, 704, GREEN);
    fb.text(420, 96, "INVERTER · OFF-GRID", b, DIM);
    fb.text(420, 120, sel(s).inverter_model_short(), lay.hero, GREEN);
    fb.text_right(860, 126, "12 KW", lay.head, GREEN);
    fb.hline(420, 860, 168, GREEN);
    fb.hline(420, 860, 169, GREEN);
    // AC output block.
    fb.text(420, 220, "AC OUTPUT", b, DIM);
    let ac = match s.ac_v {
        Some(v) => format!("{:.1}", v),
        None => "--".to_string(),
    };
    fb.text(420, 252, &ac, lay.hero, GREEN);
    fb.text(
        420 + BitmapFont.text_width(&ac, lay.hero) as i32 + 8,
        252 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "V",
        b,
        GREEN,
    );
    // Frequency block.
    fb.text(420, 420, "FREQUENCY", b, DIM);
    let hz = match s.ac_hz {
        Some(v) => format!("{:.1}", v),
        None => "--".to_string(),
    };
    fb.text(420, 452, &hz, lay.hero, GREEN);
    fb.text(
        420 + BitmapFont.text_width(&hz, lay.hero) as i32 + 8,
        452 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "HZ",
        b,
        GREEN,
    );
    // Temperature block.
    fb.text(420, 620, "TEMP", b, DIM);
    let tc = match s.inv_temp_c {
        Some(v) => format!("{:.0}", v),
        None => "--".to_string(),
    };
    fb.text(420, 652, &tc, lay.hero, GREEN);
    fb.text(
        420 + BitmapFont.text_width(&tc, lay.hero) as i32 + 8,
        652 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "C",
        b,
        GREEN,
    );

    // --- Battery card ---
    fb.rect(900, 80, 364, 468, GREEN);
    fb.text(916, 96, "BATTERY", lay.head, GREEN);
    let soc = opt1(s.batt_soc, |x| format!("{:.0}", x));
    fb.text(916, 132, &soc, lay.hero, GREEN);
    fb.text(
        916 + BitmapFont.text_width(&soc, lay.hero) as i32 + 8,
        132 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "%",
        b,
        GREEN,
    );
    fb.text_right(
        1248,
        140,
        &format!("{} V", opt1(s.batt_v, |x| format!("{:.1}", x))),
        lay.head,
        GREEN,
    );
    fb.text_right(1248, 176, "NOMINAL 51.2 V", b, DIM);
    fb.text(916, 272, &batt_kw_line(s.batt_kw), b, GREEN);
    fb.text(
        916,
        336,
        &format!("{} KWH IN BANK", opt1(s.batt_kwh, |x| format!("{:.1}", x))),
        b,
        GREEN,
    );
    fb.text(916, 448, "10 PACKS · 1000 AH", b, DIM);

    // --- Home Load card ---
    fb.rect(900, 564, 364, 220, GREEN);
    fb.text(916, 580, "HOME LOAD", lay.head, GREEN);
    let load = opt1(s.load_kw, |x| format!("{:.2}", x));
    fb.text(916, 620, &load, lay.hero, GREEN);
    fb.text(
        916 + BitmapFont.text_width(&load, lay.hero) as i32 + 8,
        620 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    fb.text(
        916,
        692,
        &format!(
            "TODAY {} KWH",
            opt1(s.load_today_kwh, |x| format!("{:.1}", x))
        ),
        b,
        GREEN,
    );
    fb.text(
        916,
        720,
        &format!("PEAK {} KW", opt1(s.load_peak_kw, |x| format!("{:.1}", x))),
        b,
        GREEN,
    );
    fb.text(
        916,
        748,
        &format!(
            "AVERAGE {} KW",
            opt1(s.load_avg_kw, |x| format!("{:.2}", x))
        ),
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
    let solar = opt1(s.solar_kw, |x| format!("{:.2}", x));
    fb.text(24, 104, &solar, lay.hero, GREEN);
    fb.text(
        24 + BitmapFont.text_width(&solar, lay.hero) as i32 + 8,
        104 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    for (i, y) in [148, 172, 196, 220].iter().enumerate() {
        let st = s.strings[i];
        fb.text(
            24,
            *y,
            &match st {
                Some(st) => format!("S{} {:.2}KW {:.0}V", i + 1, st.kw, st.volts),
                None => format!("S{} --KW --V", i + 1),
            },
            b,
            GREEN,
        );
    }
    // --- Generator card ---
    fb.rect(12, 264, 384, 208, GREEN);
    fb.text(24, 276, "GENERATOR", lay.head, GREEN);
    fb.text(
        24,
        308,
        &format!("{} · LOCKED", s.gen_status().to_uppercase()),
        b,
        GREEN,
    );
    kv(
        fb,
        lay,
        24,
        340,
        360,
        "STARTS",
        &format!("{}", s.gen_starts),
    );
    kv(
        fb,
        lay,
        24,
        372,
        360,
        "RUNTIME",
        &format!("{} H", s.gen_runtime_h),
    );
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
    // The inverter's own readings only: no per-string detail (Solar box),
    // no power-flow values (their own cards), no MPPT status (subscreen).
    fb.rect(404, 64, 384, 192, GREEN);
    fb.text(416, 76, sel(s).inverter_model_short(), lay.head, GREEN);
    fb.text(416, 108, "OFF-GRID · 12 KW", b, GREEN);
    fb.text(
        416,
        140,
        &format!("AC {}", opt1(s.ac_v, |v| format!("{:.0} V", v))),
        b,
        GREEN,
    );
    fb.text(
        416,
        164,
        &format!("FREQ {}", opt1(s.ac_hz, |v| format!("{:.0} HZ", v))),
        b,
        GREEN,
    );
    fb.text(
        416,
        188,
        &format!("TEMP {}", opt1(s.inv_temp_c, |v| format!("{:.0}C", v))),
        b,
        GREEN,
    );
    // --- Battery card ---
    fb.rect(404, 264, 384, 108, GREEN);
    fb.text(416, 276, "BATTERY", lay.head, GREEN);
    fb.text(
        416,
        304,
        &format!(
            "{} % · {} V",
            opt1(s.batt_soc, |x| format!("{:.0}", x)),
            opt1(s.batt_v, |x| format!("{:.1}", x))
        ),
        lay.hero,
        GREEN,
    );
    // --- Home Load card ---
    fb.rect(404, 380, 384, 92, GREEN);
    fb.text(416, 392, "HOME LOAD", lay.head, GREEN);
    let load = opt1(s.load_kw, |x| format!("{:.2}", x));
    fb.text(416, 420, &load, lay.hero, GREEN);
    fb.text(
        416 + BitmapFont.text_width(&load, lay.hero) as i32 + 8,
        420 + Layout::text_h(lay.hero) - Layout::text_h(b),
        "KW",
        b,
        GREEN,
    );
    fb.text_right(
        776,
        428,
        &format!("PEAK {} KW", opt1(s.load_peak_kw, |x| format!("{:.1}", x))),
        b,
        DIM,
    );
}

// ---------------------------------------------------------------------------
// Sub-screens
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "BATTERY BANK");
        // No summary boxes: SOC, volts, amps and kWh already live on the
        // Flow Battery card. This screen is the per-pack detail only, and
        // the taller cards give the five pack rows room to breathe.
        for row in 0..2 {
            for col in 0..5 {
                let i = row * 5 + col;
                let x = 12 + col as i32 * 156;
                let y = 128 + row as i32 * 176;
                let p = s.packs[i];
                fb.rect(x, y, 152, 160, GREEN);
                fb.text(x + 8, y + 10, &format!("P{}", i + 1), b, GREEN);
                fb.text_right(
                    x + 144,
                    y + 10,
                    &format!("{} %", opt1(p.map(|p| p.soc), |v| format!("{:.0}", v))),
                    b,
                    GREEN,
                );
                fb.text(
                    x + 8,
                    y + 40,
                    &format!("{} V", opt1(p.map(|p| p.volts), |v| format!("{:.1}", v))),
                    b,
                    GREEN,
                );
                fb.text(
                    x + 8,
                    y + 70,
                    &format!("{} C", opt1(p.map(|p| p.temp_c), |v| format!("{:.0}", v))),
                    b,
                    GREEN,
                );
                fb.text(
                    x + 8,
                    y + 100,
                    &match p {
                        Some(p) => format!("{} CYC", p.cycles),
                        None => "-- CYC".to_string(),
                    },
                    b,
                    GREEN,
                );
                let (dev, c) = match p {
                    Some(p) => match p.deviation() {
                        -1 => ("UNDER", DIM),
                        1 => ("OVER", DIM),
                        _ => ("NOMINAL", GREEN),
                    },
                    None => ("--", DIM),
                };
                fb.text(x + 8, y + 130, dev, b, c);
            }
        }
        return;
    }
    render_sub_header(fb, lay, "BATTERY BANK · 10 X RX-LFP48100 · 51.2 KWH");
    // No summary boxes: charge state, voltage, current and remaining
    // energy already live on the Flow Battery card. Per-pack detail only.
    for row in 0..2 {
        for col in 0..5 {
            let i = row * 5 + col;
            let x = 16 + col as i32 * 252;
            let y = 168 + row as i32 * 296;
            let p = s.packs[i];
            fb.rect(x, y, 240, 280, GREEN);
            fb.text(x + 12, y + 16, &format!("PACK {}", i + 1), b, GREEN);
            fb.text(
                x + 12,
                y + 68,
                &format!("{} V", opt1(p.map(|p| p.volts), |v| format!("{:.1}", v))),
                b,
                GREEN,
            );
            fb.text_right(
                x + 228,
                y + 68,
                &format!("{} %", opt1(p.map(|p| p.soc), |v| format!("{:.0}", v))),
                b,
                GREEN,
            );
            fb.text(
                x + 12,
                y + 120,
                &format!("{} C", opt1(p.map(|p| p.temp_c), |v| format!("{:.0}", v))),
                b,
                GREEN,
            );
            fb.text(
                x + 12,
                y + 172,
                &match p {
                    Some(p) => format!("{} CYCLES", p.cycles),
                    None => "-- CYCLES".to_string(),
                },
                b,
                GREEN,
            );
            let (dev, c) = match p {
                Some(p) => match p.deviation() {
                    -1 => ("UNDER", DIM),
                    1 => ("OVER", DIM),
                    _ => ("NOMINAL", GREEN),
                },
                None => ("--", DIM),
            };
            fb.text(x + 12, y + 224, dev, b, c);
        }
    }
}

fn render_solar(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "SOLAR ARRAY");
        for (i, (cx, cy)) in [(12, 128), (404, 128), (12, 304), (404, 304)]
            .iter()
            .enumerate()
        {
            let st = s.strings[i];
            fb.rect(*cx, *cy, 384, 168, GREEN);
            fb.text(
                *cx + 12,
                *cy + 10,
                &match st {
                    Some(st) => format!("STRING {} · MPPT {}", i + 1, st.mppt),
                    None => format!("STRING {} · --", i + 1),
                },
                b,
                GREEN,
            );
            // Amps only here: kW and volts live on the Flow Solar box,
            // and the per-string today split would show one number four
            // times. Each fact in one place only.
            fb.text(*cx + 12, *cy + 60, "AMPS", b, DIM);
            let amps = opt1(st.map(|st| st.amps), |x| format!("{:.1}", x));
            fb.text(*cx + 12, *cy + 84, &amps, lay.hero, GREEN);
            fb.text(
                *cx + 12 + BitmapFont.text_width(&amps, lay.hero) as i32 + 8,
                *cy + 84 + Layout::text_h(lay.hero) - Layout::text_h(b),
                "A",
                b,
                GREEN,
            );
        }
        return;
    }
    render_sub_header(fb, lay, "SOLAR ARRAY · 4 STRINGS · 2 MPPT");
    for (i, (cx, cy)) in [(16, 168), (652, 168), (16, 480), (652, 480)]
        .iter()
        .enumerate()
    {
        let st = s.strings[i];
        fb.rect(*cx, *cy, 612, 296, GREEN);
        fb.text(
            *cx + 16,
            *cy + 16,
            &match st {
                Some(st) => format!("STRING {} · MPPT {}", i + 1, st.mppt),
                None => format!("STRING {} · --", i + 1),
            },
            b,
            GREEN,
        );
        // Amps only here: kW and volts live on the Flow Solar box, and
        // the per-string today split would show one number four times.
        fb.text(*cx + 16, *cy + 120, "AMPS", b, DIM);
        let amps = opt1(st.map(|st| st.amps), |x| format!("{:.1}", x));
        fb.text(*cx + 16, *cy + 144, &amps, lay.hero, GREEN);
        fb.text(
            *cx + 16 + BitmapFont.text_width(&amps, lay.hero) as i32 + 8,
            *cy + 144 + Layout::text_h(lay.hero) - Layout::text_h(b),
            "A",
            b,
            GREEN,
        );
    }
}

fn render_generator(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "GENERATOR");
        // No STATUS or RUNTIME box: status, starts, runtime and last run
        // already live on the Flow Generator card. Settings and live
        // output are this screen's own facts.
        fb.rect(12, 128, 776, 136, GREEN);
        fb.text(24, 136, "SETTINGS", b, DIM);
        fb.text(24, 160, &format!("START {} %", s.gen.start_soc), b, GREEN);
        fb.text(24, 184, &format!("STOP {} %", s.gen.stop_soc), b, GREEN);
        fb.text(24, 208, &format!("MIN RUN {} H", s.gen.min_run_h), b, GREEN);
        fb.text(
            24,
            228,
            &format!("AUTO {}", if s.gen.auto_start { "ON" } else { "OFF" }),
            b,
            GREEN,
        );
        fb.rect(12, 280, 776, 184, GREEN);
        fb.text(24, 292, "OUTPUT", b, DIM);
        fb.text(
            24,
            316,
            &format!("{} KW", opt1(s.gen_kw, |x| format!("{:.1}", x))),
            lay.head,
            GREEN,
        );
        fb.text(
            24,
            356,
            &opt1(s.gen_v, |v| format!("{:.0} V AC", v)),
            b,
            GREEN,
        );
        fb.text(24, 396, "OUTPUT IS ZERO WHILE STANDBY", b, DIM);
        return;
    }
    render_sub_header(fb, lay, "GENERATOR");
    // No STATUS or RUNTIME box: status, starts, runtime and last run
    // already live on the Flow Generator card.
    fb.rect(16, 168, 1248, 232, GREEN);
    fb.text(32, 184, "SETTINGS", b, DIM);
    fb.text(
        32,
        224,
        &format!("START AT {} %", s.gen.start_soc),
        b,
        GREEN,
    );
    fb.text(32, 264, &format!("STOP AT {} %", s.gen.stop_soc), b, GREEN);
    fb.text(
        32,
        304,
        &format!("MIN RUNTIME {} H", s.gen.min_run_h),
        b,
        GREEN,
    );
    fb.text(
        32,
        344,
        &format!("AUTO-START {}", if s.gen.auto_start { "ON" } else { "OFF" }),
        b,
        GREEN,
    );
    fb.rect(16, 416, 1248, 360, GREEN);
    fb.text(32, 440, "OUTPUT", b, DIM);
    fb.text(
        32,
        480,
        &format!("{} KW", opt1(s.gen_kw, |x| format!("{:.1}", x))),
        lay.head,
        GREEN,
    );
    fb.text(
        32,
        560,
        &opt1(s.gen_v, |v| format!("{:.0} V AC", v)),
        b,
        GREEN,
    );
    fb.text(32, 640, "OUTPUT IS ZERO WHILE STANDBY", b, DIM);
}

fn render_home_load(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    if lay.small {
        render_sub_header(fb, lay, "HOME LOAD · 24 HOUR");
        // No NOW/stat boxes: now, today, peak and average already live on
        // the Flow Home Load card. This screen is the hourly table only.
        fb.text(24, 144, "HOURLY KW", b, DIM);
        hourly_table(fb, s, lay, 24, 172, 6, 128, 52);
        fb.text(24, 400, "5-MIN SAMPLES · 288 POINTS", b, DIM);
        return;
    }
    render_sub_header(fb, lay, "HOME LOAD · HOUSE · 24 HOUR");
    // No NOW hero, no summary footer, no stat boxes: now, today, peak
    // and average already live on the Flow Home Load card. The hourly
    // table is this screen's own content, spaced out to fill it.
    fb.rect(16, 168, 1248, 472, GREEN);
    fb.text(32, 210, "HOURLY KW · 5-MIN SAMPLES", b, DIM);
    hourly_table(fb, s, lay, 32, 250, 6, 200, 110);
    fb.text(32, 680, "5-MIN SAMPLES · 288 POINTS · 24 HOURS", b, DIM);
}

/// Hourly load as plain text: 24 entries, `cols` per row, one sample
/// per hour (every 12th 5-min point). Replaces the old line chart.
fn hourly_table(
    fb: &mut Fb,
    s: &m::SystemState,
    lay: &Layout,
    x: i32,
    y: i32,
    cols: i32,
    col_w: i32,
    pitch: i32,
) {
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
        render_sub_header(
            fb,
            lay,
            &format!("INVERTER \u{b7} {}", sel(s).inverter_model_short()),
        );
        // AC, frequency and temperature live on the Flow inverter card;
        // the power-flow values live on their own cards. This screen owns
        // the inverter spec and the MPPT status only.
        fb.rect(12, 128, 776, 96, GREEN);
        fb.text(24, 140, sel(s).inverter_model_short(), lay.head, GREEN);
        fb.text(
            24,
            172,
            &sel(s).inverter_name_fit(40).to_uppercase(),
            b,
            GREEN,
        );
        fb.rect(12, 240, 776, 224, GREEN);
        fb.text(24, 252, "READINGS - READ ONLY", lay.head, GREEN);
        if s.detail_rows.is_empty() {
            fb.text(24, 292, "NO DATA - NOT ANSWERING", b, DIM);
        }
        for (i, row) in s.detail_rows.iter().take(4).enumerate() {
            fb.text(
                24,
                292 + i as i32 * 32,
                &format!("{} {}", row.label.to_uppercase(), row.value),
                b,
                GREEN,
            );
        }
        return;
    }
    render_sub_header(
        fb,
        lay,
        &format!("INVERTER \u{b7} {}", sel(s).inverter_model_short()),
    );
    // AC, frequency and temperature live on the Flow inverter card; the
    // power-flow values live on their own cards. This screen owns the
    // inverter spec and the MPPT status only.
    fb.rect(16, 168, 1248, 152, GREEN);
    fb.text(32, 184, sel(s).inverter_model_short(), lay.hero, GREEN);
    fb.text(
        32,
        240,
        &sel(s).inverter_name_fit(48).to_uppercase(),
        b,
        GREEN,
    );
    fb.rect(16, 336, 1248, 440, GREEN);
    fb.text(32, 440, "READINGS - READ ONLY", lay.head, GREEN);
    if s.detail_rows.is_empty() {
        fb.text(32, 520, "NO DATA - NOT ANSWERING", b, DIM);
    }
    for (i, row) in s.detail_rows.iter().take(6).enumerate() {
        let col = (i / 3) as i32;
        fb.text(
            32 + col * 640,
            520 + (i % 3) as i32 * 56,
            &format!("{} {}", row.label.to_uppercase(), row.value),
            b,
            GREEN,
        );
    }
}

fn render_network(fb: &mut Fb, s: &m::SystemState, net: &NetUi, lay: &Layout) {
    // Tabbed ETHERNET | MQTT | UPDATE editor (network.rs), green
    // wireframe skin. Ethernet is the only link on the P4 (no
    // Wi-Fi radio); DHCP/static changes apply on reboot and the
    // screen says so.
    render_sub_header(fb, lay, "NETWORK");
    let g = if lay.small {
        NetGeom::wire_800x480()
    } else {
        NetGeom::wire_1280x800()
    };
    network::render_wire(fb, s, net, &g);
}

fn render_settings(fb: &mut Fb, s: &m::SystemState, lay: &Layout) {
    let b = lay.body;
    render_sub_header(fb, lay, "SETTINGS");
    let rows = settings_rows(s, lay);
    for (i, (k, v)) in rows.iter().enumerate() {
        let r = settings_row_rect(i, lay);
        fb.rect(r.x, r.y, r.w, r.h, GREEN);
        fb.text(r.x + 12, r.y + (r.h - 21) / 2, k, b, GREEN);
        fb.text_right(r.x + r.w - 12, r.y + (r.h - 21) / 2, v, b, GREEN);
    }
    let hint_y = if lay.small { 440 } else { 716 };
    fb.text(
        lay.margin,
        hint_y,
        "TAP INVERTER / BATTERY / NETWORK",
        b,
        DIM,
    );
}

/// Settings row geometry, shared by render and hit-testing.
fn settings_row_rect(i: usize, lay: &Layout) -> Rect {
    if lay.small {
        Rect {
            x: 12,
            y: 124 + i as i32 * 38,
            w: 776,
            h: 34,
        }
    } else {
        Rect {
            x: 16,
            y: 160 + i as i32 * 66,
            w: 1248,
            h: 58,
        }
    }
}

fn settings_rows(s: &m::SystemState, lay: &Layout) -> Vec<(String, String)> {
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    // Value column width in scale-3 chars (18 px each), clear of the
    // row label on the left.
    let max = if lay.small { 30 } else { 52 };
    vec![
        (
            "SYSTEM".to_string(),
            "OPENSOLARPI ESP32 · AGC VARIANT".into(),
        ),
        // Uppercase explicitly: the bitmap font preserves case now
        // (Network credentials), the wireframe labels stay caps.
        (
            "INVERTER >".to_string(),
            sel.inverter_label_fit(max).to_uppercase(),
        ),
        (
            "BATTERY >".to_string(),
            sel.battery_label_fit(max).to_uppercase(),
        ),
        ("POWER".to_string(), "OFF-GRID · 12 KW · 51.2 KWH".into()),
        ("ALERTS".to_string(), "STALE DATA 5 S · WATCHDOG ON".into()),
        (
            "NETWORK >".to_string(),
            match (s.link_up, s.current_ip) {
                (true, Some(ip)) => format!("ETHERNET {}", m::fmt_ip(ip)),
                (true, None) => "ETHERNET LINK UP".into(),
                _ => "ETHERNET NO LINK".into(),
            },
        ),
        ("DISPLAY".to_string(), "AGC GREEN WIREFRAME · STATIC".into()),
        (
            "SECURITY".to_string(),
            "NO PASSWORD · TAILSCALE ONLY".into(),
        ),
    ]
}

/// Hamburger menu overlay: lists all eight screens, plus a ninth row
/// that switches to the clean-room CrowPanel UI (`crow_screens.rs`).
fn render_menu(fb: &mut Fb, current: AgcScreen, lay: &Layout) {
    let b = lay.body;
    fb.fill_rect(0, 0, lay.w, lay.h, 0x0000);
    if lay.small {
        fb.text(12, 16, "MENU", lay.head, GREEN);
        fb.rect(636, 12, 140, 40, GREEN);
        fb.text_center(706, 23, "X CLOSE", b, GREEN);
        for (i, sc) in AgcScreen::ALL.iter().enumerate() {
            let y = 68 + i as i32 * 40;
            fb.rect(12, y, 776, 36, GREEN);
            let marker = if *sc == current { "> " } else { "  " };
            fb.text(24, y + 8, &format!("{}{}", marker, sc.title()), b, GREEN);
            fb.text_right(776, y + 8, &format!("{}", i + 1), b, DIM);
        }
        let y = 68 + 8 * 40;
        fb.rect(12, y, 776, 36, GREEN);
        fb.text(24, y + 8, "  CLEAN-ROOM UI", b, GREEN);
        fb.text_right(776, y + 8, "9", b, DIM);
        fb.text(12, 440, "TAP A ROW TO OPEN", b, DIM);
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
    let y = 96 + 8 * 72;
    fb.rect(16, y, 1248, 60, GREEN);
    fb.text(32, y + 18, "  CLEAN-ROOM UI", b, GREEN);
    fb.text_right(1248, y + 18, "9", b, DIM);
    fb.text(16, 744, "TAP A ROW TO OPEN · TAP X TO CLOSE", b, DIM);
}

pub fn render(fb: &mut Fb, s: &m::SystemState, screen: AgcScreen, menu_open: bool, net: &NetUi) {
    let lay = Layout::for_size(fb.width() as i32, fb.height() as i32);
    fb.clear();
    // Stale readings render "--", never a frozen or zero number: gate
    // the state once here, so every screen below reads gated values
    // and `opt1` only has to handle "never polled". Demo data is
    // fresh by construction, so this is a no-op for the simulator.
    let s = s.gated_for_display();
    render_title(fb, &s, &lay);
    if menu_open {
        render_menu(fb, screen, &lay);
        return;
    }
    match screen {
        AgcScreen::Flow => render_flow(fb, &s, &lay),
        AgcScreen::Battery => render_battery(fb, &s, &lay),
        AgcScreen::Solar => render_solar(fb, &s, &lay),
        AgcScreen::Generator => render_generator(fb, &s, &lay),
        AgcScreen::HomeLoad => render_home_load(fb, &s, &lay),
        AgcScreen::Inverter => render_inverter(fb, &s, &lay),
        AgcScreen::Network => render_network(fb, &s, net, &lay),
        AgcScreen::Settings => render_settings(fb, &s, &lay),
    }
}

// ---------------------------------------------------------------------------
// Hit-testing (tap targets match what is drawn)
// ---------------------------------------------------------------------------

pub fn hit(
    x: i32,
    y: i32,
    s: &m::SystemState,
    screen: AgcScreen,
    menu_open: bool,
) -> Option<Action> {
    let lay = Layout::for_size(1280, 800);
    hit_at(x, y, s, screen, menu_open, &lay, &NetUi::default())
}

pub fn hit_at(
    x: i32,
    y: i32,
    s: &m::SystemState,
    screen: AgcScreen,
    menu_open: bool,
    lay: &Layout,
    net: &NetUi,
) -> Option<Action> {
    let (hw, hh) = if lay.small { (40, 44) } else { (56, 48) };
    let hy = (lay.title_h - hh) / 2;
    let hamburger = Rect {
        x: lay.margin,
        y: hy,
        w: hw,
        h: hh,
    };
    let menu_close = if lay.small {
        Rect {
            x: 636,
            y: 12,
            w: 140,
            h: 40,
        }
    } else {
        Rect {
            x: 1100,
            y: 16,
            w: 164,
            h: 48,
        }
    };
    if menu_open {
        if menu_close.contains(x, y) {
            return Some(Action::CloseMenu);
        }
        let (row_y, row_pitch, row_h) = if lay.small {
            (68, 40, 36)
        } else {
            (96, 72, 60)
        };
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
        // Ninth row: switch to the clean-room CrowPanel UI.
        let crow_row = Rect {
            x: lay.margin,
            y: row_y + 8 * row_pitch,
            w: lay.right - lay.margin,
            h: row_h,
        };
        if crow_row.contains(x, y) {
            return Some(Action::SwitchToCrow);
        }
        return None;
    }
    // Keyboard overlay first on the Network screen (it covers the
    // bottom of the panel while editing).
    if screen == AgcScreen::Network {
        let g = if lay.small {
            NetGeom::wire_800x480()
        } else {
            NetGeom::wire_1280x800()
        };
        if let Some(a) = network::keyboard_hit(s, net, &g, x, y) {
            return Some(Action::Net(a));
        }
    }
    if hamburger.contains(x, y) {
        return Some(Action::OpenMenu);
    }
    let pills = title_pills(s, lay);
    if pills.sound.contains(x, y) {
        return Some(Action::ToggleSound);
    }
    match screen {
        AgcScreen::Settings => {
            // BACK box (same geometry as render_sub_header).
            let bw = BitmapFont.text_width("< BACK", lay.body) as i32 + 32;
            let back = Rect {
                x: lay.margin,
                y: lay.content_top + 8,
                w: bw,
                h: if lay.small { 40 } else { 48 },
            };
            if back.contains(x, y) {
                return Some(Action::Back);
            }
            if settings_row_rect(1, lay).contains(x, y) {
                return Some(Action::CycleInverter);
            }
            if settings_row_rect(2, lay).contains(x, y) {
                return Some(Action::CycleBattery);
            }
            if settings_row_rect(5, lay).contains(x, y) {
                return Some(Action::Goto(AgcScreen::Network));
            }
            None
        }
        AgcScreen::Network => {
            let bw = BitmapFont.text_width("< BACK", lay.body) as i32 + 32;
            let back = Rect {
                x: lay.margin,
                y: lay.content_top + 8,
                w: bw,
                h: if lay.small { 40 } else { 48 },
            };
            if back.contains(x, y) {
                return Some(Action::Back);
            }
            let g = if lay.small {
                NetGeom::wire_800x480()
            } else {
                NetGeom::wire_1280x800()
            };
            network::network_hit(s, net, &g, x, y).map(Action::Net)
        }
        AgcScreen::Flow => {
            let cards: [(Rect, AgcScreen); 5] = if lay.small {
                [
                    (
                        Rect {
                            x: 12,
                            y: 64,
                            w: 384,
                            h: 192,
                        },
                        AgcScreen::Solar,
                    ),
                    (
                        Rect {
                            x: 12,
                            y: 264,
                            w: 384,
                            h: 208,
                        },
                        AgcScreen::Generator,
                    ),
                    (
                        Rect {
                            x: 404,
                            y: 64,
                            w: 384,
                            h: 192,
                        },
                        AgcScreen::Inverter,
                    ),
                    (
                        Rect {
                            x: 404,
                            y: 264,
                            w: 384,
                            h: 108,
                        },
                        AgcScreen::Battery,
                    ),
                    (
                        Rect {
                            x: 404,
                            y: 380,
                            w: 384,
                            h: 92,
                        },
                        AgcScreen::HomeLoad,
                    ),
                ]
            } else {
                [
                    (
                        Rect {
                            x: 16,
                            y: 80,
                            w: 364,
                            h: 468,
                        },
                        AgcScreen::Solar,
                    ),
                    (
                        Rect {
                            x: 16,
                            y: 564,
                            w: 364,
                            h: 220,
                        },
                        AgcScreen::Generator,
                    ),
                    (
                        Rect {
                            x: 404,
                            y: 80,
                            w: 472,
                            h: 704,
                        },
                        AgcScreen::Inverter,
                    ),
                    (
                        Rect {
                            x: 900,
                            y: 80,
                            w: 364,
                            h: 468,
                        },
                        AgcScreen::Battery,
                    ),
                    (
                        Rect {
                            x: 900,
                            y: 564,
                            w: 364,
                            h: 220,
                        },
                        AgcScreen::HomeLoad,
                    ),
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
            let bw = BitmapFont.text_width("< BACK", lay.body) as i32 + 32;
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
            assert!(
                p.nominal.x > 210,
                "pills start {} at {}x{}",
                p.nominal.x,
                w,
                h
            );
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
                render(&mut fb, &s, sc, false, &NetUi::default());
                assert!(!fb.clipped, "screen {:?} clipped a draw at {}x{}", sc, w, h);
            }
            let mut fb = Fb::new_sized(w, h);
            render(&mut fb, &s, AgcScreen::Flow, true, &NetUi::default());
            assert!(!fb.clipped, "menu clipped a draw at {}x{}", w, h);
        }
    }

    #[test]
    fn live_empty_and_stale_states_render_without_clipping() {
        // Firmware live mode boots into an empty state (no readings
        // yet) and goes stale when polls stop: every screen must render
        // "--" without clipping at either size.
        for (w, h) in [(1280, 800), (800, 480)] {
            let mut live = m::SystemState::empty();
            live.now_ms = 120_000;
            for sc in AgcScreen::ALL {
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &live, sc, false, &NetUi::default());
                assert!(!fb.clipped, "live-empty {:?} clipped at {}x{}", sc, w, h);
            }
            let mut stale = open_solar_esp32_common::gateway::fixture_live_state(
                "ruixu", "ruixu", 1, 2, 120_000,
            );
            stale.now_ms = 120_000 + m::STALE_AFTER_MS + 1;
            assert!(stale.any_stale(), "aged fixture must be stale");
            for sc in AgcScreen::ALL {
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &stale, sc, false, &NetUi::default());
                assert!(!fb.clipped, "stale {:?} clipped at {}x{}", sc, w, h);
            }
        }
    }

    #[test]
    fn settings_brand_rows_are_tappable() {
        let s = state();
        for (w, h) in [(1280, 800), (800, 480)] {
            let lay = Layout::for_size(w, h);
            for (row, want) in [
                (1, Action::CycleInverter),
                (2, Action::CycleBattery),
                (5, Action::Goto(AgcScreen::Network)),
            ] {
                let r = settings_row_rect(row, &lay);
                assert_eq!(
                    hit_at(
                        r.x + r.w / 2,
                        r.y + r.h / 2,
                        &s,
                        AgcScreen::Settings,
                        false,
                        &lay,
                        &NetUi::default()
                    ),
                    Some(want),
                    "row {row} at {w}x{h}"
                );
            }
            // BACK still works from Settings.
            assert_eq!(
                hit_at(
                    lay.margin + 10,
                    lay.content_top + 20,
                    &s,
                    AgcScreen::Settings,
                    false,
                    &lay,
                    &NetUi::default()
                ),
                Some(Action::Back)
            );
            // Rows show the selected brands with support tags.
            let rows = settings_rows(&s, &lay);
            assert!(rows[1].1.contains("DOCUMENTED"), "{}", rows[1].1);
            assert!(rows[2].1.contains("DOCUMENTED"), "{}", rows[2].1);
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
            hit(
                pills.sound.x + 10,
                pills.sound.y + 10,
                &s,
                AgcScreen::Flow,
                false
            ),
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
            hit_at(
                30,
                28,
                &s,
                AgcScreen::Flow,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::OpenMenu)
        );
        let sp = title_pills(&s, &small);
        assert_eq!(
            hit_at(
                sp.sound.x + 10,
                sp.sound.y + 10,
                &s,
                AgcScreen::Flow,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::ToggleSound)
        );
        assert_eq!(
            hit_at(
                100,
                150,
                &s,
                AgcScreen::Flow,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::Goto(AgcScreen::Solar))
        );
        assert_eq!(
            hit_at(
                500,
                150,
                &s,
                AgcScreen::Flow,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::Goto(AgcScreen::Inverter))
        );
        assert_eq!(
            hit_at(
                500,
                300,
                &s,
                AgcScreen::Flow,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::Goto(AgcScreen::Battery))
        );
        assert_eq!(
            hit_at(
                50,
                85,
                &s,
                AgcScreen::Battery,
                false,
                &small,
                &NetUi::default()
            ),
            Some(Action::Back)
        );
    }
}
