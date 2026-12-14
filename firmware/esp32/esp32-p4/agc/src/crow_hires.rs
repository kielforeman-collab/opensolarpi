//! Native 1280x800 clean-room UI for the P4 DSI panel.
//!
//! The backport in `crow_screens.rs` draws the S3 layout in 800x480
//! *logical* coordinates and scales it 1.6x onto the 1280x800 panel:
//! same five nodes, same content density, 16 px of slack top and
//! bottom, Battery still paging 5 packs at a time, Solar showing only
//! PV1/PV2 totals. It fills the width, but it does not use the bigger
//! canvas for anything.
//!
//! This module lays the same clean-room UI out *natively* for
//! 1280x800: the framebuffer is drawn in physical coordinates
//! (identity `CrowScale`, no upscaling), type is one step larger
//! throughout, and the extra room carries more real data:
//!
//! - Flow Solar card shows all four strings individually (S1-S4 with
//!   kW and volts) instead of the PV1/PV2 MPPT totals - strings still
//!   appear only here, never on the inverter card (dedup rule holds).
//! - Flow Inverter card adds per-MPPT volts, inverter temperature,
//!   live AC volts/Hz, and grid presence.
//! - Flow Home card adds peak and average load today.
//! - Flow Generator card adds start count and AC volts.
//! - Flow Battery card adds bus volts to the stored-energy line.
//! - Battery detail cards are taller and add per-pack cycles and
//!   voltage deviation from the 53.0 V centre (still 5 per page).
//! - History chart is taller with 1 kW gridlines and larger labels.
//! - Strip, drawer, and buttons are all larger targets. There is
//!   no bottom tabbar: navigation is hamburger-only (the drawer
//!   already carried every destination), and the reclaimed height
//!   goes to taller cards and larger type.
//!
//! The wireframe text-only UI (`screens.rs`) is still the boot
//! default; the clean-room UI stays a switchable option from the AGC
//! menu, exactly as the backport. Generator Start/Stop stays LOCKED
//! on its own screen only - no write path anywhere in this crate.
//!
//! Text is the pre-rasterized Inter atlas (`crate::font::AtlasFont`)
//! through `CrowFb`, same as the backport: this module draws with an
//! identity `CrowScale`, so its scales (2, 3, 4, 6, 8, 9, 14) ARE the
//! physical scales and `build.rs` bakes them at 1280x800 size - smooth
//! anti-aliased type, never the 5x7 bitmap font. The drawer carries
//! the same DEVICES brand-selection rows as the backport.
//!
//! Dispatch lives in `crow_screens::render` / `hit_at_physical`:
//! 1280x800 goes here, 800x480 keeps the scaled backport, so the
//! small panel is untouched by this module.

use crate::crow_screens::{wrap, Action, CrowFb, CrowScale, CrowScreen, Rect, Ui};
use crate::crow_theme::{Palette, Theme};
use crate::network::{self, NetGeom};
use open_solar_esp32_common::demo;
use open_solar_esp32_common::fb::Fb;
use open_solar_esp32_common::selection::BrandSelection;
use open_solar_esp32_model as m;

/// Panel width (px).
pub const W: i32 = 1280;
/// Panel height (px).
pub const H: i32 = 800;
/// Status strip height (px).
pub const STRIP_H: i32 = 72;
/// Side margin (px).
pub const MARGIN: i32 = 16;
/// Drawer width (px).
pub const DRAWER_W: i32 = 420;

/// All hit-testable rectangles, native 1280x800 coordinates.
pub struct Layout {
    pub hamburger: Rect,
    pub flow_solar: Rect,
    pub flow_inv: Rect,
    pub flow_home: Rect,
    pub flow_gen: Rect,
    pub flow_batt: Rect,
    pub gen_button: Rect,
    pub pager_prev: Rect,
    pub pager_next: Rect,
    pub pager_pill: Rect,
    pub drawer_close: Rect,
    pub drawer_items: [Rect; 8],
    pub brand_inv_row: Rect,
    pub brand_batt_row: Rect,
    pub theme_light_btn: Rect,
    pub theme_dark_btn: Rect,
    pub theme_eink_btn: Rect,
}

impl Layout {
    pub fn for_1280x800() -> Self {
        Self {
            hamburger: Rect::new(16, 8, 56, 56),
            // No bottom tabbar: content runs to a 16 px bottom
            // margin, cards and type scaled up to fill the height.
            flow_solar: Rect::new(16, 88, 384, 336),
            flow_inv: Rect::new(416, 88, 448, 336),
            flow_home: Rect::new(880, 88, 384, 336),
            flow_gen: Rect::new(16, 440, 384, 344),
            flow_batt: Rect::new(416, 440, 848, 344),
            gen_button: Rect::new(40, 585, 260, 72),
            // Large pill pager buttons (Kiel, Dec 11): 200x72 touch
            // targets filling the row below the pack cards (end
            // y=680), PAGE pill the same height.
            pager_prev: Rect::new(320, 700, 200, 72),
            pager_next: Rect::new(760, 700, 200, 72),
            pager_pill: Rect::new(536, 700, 208, 72),
            drawer_close: Rect::new(348, 10, 56, 56),
            // Drawer rows stretch to fill the full drawer height:
            // seven nav rows (NETWORK joined Dec 12), two 62 px
            // brand rows, theme buttons, no dead space at the bottom.
            drawer_items: [
                Rect::new(16, 84, 388, 46),
                Rect::new(16, 136, 388, 46),
                Rect::new(16, 188, 388, 46),
                Rect::new(16, 240, 388, 46),
                Rect::new(16, 292, 388, 46),
                Rect::new(16, 344, 388, 46),
                Rect::new(16, 396, 388, 46),
                Rect::new(16, 448, 388, 46),
            ],
            brand_inv_row: Rect::new(16, 546, 388, 62),
            brand_batt_row: Rect::new(16, 616, 388, 62),
            theme_light_btn: Rect::new(24, 716, 120, 56),
            theme_dark_btn: Rect::new(152, 716, 120, 56),
            theme_eink_btn: Rect::new(280, 716, 120, 56),
        }
    }
}

/// Identity-scaled `CrowFb`: logical coordinates ARE physical pixels.
fn cfb(fb: &mut Fb) -> CrowFb<'_> {
    CrowFb::new(
        fb,
        CrowScale {
            kx: 1.0,
            ky: 1.0,
            ox: 0,
            oy: 0,
        },
    )
}

fn fmt1(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1}", x),
        None => "—".to_string(),
    }
}

fn kw(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KW", x),
        None => "— KW".to_string(),
    }
}

fn kwh(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{:.1} KWH", x),
        None => "— KWH".to_string(),
    }
}

/// First string voltage on an MPPT (1 or 2), if any string reports.
fn mppt_volts(s: &m::SystemState, mppt: u8) -> Option<f32> {
    s.strings
        .iter()
        .flatten()
        .find(|st| st.mppt == mppt)
        .map(|st| st.volts)
}

// ---------------------------------------------------------------------------
// Render entry point
// ---------------------------------------------------------------------------

/// Render the native hi-res clean-room UI into a 1280x800 framebuffer.
pub fn render(fb: &mut Fb, s: &m::SystemState, ui: &Ui) {
    let mut c = cfb(fb);
    render_inner(&mut c, s, ui);
}

fn render_inner(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui) {
    let pal = ui.theme.palette();
    fb.clear_with(pal.bg);
    match ui.screen {
        CrowScreen::Flow => render_flow(fb, s, ui, &pal),
        CrowScreen::Charging => render_charging(fb, s, ui, &pal),
        CrowScreen::Battery => render_battery(fb, s, ui, &pal),
        CrowScreen::History => render_history(fb, s, ui, &pal),
        CrowScreen::Generator => render_generator(fb, s, ui, &pal),
        CrowScreen::Inverter => render_inverter_detail(fb, s, ui, &pal),
        CrowScreen::Network => {
            network::render_crow(fb, s, &ui.net, &NetGeom::crow_1280x800(), &pal)
        }
    }
    render_strip(fb, s, ui, &pal);
    if ui.drawer_open {
        render_drawer(fb, s, ui, &pal);
    }
    // Keyboard overlay last: it covers the bottom of the screen
    // while editing.
    if ui.screen == CrowScreen::Network {
        network::render_crow_keyboard(fb, s, &ui.net, &NetGeom::crow_1280x800(), &pal);
    }
}

/// Card outline in the theme's weight, with the node colour on top in
/// colour themes. E-ink: plain 3 px black outline (colour is black).
fn card_outline(fb: &mut CrowFb, r: Rect, pal: &Palette) {
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.panel);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
}

/// Coloured top rule on a flow card (colour themes only; E-ink has no
/// colour to rule with - the outline carries it).
fn top_rule(fb: &mut CrowFb, r: Rect, c: u16, pal: &Palette) {
    if pal.outline_w == 1 {
        fb.fill_rect(r.x, r.y, r.w, 5, c);
    }
}

fn section_header(fb: &mut CrowFb, title: &str, sub: &[&str], pal: &Palette) {
    fb.text(MARGIN, 80, title, 6, pal.ink);
    let mut y = 124;
    for line in sub {
        fb.text(MARGIN, y, line, 4, pal.muted);
        y += 34;
    }
}

// ---------------------------------------------------------------------------
// Status strip
// ---------------------------------------------------------------------------

fn render_strip(fb: &mut CrowFb, s: &m::SystemState, _ui: &Ui, pal: &Palette) {
    fb.fill_rect(0, 0, W, STRIP_H, pal.panel);
    fb.hline(0, W - 1, STRIP_H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.hline(0, W - 1, STRIP_H - 2, pal.line);
        fb.hline(0, W - 1, STRIP_H - 3, pal.line);
    }

    // Hamburger (56x56).
    let ham = Layout::for_1280x800().hamburger;
    fb.rect_thick(ham.x, ham.y, ham.w, ham.h, pal.line, pal.outline_w);
    for i in 0..3 {
        let y = ham.y + 16 + i * 11;
        fb.fill_rect(ham.x + 13, y, 30, 4, pal.ink);
    }

    // State word + dot.
    let running = demo::gen_running(s.gen_kw);
    let (word, dot_c) = if running {
        ("GEN RUNNING", pal.gen)
    } else {
        match demo::batt_direction(s.batt_kw).0 {
            "CHARGING" => ("CHARGING", pal.batt),
            "DISCHARGING" => ("DISCHARGING", pal.batt),
            _ => ("IDLE", pal.muted),
        }
    };
    if pal.outline_w > 1 {
        // E-ink: square dot, diamond when the generator runs.
        if running {
            fb.diamond(96, 36, 9, pal.ink);
        } else {
            fb.fill_rect(87, 27, 18, 18, pal.ink);
        }
    } else {
        fb.disc(96, 36, 8, dot_c);
    }
    fb.text(116, 26, word, 3, pal.ink);

    // Right-aligned group: alarm pill | freshness | clock.
    let clock = &s.clock_hhmm;
    let clock_w = fb.text_width(clock, 3);
    let clock_x = W - MARGIN - clock_w;
    fb.text(clock_x, 26, clock, 3, pal.ink);

    let fresh: String = if s.demo_mode {
        if pal.outline_w > 1 {
            "DEMO - STATIC".to_string()
        } else {
            "DEMO - SAMPLE".to_string()
        }
    } else if pal.outline_w > 1 {
        "STATIC - FULL REFRESH".to_string()
    } else {
        let secs = match s.inverter_ts_ms {
            Some(ts) => (s.now_ms.saturating_sub(ts) / 1000).min(99),
            None => 0,
        };
        format!("LIVE - {} S AGO", secs)
    };
    let fresh_w = fb.text_width(&fresh, 3);
    let fresh_x = clock_x - 20 - fresh_w;
    // Freshness dot (green in colour themes; E-ink has none - the word
    // carries it).
    if pal.outline_w == 1 {
        fb.disc(fresh_x - 16, 36, 5, pal.alarm_dot);
    }
    fb.text(fresh_x, 26, &fresh, 3, pal.muted);

    // Alarm pill: worst alarm only (none in demo - "✓ NO ALARMS").
    let pill_text = "✓ NO ALARMS";
    let pill_w = fb.text_width(pill_text, 3) + 32;
    let pill_x = fresh_x - 32 - pill_w;
    fb.fill_rect(pill_x, 14, pill_w, 44, pal.alarm_bg);
    fb.rect_thick(pill_x, 14, pill_w, 44, pal.line, pal.outline_w);
    fb.text_center(pill_x + pill_w / 2, 26, pill_text, 3, pal.alarm_ink);
}

// ---------------------------------------------------------------------------
// Flow (home)
// ---------------------------------------------------------------------------

fn render_flow(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_1280x800();

    // Flow lines BEHIND the cards (visible only in the gaps, as in the
    // mockup). Arrowheads point into the receiving node.
    draw_flow_lines(fb, s, ui, pal);

    // Solar (top-left): all four strings individually - strings appear
    // only here, never on the inverter card.
    let r = lay.flow_solar;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.solar, pal);
    fb.text(r.x + 16, r.y + 18, "SOLAR", 4, pal.muted);
    fb.text(r.x + 16, r.y + 58, &kw(s.solar_kw), 9, pal.ink);
    fb.text(
        r.x + 16,
        r.y + 140,
        &format!("{} TODAY", kwh(s.solar_today_kwh)),
        4,
        pal.muted,
    );
    for (i, st) in s.strings.iter().enumerate() {
        let line = match st {
            Some(st) => format!("S{}  {:.1} KW   {:.0} V", i + 1, st.kw, st.volts),
            None => format!("S{} —", i + 1),
        };
        fb.text(r.x + 16, r.y + 186 + (i as i32) * 36, &line, 4, pal.muted);
    }

    // Inverter (top-centre, dark card in Light, light card in Dark).
    let r = lay.flow_inv;
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.inv_bg);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    fb.text(
        r.x + 16,
        r.y + 18,
        &format!("INVERTER - {}", sel.inverter_model_short()),
        4,
        pal.inv_label,
    );
    let dir = if demo::gen_running(s.gen_kw) {
        "GEN / BATTERY"
    } else if demo::batt_direction(s.batt_kw).0 == "DISCHARGING" {
        "BATTERY / HOME"
    } else {
        "SOLAR / BATTERY"
    };
    fb.text(r.x + 16, r.y + 60, dir, 6, pal.inv_ink);
    fb.text(
        r.x + 16,
        r.y + 126,
        "OUT 120/240 V - 60 HZ",
        4,
        pal.inv_label,
    );
    let sc = demo::self_consumed_pct(s.load_today_kwh, s.solar_today_kwh);
    let sc_line = match sc {
        Some(v) => format!("SELF-CONSUMED TODAY {:.0}%", v),
        None => "SELF-CONSUMED TODAY —%".to_string(),
    };
    fb.text(r.x + 16, r.y + 160, &sc_line, 3, pal.inv_label);
    let mppt_line = format!(
        "MPPT1 {} V  MPPT2 {} V",
        mppt_volts(s, 1).map_or("—".to_string(), |v| format!("{:.0}", v)),
        mppt_volts(s, 2).map_or("—".to_string(), |v| format!("{:.0}", v)),
    );
    fb.text(r.x + 16, r.y + 194, &mppt_line, 3, pal.inv_label);
    let temp_line = match s.inv_temp_c {
        Some(t) => format!("INV TEMP {:.0} C", t),
        None => "INV TEMP — C".to_string(),
    };
    fb.text(r.x + 16, r.y + 228, &temp_line, 3, pal.inv_label);
    let ac_line = format!("AC OUT {} V - {} HZ", fmt1(s.ac_v), fmt1(s.ac_hz),);
    fb.text(r.x + 16, r.y + 262, &ac_line, 3, pal.inv_label);
    let grid_line = format!("GRID {}", kw(s.grid_kw));
    fb.text(r.x + 16, r.y + 296, &grid_line, 4, pal.inv_label);

    // Home load (top-right).
    let r = lay.flow_home;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.home, pal);
    if pal.outline_w > 1 {
        // E-ink: home node is double-ruled.
        fb.rect1(r.x + 6, r.y + 6, r.w - 12, r.h - 12, pal.line);
    }
    fb.text(r.x + 16, r.y + 18, "HOME LOAD", 4, pal.muted);
    fb.text(r.x + 16, r.y + 58, &kw(s.load_kw), 9, pal.ink);
    fb.text(
        r.x + 16,
        r.y + 140,
        &format!("{} TODAY", kwh(s.load_today_kwh)),
        4,
        pal.muted,
    );
    let discharge = match s.batt_kw {
        Some(kw) if kw < 0.0 => -kw,
        _ => 0.0,
    };
    fb.text(
        r.x + 16,
        r.y + 186,
        &format!("BACKUP {:.1} KW", discharge),
        4,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 224,
        &format!("PEAK TODAY {} KW", fmt1(s.load_peak_kw)),
        4,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 262,
        &format!("AVG {} KW", fmt1(s.load_avg_kw)),
        4,
        pal.muted,
    );

    // Generator (bottom-left).
    let r = lay.flow_gen;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.gen, pal);
    if pal.outline_w > 1 && !demo::gen_running(s.gen_kw) {
        // E-ink: generator node is dashed while idle.
        fb.rect_dashed(r.x, r.y, r.w, r.h, pal.line, 10);
    }
    fb.text(r.x + 16, r.y + 18, "GENERATOR", 4, pal.muted);
    if demo::gen_running(s.gen_kw) {
        fb.text(r.x + 16, r.y + 60, "RUNNING", 8, pal.ink);
        fb.text(r.x + 16, r.y + 140, &kw(s.gen_kw), 6, pal.ink);
    } else {
        fb.text(r.x + 16, r.y + 58, "OFF", 9, pal.ink);
        fb.text(r.x + 16, r.y + 140, &kw(s.gen_kw), 6, pal.ink);
    }
    fb.text(
        r.x + 16,
        r.y + 196,
        if demo::gen_running(s.gen_kw) {
            "CHARGING BATTERY"
        } else {
            "STANDBY"
        },
        4,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 232,
        &format!("{} H RUN TOTAL", s.gen_runtime_h),
        4,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 268,
        &format!("STARTS {}", s.gen_starts),
        4,
        pal.muted,
    );
    let gen_v_line = match s.gen_v {
        Some(v) if v > 0.0 => format!("AC {:.0} V", v),
        _ => "AC — V".to_string(),
    };
    fb.text(r.x + 16, r.y + 304, &gen_v_line, 4, pal.muted);

    // Battery (bottom, spanning columns 2-3). SoC is the largest number
    // on the screen.
    let r = lay.flow_batt;
    card_outline(fb, r, pal);
    top_rule(fb, r, pal.batt, pal);
    fb.text(r.x + 16, r.y + 18, "BATTERY", 4, pal.muted);
    fb.text(
        r.x + 16,
        r.y + 56,
        &match s.batt_soc {
            Some(v) => format!("{:.0}%", v),
            None => "—%".to_string(),
        },
        14,
        pal.ink,
    );
    let (dir_word, dir_kw) = demo::batt_direction(s.batt_kw);
    let dir_line = if dir_word == "IDLE" {
        format!("{} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    } else if dir_word == "CHARGING" {
        format!("▲ {} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    } else {
        format!("▼ {} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs())))
    };
    fb.text(r.x + 280, r.y + 64, &dir_line, 6, pal.batt);
    // Progress bar (SoC).
    let bar = Rect::new(r.x + 280, r.y + 160, 520, 28);
    fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, pal.outline_w);
    let frac = s.batt_soc.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
    let fill_w = ((bar.w - 2 * pal.outline_w) as f32 * frac) as i32;
    if fill_w > 0 {
        fb.fill_rect(
            bar.x + pal.outline_w,
            bar.y + pal.outline_w,
            fill_w,
            bar.h - 2 * pal.outline_w,
            pal.batt,
        );
    }
    fb.text(
        r.x + 280,
        r.y + 206,
        "10 X RX-LFP48100 - RESERVE 20%",
        4,
        pal.muted,
    );
    fb.text(
        r.x + 280,
        r.y + 244,
        &format!("{} OF 51.2 KWH STORED", fmt1(s.batt_kwh)),
        4,
        pal.muted,
    );
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    let eta_line = match eta {
        Some(h) => format!("BUS {} V - ETA {:.1} H TO FULL", fmt1(s.batt_v), h),
        None => format!("BUS {} V - NOT CHARGING", fmt1(s.batt_v)),
    };
    fb.text(r.x + 280, r.y + 282, &eta_line, 4, pal.muted);
}

/// Flow lines in the gaps between cards, with arrowheads. Colour themes
/// add crawling dots on the active paths; E-ink is static arrowheads.
fn draw_flow_lines(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    // Segments are source -> target, so the crawl dot and the arrowhead
    // both travel toward the receiving node.
    let running = demo::gen_running(s.gen_kw);
    let (dir_word, _) = demo::batt_direction(s.batt_kw);
    let charging = dir_word == "CHARGING";
    let segs: [(i32, i32, i32, i32, u16, bool, &str); 4] = [
        (400, 256, 414, 256, pal.solar, true, "right"), // solar -> inverter
        (866, 256, 878, 256, pal.home, true, "right"),  // inverter -> home
        (640, 426, 640, 438, pal.batt, charging, "down"), // inverter -> battery
        (208, 438, 208, 426, pal.gen, running, "up"),   // generator -> inverter
    ];
    for (x0, y0, x1, y1, c, active, dir) in segs {
        if active {
            fb.line(x0, y0, x1, y1, c, false);
        } else {
            // Idle path: dashed (E-ink) or thin muted (colour themes).
            if pal.outline_w > 1 {
                fb.line_dashed(x0, y0, x1, y1, c, 5);
            } else {
                fb.line(x0, y0, x1, y1, pal.muted, false);
            }
        }
        // Arrowhead at the receiving end, fully inside the gap.
        let (ax, ay) = match dir {
            "right" => (x1 - 5, y1),
            "down" => (x1, y1 - 5),
            _ => (x1, y1 + 5), // "up": apex points up, base below
        };
        fb.triangle(ax, ay, 5, dir, c);
        // Crawling dot on active paths (colour themes only).
        if pal.flow_dots && active {
            let len = ((x1 - x0).abs() + (y1 - y0).abs()).max(1);
            let t = ((ui.anim_ms / 60) % len as u64) as i32;
            let (dx, dy) = if x1 != x0 {
                (x0 + t * (x1 - x0).signum(), y0)
            } else {
                (x0, y0 + t * (y1 - y0).signum())
            };
            fb.disc(dx, dy, 4, c);
        }
    }
}

// ---------------------------------------------------------------------------
// Charging (drawer only)
// ---------------------------------------------------------------------------

fn render_charging(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let _ = ui;
    section_header(
        fb,
        "CHARGING",
        &["WHERE THE BATTERY CHARGE IS COMING FROM, AND HOW LONG IS LEFT"],
        pal,
    );
    let cards = [
        Rect::new(16, 196, 616, 272),
        Rect::new(648, 196, 616, 272),
        Rect::new(16, 484, 616, 300),
        Rect::new(648, 484, 616, 300),
    ];
    // Card 1: charge rate.
    let r = cards[0];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "CHARGE RATE", 4, pal.muted);
    fb.text(r.x + 16, r.y + 60, &kw(s.batt_kw), 8, pal.ink);
    for (i, line) in wrap(
        fb,
        "INTO THE BATTERY BANK RIGHT NOW - DIRECTION IS ALWAYS A WORD: CHARGING OR DISCHARGING",
        580,
        4,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
    }
    // Card 2: source.
    let r = cards[1];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "SOURCE", 4, pal.muted);
    fb.text(r.x + 16, r.y + 60, "SOLAR FIRST", 8, pal.ink);
    for (i, line) in wrap(
        fb,
        "SOLAR SURPLUS CHARGES THE BANK; THE GENERATOR ONLY ADDS CHARGE WHILE IT IS RUNNING.",
        580,
        4,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
    }
    // Card 3: time to full.
    let r = cards[2];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "TIME TO FULL", 4, pal.muted);
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    fb.text(
        r.x + 16,
        r.y + 60,
        &match eta {
            Some(h) => format!("{:.1} H", h),
            None => "— H".to_string(),
        },
        8,
        pal.ink,
    );
    for (i, line) in wrap(
        fb,
        "AT THE CURRENT CHARGE RATE - RESERVE FLOOR STAYS AT 20%",
        580,
        4,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
    }
    // Card 4: stored now.
    let r = cards[3];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "STORED NOW", 4, pal.muted);
    fb.text(
        r.x + 16,
        r.y + 60,
        &format!("{} KWH", fmt1(s.batt_kwh)),
        8,
        pal.ink,
    );
    for (i, line) in wrap(
        fb,
        "OF 51.2 KWH TOTAL ACROSS 10 X RX-LFP48100 PACKS",
        580,
        4,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
    }
}

/// One large pill-shaped pager button: filled accent when enabled,
/// muted outline when disabled, label centred. Drawn as a rect with
/// semicircular ends (discs at both ends).
fn pager_button(fb: &mut CrowFb, r: Rect, label: &str, enabled: bool, pal: &Palette) {
    let rad = r.h / 2;
    let cy = r.y + rad;
    if enabled {
        fb.fill_rect(r.x + rad, r.y, r.w - 2 * rad, r.h, pal.accent);
        fb.disc(r.x + rad, cy, rad, pal.accent);
        fb.disc(r.x + r.w - rad, cy, rad, pal.accent);
        fb.text_center(r.cx(), r.y + 16, label, 6, pal.bg);
    } else {
        fb.disc_outline(r.x + rad, cy, rad, pal.muted);
        fb.disc_outline(r.x + r.w - rad, cy, rad, pal.muted);
        // Cover the inner halves of the two circles so only the
        // pill outline remains, then redraw the straight edges.
        fb.fill_rect(r.x + rad, r.y + 1, r.w - 2 * rad, r.h - 2, pal.bg);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y, pal.muted);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y + r.h - 1, pal.muted);
        fb.text_center(r.cx(), r.y + 16, label, 6, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Battery detail (10 packs, 5 per page)
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_1280x800();
    section_header(
        fb,
        "BATTERY - 10 PACKS",
        &[
            "51.2 V NOMINAL - 1,000 AH - 51.2 KWH TOTAL",
            "TAP PREV OR NEXT TO FLIP PACKS",
        ],
        pal,
    );
    let page = (ui.battery_page as usize).min(1);
    for i in 0..5 {
        let idx = page * 5 + i;
        let x = 16 + (i as i32) * 252;
        let r = Rect::new(x, 188, 236, 492);
        card_outline(fb, r, pal);
        fb.text(r.x + 12, r.y + 18, &format!("PACK {}", idx + 1), 4, pal.ink);
        fb.text(r.x + 12, r.y + 56, "RX-LFP48100", 4, pal.muted);
        let pack = s.packs[idx];
        let soc = pack.map(|p| p.soc).unwrap_or(0.0);
        fb.text(
            r.x + 12,
            r.y + 104,
            &match pack {
                Some(p) => format!("{:.0}%", p.soc),
                None => "—%".to_string(),
            },
            9,
            pal.batt,
        );
        // SoC bar.
        let bar = Rect::new(r.x + 12, r.y + 196, 212, 20);
        fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, 1);
        let fill_w = ((bar.w - 2) as f32 * (soc.clamp(0.0, 100.0) / 100.0)) as i32;
        if fill_w > 0 {
            fb.fill_rect(bar.x + 1, bar.y + 1, fill_w, bar.h - 2, pal.batt);
        }
        let volts = match pack {
            Some(p) => format!("{:.1}V {}C", p.volts, p.temp_c as i32),
            None => "— V — C".to_string(),
        };
        fb.text(r.x + 12, r.y + 238, &volts, 4, pal.muted);
        // Pack health from the model's deviation rule (nominal within
        // 0.1 V of the 53.0 V mini-track centre).
        let health_word = match pack {
            None => "-",
            Some(p) if demo::pack_healthy(&p) => "HEALTHY",
            Some(_) => "CHECK",
        };
        fb.text(r.x + 12, r.y + 280, health_word, 4, pal.muted);
        // Hi-res extras: cycle count and voltage deviation from centre.
        let cycles = match pack {
            Some(p) => format!("CYCLES {}", p.cycles),
            None => "CYCLES —".to_string(),
        };
        fb.text(r.x + 12, r.y + 322, &cycles, 4, pal.muted);
        let dev = match pack {
            Some(p) => format!("DEV {:+.1} V", p.deviation_v()),
            None => "DEV — V".to_string(),
        };
        fb.text(r.x + 12, r.y + 364, &dev, 4, pal.muted);
        // Voltage-deviation mini track: -0.5..+0.5 V around the
        // 53.0 V centre, centre tick marked, pack position filled.
        let track = Rect::new(r.x + 12, r.y + 414, 212, 14);
        fb.rect_thick(track.x, track.y, track.w, track.h, pal.line, 1);
        let cx = track.x + track.w / 2;
        fb.vline(cx, track.y, track.y + track.h - 1, pal.line);
        if let Some(p) = pack {
            let frac = (p.deviation_v() + 0.5).clamp(0.0, 1.0);
            let mx = track.x + 1 + ((track.w - 2) as f32 * frac) as i32;
            fb.fill_rect(mx - 2, track.y - 3, 5, track.h + 6, pal.batt);
        }
        fb.text(r.x + 12, r.y + 440, "-0.5V", 3, pal.muted);
        fb.text_right(r.x + r.w - 12, r.y + 440, "+0.5V", 3, pal.muted);
    }

    // Pager: large pill buttons flanking the dark "PAGE n OF 2"
    // pill. Enabled = accent fill, disabled = muted outline; the
    // whole 200x72 rect is the touch target.
    pager_button(fb, lay.pager_prev, "< PREV", page == 1, pal);
    pager_button(fb, lay.pager_next, "NEXT >", page == 0, pal);
    let pill = lay.pager_pill;
    fb.fill_rect(pill.x, pill.y, pill.w, pill.h, pal.ink);
    fb.text_center(
        pill.cx(),
        pill.y + 22,
        &format!("PAGE {} OF 2", page + 1),
        4,
        pal.bg,
    );
}

// ---------------------------------------------------------------------------
// Battery history
// ---------------------------------------------------------------------------

fn render_history(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let _ = ui;
    section_header(
        fb,
        "TODAY - POWER AND CHARGE",
        &["KW IS THE RATE NOW - KWH IS THE TOTAL OVER TIME"],
        pal,
    );
    let card = Rect::new(16, 172, 1248, 500);
    card_outline(fb, card, pal);

    // Plot area: x 96..1264, y 208..620 (0..6 kW).
    let px0 = 96i32;
    let px1 = 1264i32;
    let py_top = 208i32;
    let py_bot = 620i32;
    let y_of = |kw: f32| -> i32 {
        py_bot - ((kw.clamp(0.0, 6.0) / 6.0) * (py_bot - py_top) as f32) as i32
    };
    let x_of = |i: usize| -> i32 { px0 + (i as i32) * (px1 - px0) / 16 };

    let (solar, home, batt) = demo::history_curves(s);
    // Solar: filled under-curve in colour themes, dashed in E-ink.
    // (Fill first, gridlines after, so the fill cannot paint over them.)
    let solar_pts: Vec<(i32, i32)> = (0..17).map(|i| (x_of(i), y_of(solar[i]))).collect();
    if pal.outline_w > 1 {
        fb.polyline_dashed(&solar_pts, pal.solar, 8);
    } else {
        // Simple scanline fill: fill between curve and bottom per x.
        for i in 0..16 {
            let (x0, y0) = solar_pts[i];
            let (x1, y1) = solar_pts[i + 1];
            let steps = (x1 - x0).max(1);
            for k in 0..=steps {
                let x = x0 + k;
                let y = y0 + (y1 - y0) * k / steps;
                fb.vline(x, y, py_bot, pal.solar_tint);
            }
        }
        fb.polyline(&solar_pts, pal.solar, false);
    }
    // Gridlines at 0..6 kW, every 1 kW.
    for g in [0.0f32, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0] {
        let y = y_of(g);
        fb.hline(px0, px1, y, pal.line);
        fb.text(16, y - 12, &format!("{} KW", g as i32), 4, pal.muted);
    }
    // X labels.
    for (h, x) in [(6, 124), (10, 389), (14, 682), (18, 975)] {
        fb.text(x - 30, 632, &format!("{:02}:00", h), 4, pal.muted);
    }
    // Last label right-aligned to the plot edge (centring it would run
    // off the frame).
    fb.text_right(px1, 632, "22:00", 4, pal.muted);
    // Home: solid blue.
    let home_pts: Vec<(i32, i32)> = (0..17).map(|i| (x_of(i), y_of(home[i]))).collect();
    fb.polyline(&home_pts, pal.home, false);
    // Battery: SoC plotted on the kW axis (soc/100 * 6). Thick in E-ink.
    let batt_pts: Vec<(i32, i32)> = (0..17)
        .map(|i| (x_of(i), y_of(batt[i] / 100.0 * 6.0)))
        .collect();
    fb.polyline(&batt_pts, pal.batt, pal.outline_w > 1);

    // Legend, one row under the card. Line styles are E-ink-only:
    // in colour themes every sample is a solid line in its node colour
    // (the mockup's "dashed in E-ink" note); in E-ink, solar is dashed
    // and battery is thick.
    let eink = pal.outline_w > 1;
    let ly = 712;
    let mut lx = 16;
    let entries: [(&str, u16, &str); 3] = [
        ("SOLAR", pal.solar, if eink { "dashed" } else { "solid" }),
        ("HOME", pal.home, "solid"),
        ("BATTERY", pal.batt, if eink { "thick" } else { "solid" }),
    ];
    for (name, c, style) in entries {
        // Line sample.
        let sy = ly + 13;
        match style {
            "dashed" => fb.hline_dashed(lx, lx + 28, sy, c, 5),
            "thick" => {
                fb.hline(lx, lx + 28, sy - 1, c);
                fb.hline(lx, lx + 28, sy, c);
                fb.hline(lx, lx + 28, sy + 1, c);
            }
            _ => fb.hline(lx, lx + 28, sy, c),
        }
        lx += 36;
        let val = match name {
            "SOLAR" => format!("{} {}", name, kwh(s.solar_today_kwh)),
            "HOME" => format!("{} {}", name, kwh(s.load_today_kwh)),
            _ => format!("{} {:.0}% TO {:.0}%", name, batt[0], batt[16]),
        };
        fb.text(lx, ly, &val, 4, pal.ink);
        lx += fb.text_width(&val, 4) + 40;
    }
}

// ---------------------------------------------------------------------------
// Generator
// ---------------------------------------------------------------------------

fn render_generator(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_1280x800();
    let _ = ui;
    section_header(
        fb,
        "GENERATOR",
        &[
            "START / STOP LIVES HERE, REACHED FROM THE MENU",
            "KEPT OFF THE HOME SCREEN",
        ],
        pal,
    );
    let cards = [
        Rect::new(16, 196, 616, 272),
        Rect::new(648, 196, 616, 272),
        Rect::new(16, 484, 616, 300),
        Rect::new(648, 484, 616, 300),
    ];
    let running = demo::gen_running(s.gen_kw);

    // Card 1: state.
    let r = cards[0];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "STATE", 4, pal.muted);
    if running {
        fb.text(r.x + 16, r.y + 60, "RUNNING", 8, pal.ink);
        for (i, line) in wrap(fb, &format!("{} - CHARGING BATTERY", kw(s.gen_kw)), 580, 3)
            .iter()
            .enumerate()
        {
            fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
        }
    } else {
        fb.text(r.x + 16, r.y + 60, "OFF", 9, pal.ink);
        for (i, line) in wrap(fb, &format!("{} - STANDBY", kw(s.gen_kw)), 580, 3)
            .iter()
            .enumerate()
        {
            fb.text(r.x + 16, r.y + 168 + i as i32 * 36, line, 4, pal.muted);
        }
    }

    // Card 2: run time.
    let r = cards[1];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "RUN TIME", 4, pal.muted);
    fb.text(
        r.x + 16,
        r.y + 60,
        &format!("{} H", s.gen_runtime_h),
        9,
        pal.ink,
    );
    fb.text(
        r.x + 16,
        r.y + 168,
        &format!("LAST RUN {}", s.gen_last_run.to_uppercase()),
        3,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 204,
        &format!("DURATION {}", s.gen_last_run_h_text().to_uppercase()),
        3,
        pal.muted,
    );
    fb.text(
        r.x + 16,
        r.y + 240,
        &format!("STARTS {}", s.gen_starts),
        4,
        pal.muted,
    );

    // Card 3: start / stop - the ONLY place this control exists.
    // LOCKED until a live Modbus link is verified (gen_locked).
    let r = cards[2];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "START / STOP", 4, pal.muted);
    let btn = lay.gen_button;
    let locked = s.gen_locked;
    let btn_c = if locked { pal.muted } else { pal.accent };
    fb.rect_thick(btn.x, btn.y, btn.w, btn.h, btn_c, 2);
    let btn_label = if running { "GEN STOP" } else { "GEN START" };
    fb.text_center(btn.cx(), btn.y + 24, btn_label, 4, btn_c);
    if locked {
        fb.text(btn.x + btn.w + 16, btn.y + 10, "LOCKED", 4, pal.warn);
        fb.text(btn.x + btn.w + 16, btn.y + 44, "NO LIVE LINK", 4, pal.warn);
    }
    fb.text(
        r.x + 16,
        r.y + 196,
        "LARGE CONTROL, 72 PX TARGET -",
        4,
        pal.muted,
    );
    fb.text(r.x + 16, r.y + 232, "ON THIS SCREEN ONLY", 4, pal.muted);

    // Card 4: quick charge.
    let r = cards[3];
    card_outline(fb, r, pal);
    fb.text(r.x + 16, r.y + 18, "QUICK CHARGE", 4, pal.muted);
    fb.text(r.x + 16, r.y + 60, "1 H", 9, pal.ink);
    fb.text(r.x + 16, r.y + 168, "AVAILABLE WHEN RUNNING", 4, pal.muted);
    for (i, line) in wrap(
        fb,
        "DIVERTS GENERATOR OUTPUT TO THE BATTERY BANK FOR 1 HOUR.",
        580,
        4,
    )
    .iter()
    .enumerate()
    {
        fb.text(r.x + 16, r.y + 200 + i as i32 * 36, line, 4, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Inverter detail at 1280x800: two labelled columns, paged.
// ---------------------------------------------------------------------------

fn render_inverter_detail(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    section_header(
        fb,
        &format!("INVERTER - {}", sel.inverter_model_short()),
        &["ALL READINGS - READ ONLY"],
        pal,
    );
    let rows = &s.detail_rows;
    if rows.is_empty() {
        fb.text(
            MARGIN,
            220,
            "NO DATA - INVERTER NOT ANSWERING",
            4,
            pal.muted,
        );
        return;
    }
    const PER_PAGE: usize = 24;
    let pages = rows.len().div_ceil(PER_PAGE).max(1);
    let page = (ui.detail_page as usize).min(pages - 1);
    for (i, row) in rows.iter().skip(page * PER_PAGE).take(PER_PAGE).enumerate() {
        let col = (i / 12) as i32;
        let x = MARGIN + col * 640;
        let y = 176 + (i % 12) as i32 * 40;
        fb.text(x, y, &row.label.to_uppercase(), 3, pal.ink);
        let vw = fb.text_width(&row.value, 3);
        fb.text(x + 608 - vw, y, &row.value, 3, pal.ink);
    }
    let lay = Layout::for_1280x800();
    for (r, label) in [(lay.pager_prev, "PREV"), (lay.pager_next, "NEXT")] {
        fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
        fb.text_center(r.cx(), r.y + 24, label, 4, pal.ink);
    }
    fb.text_center(
        lay.pager_pill.cx(),
        lay.pager_pill.y + 24,
        &format!("{} / {}", page + 1, pages),
        4,
        pal.muted,
    );
    if let Some(code) = s.fault_code {
        if code != 0 {
            fb.text(MARGIN, 700, &format!("FAULT {code}"), 4, pal.gen);
        }
    }
}

// ---------------------------------------------------------------------------
// Hamburger drawer
// ---------------------------------------------------------------------------

fn render_drawer(fb: &mut CrowFb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = Layout::for_1280x800();
    fb.fill_rect(0, 0, DRAWER_W, H, pal.panel);
    fb.vline(DRAWER_W - 1, 0, H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.vline(DRAWER_W - 2, 0, H - 1, pal.line);
        fb.vline(DRAWER_W - 3, 0, H - 1, pal.line);
    }
    fb.text(24, 20, "MENU", 6, pal.ink);
    let close = lay.drawer_close;
    fb.rect_thick(close.x, close.y, close.w, close.h, pal.line, pal.outline_w);
    fb.text_center(close.cx(), close.y + 16, "X", 4, pal.ink);

    // Seventh row switches back to the AGC wireframe UI (P4 only).
    let net_label = network::drawer_network_label(s);
    let items: [(&str, Option<CrowScreen>); 8] = [
        ("FLOW", Some(CrowScreen::Flow)),
        ("CHARGING", Some(CrowScreen::Charging)),
        ("BATTERY DETAIL", Some(CrowScreen::Battery)),
        ("BATTERY HISTORY", Some(CrowScreen::History)),
        ("GENERATOR", Some(CrowScreen::Generator)),
        ("INVERTER DETAIL", Some(CrowScreen::Inverter)),
        (net_label.as_str(), Some(CrowScreen::Network)),
        ("AGC UI", None),
    ];
    for (i, (label, sc)) in items.iter().enumerate() {
        let r = lay.drawer_items[i];
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        let c = match sc {
            Some(s) if ui.screen == *s => pal.accent,
            _ => pal.ink,
        };
        fb.text(r.x + 16, r.y + 13, label, 4, c);
        fb.text(r.x + r.w - 40, r.y + 13, ">", 4, pal.muted);
    }

    fb.hline(24, DRAWER_W - 24, 502, pal.line);
    fb.text(24, 514, "DEVICES (TAP)", 4, pal.muted);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    for (r, kind, value) in [
        (
            lay.brand_inv_row,
            format!("INVERTER - {}", sel.inverter_support_tag()),
            sel.inverter_name_fit(20),
        ),
        (
            lay.brand_batt_row,
            format!("BATTERY - {}", sel.battery_support_tag()),
            sel.battery_name_fit(20),
        ),
    ] {
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        fb.text(r.x + 16, r.y + 6, &kind, 3, pal.muted);
        fb.text(r.x + 16, r.y + 30, &value.to_uppercase(), 4, pal.ink);
        fb.text(r.x + r.w - 40, r.y + 21, ">", 4, pal.muted);
    }
    fb.text(24, 688, "DISPLAY THEME", 4, pal.muted);

    // Light / Dark / E-ink buttons. P4 difference from S3: there is no
    // outside theme switch on this panel, so all three buttons stay
    // enabled in every theme, E-ink included.
    let light_btn = lay.theme_light_btn;
    let dark_btn = lay.theme_dark_btn;
    let eink_btn = lay.theme_eink_btn;
    let draw_theme_btn = |fb: &mut CrowFb, r: Rect, label: &str, pressed: bool| {
        if pressed {
            fb.fill_rect(r.x, r.y, r.w, r.h, pal.ink);
            fb.text_center(r.cx(), r.y + 20, label, 4, pal.bg);
        } else {
            fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, 1);
            fb.text_center(r.cx(), r.y + 20, label, 4, pal.ink);
        }
    };
    draw_theme_btn(fb, light_btn, "LIGHT", ui.theme == Theme::Light);
    draw_theme_btn(fb, dark_btn, "DARK", ui.theme == Theme::Dark);
    draw_theme_btn(fb, eink_btn, "E-INK", ui.theme == Theme::EInk);
}

// ---------------------------------------------------------------------------
// Hit testing (native 1280x800 coordinates - no mapping needed)
// ---------------------------------------------------------------------------

// ESP-only entry (via crow_screens::hit_at_physical); host builds
// exercise it through the tests below.
#[cfg_attr(not(target_os = "espidf"), allow(dead_code))]
pub fn hit_at(x: i32, y: i32, s: &m::SystemState, ui: &Ui) -> Option<Action> {
    let lay = Layout::for_1280x800();
    hit_at_lay(x, y, s, ui, &lay)
}

fn hit_at_lay(x: i32, y: i32, s: &m::SystemState, ui: &Ui, lay: &Layout) -> Option<Action> {
    // Drawer first (it covers the left 33% of the screen).
    if ui.drawer_open {
        if lay.drawer_close.contains(x, y) {
            return Some(Action::CloseDrawer);
        }
        let screens = [
            CrowScreen::Flow,
            CrowScreen::Charging,
            CrowScreen::Battery,
            CrowScreen::History,
            CrowScreen::Generator,
            CrowScreen::Inverter,
            CrowScreen::Network,
        ];
        for (i, r) in lay.drawer_items.iter().enumerate() {
            if r.contains(x, y) {
                // Seventh row leaves the clean-room UI for the AGC UI.
                return Some(if i < 7 {
                    Action::Goto(screens[i])
                } else {
                    Action::SwitchToAgc
                });
            }
        }
        if lay.brand_inv_row.contains(x, y) {
            return Some(Action::CycleInverter);
        }
        if lay.brand_batt_row.contains(x, y) {
            return Some(Action::CycleBattery);
        }
        // P4: theme buttons work in every theme (no outside switch).
        if lay.theme_light_btn.contains(x, y) {
            return Some(Action::ThemeLight);
        }
        if lay.theme_dark_btn.contains(x, y) {
            return Some(Action::ThemeDark);
        }
        if lay.theme_eink_btn.contains(x, y) {
            return Some(Action::ThemeEink);
        }
        // Tap outside the drawer closes it.
        if x >= DRAWER_W {
            return Some(Action::CloseDrawer);
        }
        return None;
    }

    // Keyboard overlay first (covers the bottom while editing).
    if ui.screen == CrowScreen::Network {
        let g = NetGeom::crow_1280x800();
        if let Some(a) = network::keyboard_hit(s, &ui.net, &g, x, y) {
            return Some(Action::Net(a));
        }
    }

    if lay.hamburger.contains(x, y) {
        return Some(Action::OpenDrawer);
    }

    // Screen-specific targets.
    match ui.screen {
        CrowScreen::Flow => {
            if lay.flow_gen.contains(x, y) {
                return Some(Action::Goto(CrowScreen::Generator));
            }
            if lay.flow_batt.contains(x, y) {
                return Some(Action::Goto(CrowScreen::Battery));
            }
            None
        }
        CrowScreen::Battery => {
            if lay.pager_prev.contains(x, y) {
                return Some(Action::BatteryPagePrev);
            }
            if lay.pager_next.contains(x, y) {
                return Some(Action::BatteryPageNext);
            }
            None
        }
        CrowScreen::Inverter => {
            if lay.pager_prev.contains(x, y) {
                return Some(Action::DetailPrev);
            }
            if lay.pager_next.contains(x, y) {
                return Some(Action::DetailNext);
            }
            None
        }
        CrowScreen::Network => {
            network::network_hit(s, &ui.net, &NetGeom::crow_1280x800(), x, y).map(Action::Net)
        }
        CrowScreen::Generator => {
            if lay.gen_button.contains(x, y) {
                if s.gen_locked {
                    return Some(Action::GenLocked);
                }
                return Some(if demo::gen_running(s.gen_kw) {
                    Action::GenStop
                } else {
                    Action::GenStart
                });
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> m::SystemState {
        let mut s = m::sample_state();
        demo::tick_demo(&mut s, 120.0);
        s
    }

    fn render_all_themes(screen: CrowScreen) -> Vec<Fb> {
        let s = state();
        let mut out = Vec::new();
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let ui = Ui {
                screen,
                theme,
                ..Default::default()
            };
            let mut fb = Fb::new_sized(W as usize, H as usize);
            render(&mut fb, &s, &ui);
            assert!(
                !fb.clipped,
                "hires screen {:?} theme {:?} clipped",
                screen, theme
            );
            out.push(fb);
        }
        out
    }

    #[test]
    fn every_screen_renders_without_clipping_in_every_theme() {
        for sc in CrowScreen::ALL {
            render_all_themes(sc);
        }
    }

    #[test]
    fn drawer_and_battery_page_two_render_without_clipping() {
        let s = state();
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let mut fb = Fb::new_sized(W as usize, H as usize);
            let ui = Ui {
                screen: CrowScreen::Flow,
                theme,
                drawer_open: true,
                ..Default::default()
            };
            render(&mut fb, &s, &ui);
            assert!(!fb.clipped, "hires drawer theme {:?} clipped", theme);
            let mut fb = Fb::new_sized(W as usize, H as usize);
            let ui = Ui {
                screen: CrowScreen::Battery,
                theme,
                battery_page: 1,
                ..Default::default()
            };
            render(&mut fb, &s, &ui);
            assert!(
                !fb.clipped,
                "hires battery page 2 theme {:?} clipped",
                theme
            );
        }
    }

    #[test]
    fn running_generator_renders_without_clipping() {
        let mut s = state();
        s.gen_kw = Some(1.8);
        s.gen_v = Some(121.0);
        s.gen_locked = false;
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let mut fb = Fb::new_sized(W as usize, H as usize);
            let ui = Ui {
                screen: CrowScreen::Generator,
                theme,
                ..Default::default()
            };
            render(&mut fb, &s, &ui);
            assert!(
                !fb.clipped,
                "hires generator running theme {:?} clipped",
                theme
            );
            let mut fb = Fb::new_sized(W as usize, H as usize);
            let ui = Ui {
                screen: CrowScreen::Flow,
                theme,
                ..Default::default()
            };
            render(&mut fb, &s, &ui);
            assert!(
                !fb.clipped,
                "hires flow gen-running theme {:?} clipped",
                theme
            );
        }
    }

    #[test]
    fn eink_history_and_generator_clear_the_bottom_margin() {
        // No bottom tabbar (hamburger-only navigation): content runs
        // to the 16 px bottom margin and the margin strip itself
        // stays background in E-ink.
        let s = state();
        for sc in [CrowScreen::History, CrowScreen::Generator] {
            let ui = Ui {
                screen: sc,
                theme: Theme::EInk,
                ..Default::default()
            };
            let mut fb = Fb::new_sized(W as usize, H as usize);
            render(&mut fb, &s, &ui);
            assert!(!fb.clipped);
            let bg = Theme::EInk.palette().bg;
            for y in 786..800 {
                for x in 0..W as usize {
                    assert_eq!(
                        fb.buf[y as usize * W as usize + x],
                        bg,
                        "hires content at ({}, {}) in E-ink {:?}",
                        x,
                        y,
                        sc
                    );
                }
            }
        }
    }

    #[test]
    fn hit_testing_covers_the_main_paths() {
        let s = state();
        let ui = Ui::default();
        assert_eq!(hit_at(44, 36, &s, &ui), Some(Action::OpenDrawer));
        // No bottom tabbar: the old tab strip is card content now
        // (battery card), and the bottom margin hits nothing.
        assert_eq!(
            hit_at(800, 764, &s, &ui),
            Some(Action::Goto(CrowScreen::Battery))
        );
        assert_eq!(hit_at(160, 792, &s, &ui), None);
        // Flow generator card -> Generator screen.
        assert_eq!(
            hit_at(200, 550, &s, &ui),
            Some(Action::Goto(CrowScreen::Generator))
        );
        // Flow battery card -> Battery detail.
        assert_eq!(
            hit_at(800, 550, &s, &ui),
            Some(Action::Goto(CrowScreen::Battery))
        );
        // Generator button is locked in the sample state.
        let ui_gen = Ui {
            screen: CrowScreen::Generator,
            ..Default::default()
        };
        assert_eq!(hit_at(160, 620, &s, &ui_gen), Some(Action::GenLocked));
        // Pager buttons.
        let ui_batt = Ui {
            screen: CrowScreen::Battery,
            ..Default::default()
        };
        assert_eq!(
            hit_at(780, 736, &s, &ui_batt),
            Some(Action::BatteryPageNext)
        );
        assert_eq!(
            hit_at(500, 736, &s, &ui_batt),
            Some(Action::BatteryPagePrev)
        );
        // Whole pill rect is the target, corners included; the PAGE
        // pill between them and the gaps hit nothing.
        let lay = Layout::for_1280x800();
        assert_eq!((lay.pager_prev.w, lay.pager_prev.h), (200, 72));
        assert_eq!((lay.pager_next.w, lay.pager_next.h), (200, 72));
        assert_eq!(
            hit_at(345, 705, &s, &ui_batt),
            Some(Action::BatteryPagePrev)
        );
        assert_eq!(
            hit_at(935, 767, &s, &ui_batt),
            Some(Action::BatteryPageNext)
        );
        assert_eq!(hit_at(640, 736, &s, &ui_batt), None);
        assert_eq!(hit_at(528, 736, &s, &ui_batt), None);
        // Drawer: item -> Goto, outside tap -> CloseDrawer, sixth row
        // leaves the clean-room UI, theme buttons work in every theme.
        let ui_drawer = Ui {
            drawer_open: true,
            ..Default::default()
        };
        assert_eq!(
            hit_at(200, 107, &s, &ui_drawer),
            Some(Action::Goto(CrowScreen::Flow))
        );
        assert_eq!(
            hit_at(200, 159, &s, &ui_drawer),
            Some(Action::Goto(CrowScreen::Charging))
        );
        assert_eq!(hit_at(200, 471, &s, &ui_drawer), Some(Action::SwitchToAgc));
        assert_eq!(
            hit_at(200, 577, &s, &ui_drawer),
            Some(Action::CycleInverter)
        );
        assert_eq!(hit_at(200, 647, &s, &ui_drawer), Some(Action::CycleBattery));
        assert_eq!(hit_at(800, 300, &s, &ui_drawer), Some(Action::CloseDrawer));
        assert_eq!(hit_at(84, 742, &s, &ui_drawer), Some(Action::ThemeLight));
        assert_eq!(hit_at(340, 742, &s, &ui_drawer), Some(Action::ThemeEink));
        let ui_eink = Ui {
            drawer_open: true,
            theme: Theme::EInk,
            ..Default::default()
        };
        assert_eq!(hit_at(84, 742, &s, &ui_eink), Some(Action::ThemeLight));
    }

    #[test]
    fn hires_flow_differs_from_scaled_backport() {
        // The native layout must not be the 800x480 layout scaled up:
        // the two Flow renders at 1280x800 must differ in a large
        // fraction of pixels (counted, not dumped - the buffers are
        // 1M pixels each).
        let s = state();
        let ui = Ui::default();
        let mut fb_hi = Fb::new_sized(W as usize, H as usize);
        render(&mut fb_hi, &s, &ui);
        assert!(!fb_hi.clipped);
        let mut fb_scaled = Fb::new_sized(W as usize, H as usize);
        crate::crow_screens::render_scaled_1280_for_test(&mut fb_scaled, &s, &ui);
        assert!(!fb_scaled.clipped);
        let diff = fb_hi
            .buf
            .iter()
            .zip(fb_scaled.buf.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            diff > 100_000,
            "hi-res Flow differs from the scaled backport in only {} pixels",
            diff
        );
    }
}
