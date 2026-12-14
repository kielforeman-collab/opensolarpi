//! Clean-room small-panel screens (480x320, ESP32-S3).
//!
//! Purpose-built essentials layout for the cheap ~4-inch 480x320 IPS
//! capacitive-touch panel class (Kiel, Dec 11 2026; renders approved
//! "not bad" the same day — this module is that render made native).
//! It is NOT the 800x480 layout scaled down: type stays at physical
//! size (Inter atlas scales 2-5 + 8 for the SoC percentage, the same
//! baked atlas the CrowPanel build uses), detail lives behind the
//! hamburger drawer, and there is no bottom tab bar — the drawer is
//! the only navigation, so the flow screen keeps the full height.
//!
//! Same rules as the 800x480 screens: Light default, Dark/E-ink
//! switchable from the drawer, generator Start/Stop only on the
//! Generator screen and LOCKED until a live Modbus link is verified,
//! stale readings render "—" (the state is gated once in `render`),
//! brand rows carry their honesty tag untruncated (the name truncates
//! instead), and nothing is carried by colour alone.
//!
//! Selected at build time with `--features panel-480x320` (see
//! `build.sh`, which builds both S3 images). The display/touch wiring
//! for this panel class is UNVERIFIED — see `display_small.rs` and
//! PLAN.md; no exact board SKU has been named yet.

use open_solar_esp32_common::demo;
use open_solar_esp32_common::font::Font;
use open_solar_esp32_common::selection::BrandSelection;

use crate::fb::Fb;
use crate::font::AtlasFont;
use crate::network::{self, NetGeom};
use crate::screens::{Action, CrowScreen, Rect, Ui};
use crate::theme::{Palette, Theme};
use open_solar_esp32_model as m;

/// Panel width (px).
pub const W: i32 = 480;
/// Panel height (px).
pub const H: i32 = 320;
/// Status strip height (px).
pub const STRIP_H: i32 = 40;
/// Drawer width (px) — just under two-thirds of the panel, so a tap
/// on the exposed right strip still closes it.
pub const DRAWER_W: i32 = 300;

/// All hit-testable rectangles for the 480x320 layout.
pub struct LayoutSmall {
    pub hamburger: Rect,
    pub flow_batt: Rect,
    pub flow_gen: Rect,
    pub gen_button: Rect,
    pub pager_prev: Rect,
    pub pager_next: Rect,
    pub pager_pill: Rect,
    pub drawer_close: Rect,
    pub drawer_items: [Rect; 6],
    pub brand_inv_row: Rect,
    pub brand_batt_row: Rect,
    pub theme_light_btn: Rect,
    pub theme_dark_btn: Rect,
    /// Drawer NETWORK row (link state -> Network screen).
    pub drawer_network: Rect,
    /// Network screen + keyboard geometry (shared with 800x480).
    pub net: NetGeom,
}

impl LayoutSmall {
    pub fn for_480x320() -> Self {
        Self {
            hamburger: Rect::new(6, 4, 40, 32),
            // Flow: battery card left (tall), solar/home/generator
            // rows right — the approved Dec 11 render geometry.
            flow_batt: Rect::new(8, 48, 224, 264),
            flow_gen: Rect::new(240, 228, 232, 84),
            gen_button: Rect::new(16, 216, 200, 56),
            // Battery pager: big labelled pills (Kiel, Dec 11),
            // 150x56 touch targets under the five pack rows.
            pager_prev: Rect::new(16, 252, 150, 56),
            pager_next: Rect::new(314, 252, 150, 56),
            pager_pill: Rect::new(174, 252, 132, 56),
            drawer_close: Rect::new(252, 4, 40, 32),
            // Drawer rows fill the full 320 height, no dead space:
            // header 40, 5 items x 28, DEVICES label + 2 rows x 34,
            // NETWORK row 32 at the bottom (Dec 12 networking: the
            // nav/device rows gave up the height, nothing overlaps).
            drawer_items: [
                Rect::new(8, 40, 284, 24),
                Rect::new(8, 66, 284, 24),
                Rect::new(8, 92, 284, 24),
                Rect::new(8, 118, 284, 24),
                Rect::new(8, 144, 284, 24),
                Rect::new(8, 170, 284, 24),
            ],
            brand_inv_row: Rect::new(8, 210, 284, 34),
            brand_batt_row: Rect::new(8, 246, 284, 34),
            drawer_network: Rect::new(8, 284, 284, 32),
            net: NetGeom::for_480x320(),
            // Theme buttons sit in the header row, left of close:
            // the drawer height is fully used by nav + devices.
            theme_light_btn: Rect::new(92, 4, 74, 32),
            theme_dark_btn: Rect::new(172, 4, 74, 32),
        }
    }
}

// ---------------------------------------------------------------------------
// Small helpers (mirrors of the 800x480 ones — kept local so this
// module never perturbs the verified CrowPanel screens)
// ---------------------------------------------------------------------------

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

fn card(fb: &mut Fb, r: Rect, top: u16, pal: &Palette) {
    fb.fill_rect(r.x, r.y, r.w, r.h, pal.panel);
    fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, pal.outline_w);
    if pal.outline_w == 1 {
        fb.fill_rect(r.x, r.y, r.w, 4, top);
    }
}

fn pager_button(fb: &mut Fb, r: Rect, label: &str, enabled: bool, pal: &Palette) {
    let rad = r.h / 2;
    let cy = r.y + rad;
    if enabled {
        fb.fill_rect(r.x + rad, r.y, r.w - 2 * rad, r.h, pal.accent);
        fb.disc(r.x + rad, cy, rad, pal.accent);
        fb.disc(r.x + r.w - rad, cy, rad, pal.accent);
        fb.text_center(r.cx(), r.y + 18, label, 3, pal.bg);
    } else {
        fb.disc_outline(r.x + rad, cy, rad, pal.muted);
        fb.disc_outline(r.x + r.w - rad, cy, rad, pal.muted);
        fb.fill_rect(r.x + rad, r.y + 1, r.w - 2 * rad, r.h - 2, pal.bg);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y, pal.muted);
        fb.hline(r.x + rad, r.x + r.w - rad, r.y + r.h - 1, pal.muted);
        fb.text_center(r.cx(), r.y + 18, label, 3, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Render entry point
// ---------------------------------------------------------------------------

pub fn render(fb: &mut Fb, s: &m::SystemState, ui: &Ui) {
    let pal = ui.theme.palette();
    fb.set_mono(ui.theme == Theme::EInk);
    fb.clear_with(pal.bg);
    // Stale readings render "—", never a frozen or zero number.
    let s = s.gated_for_display();
    match ui.screen {
        CrowScreen::Flow => render_flow(fb, &s, ui, &pal),
        CrowScreen::Charging => render_charging(fb, &s, &pal),
        CrowScreen::Battery => render_battery(fb, &s, ui, &pal),
        CrowScreen::History => render_history(fb, &s, &pal),
        CrowScreen::Generator => render_generator(fb, &s, &pal),
        CrowScreen::Inverter => render_inverter_detail(fb, &s, ui, &pal),
        CrowScreen::Network => {
            network::render_network(fb, &s, ui, &LayoutSmall::for_480x320().net, &pal)
        }
    }
    render_strip(fb, &s, &pal);
    if ui.drawer_open {
        render_drawer(fb, &s, ui, &pal);
    }
    network::render_keyboard_overlay(fb, &s, &LayoutSmall::for_480x320().net, &pal);
}

// ---------------------------------------------------------------------------
// Status strip
// ---------------------------------------------------------------------------

fn render_strip(fb: &mut Fb, s: &m::SystemState, pal: &Palette) {
    fb.fill_rect(0, 0, W, STRIP_H, pal.panel);
    fb.hline(0, W - 1, STRIP_H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.hline(0, W - 1, STRIP_H - 2, pal.line);
        fb.hline(0, W - 1, STRIP_H - 3, pal.line);
    }

    let ham = LayoutSmall::for_480x320().hamburger;
    fb.rect_thick(ham.x, ham.y, ham.w, ham.h, pal.line, pal.outline_w);
    for i in 0..3 {
        fb.fill_rect(ham.x + 9, ham.y + 8 + i * 7, 22, 3, pal.ink);
    }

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
        if running {
            fb.diamond(60, 20, 6, pal.ink);
        } else {
            fb.fill_rect(54, 14, 12, 12, pal.ink);
        }
    } else {
        fb.disc(60, 20, 5, dot_c);
    }
    fb.text(72, 13, word, 2, pal.ink);

    // Right-aligned: freshness | clock. Short forms for 480 px —
    // same honesty rules as the 800x480 strip.
    let clock = &s.clock_hhmm;
    let clock_w = AtlasFont.text_width(clock, 2) as i32;
    let clock_x = W - 8 - clock_w;
    fb.text(clock_x, 13, clock, 2, pal.ink);

    let (fresh, fresh_live): (String, bool) = if s.demo_mode {
        ("DEMO".to_string(), true)
    } else if pal.outline_w > 1 {
        ("STATIC".to_string(), true)
    } else {
        match s.inverter_ts_ms {
            None => ("NO LIVE DATA".to_string(), false),
            Some(ts) => {
                let secs = (s.now_ms.saturating_sub(ts) / 1000).min(99);
                if s.inverter_is_stale() {
                    (format!("STALE {}S", secs), false)
                } else {
                    (format!("LIVE {}S", secs), true)
                }
            }
        }
    };
    let fresh_w = AtlasFont.text_width(&fresh, 2) as i32;
    let fresh_x = clock_x - 14 - fresh_w;
    if pal.outline_w == 1 {
        fb.disc(
            fresh_x - 10,
            20,
            4,
            if fresh_live { pal.alarm_dot } else { pal.muted },
        );
    }
    fb.text(fresh_x, 13, &fresh, 2, pal.muted);
}

// ---------------------------------------------------------------------------
// Flow (home) — essentials only, the approved Dec 11 geometry
// ---------------------------------------------------------------------------

fn render_flow(fb: &mut Fb, s: &m::SystemState, _ui: &Ui, pal: &Palette) {
    let lay = LayoutSmall::for_480x320();

    // Battery card (left, tall): SoC is the biggest number.
    let r = lay.flow_batt;
    card(fb, r, pal.batt, pal);
    fb.text(r.x + 10, r.y + 10, "BATTERY", 2, pal.muted);
    fb.text(
        r.x + 10,
        r.y + 32,
        &match s.batt_soc {
            Some(v) => format!("{:.0}%", v),
            None => "—%".to_string(),
        },
        8,
        pal.ink,
    );
    let (dir_word, dir_kw) = demo::batt_direction(s.batt_kw);
    let dir_line = match dir_word {
        "CHARGING" => format!("▲ {} {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs()))),
        "DISCHARGING" => format!("▼ {} {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs()))),
        _ => format!("{} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs()))),
    };
    fb.text(r.x + 10, r.y + 108, &dir_line, 2, pal.batt);
    // SoC bar. No live SoC: empty under "—%".
    let bar = Rect::new(r.x + 10, r.y + 140, r.w - 20, 14);
    fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, pal.outline_w);
    let frac = s
        .batt_soc
        .map(|v| v.clamp(0.0, 100.0) / 100.0)
        .unwrap_or(0.0);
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
        r.x + 10,
        r.y + 166,
        &format!("{} / 51.2 KWH", fmt1(s.batt_kwh)),
        2,
        pal.muted,
    );
    fb.text(
        r.x + 10,
        r.y + 188,
        &format!("BUS {} V", fmt1(s.batt_v)),
        2,
        pal.muted,
    );
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    let eta_line = match eta {
        Some(h) => format!("ETA {:.1} H TO FULL", h),
        None => "NOT CHARGING".to_string(),
    };
    fb.text(r.x + 10, r.y + 222, &eta_line, 2, pal.muted);

    // Right column: solar / home / generator rows.
    let rows: [(&str, String, String, u16, i32); 3] = [
        (
            "SOLAR",
            kw(s.solar_kw),
            format!("{} TODAY", kwh(s.solar_today_kwh)),
            pal.solar,
            48,
        ),
        (
            "HOME LOAD",
            kw(s.load_kw),
            format!("{} TODAY", kwh(s.load_today_kwh)),
            pal.home,
            138,
        ),
        (
            "GENERATOR",
            if demo::gen_running(s.gen_kw) {
                "RUNNING".to_string()
            } else {
                "OFF".to_string()
            },
            if demo::gen_running(s.gen_kw) {
                format!("{} - CHARGING BATTERY", kw(s.gen_kw))
            } else {
                format!("STANDBY · {}", kw(s.gen_kw))
            },
            pal.gen,
            228,
        ),
    ];
    for (label, value, sub, c, y) in rows {
        let r = Rect::new(240, y, 232, 84);
        card(fb, r, c, pal);
        if pal.outline_w > 1 && label == "GENERATOR" && !demo::gen_running(s.gen_kw) {
            fb.rect_dashed(r.x, r.y, r.w, r.h, pal.line, 8);
        }
        fb.text(r.x + 10, r.y + 8, label, 2, pal.muted);
        fb.text(r.x + 10, r.y + 28, &value, 4, pal.ink);
        fb.text_right(r.x + r.w - 8, r.y + 62, &sub, 2, pal.muted);
    }
}

// ---------------------------------------------------------------------------
// Charging — essentials: SoC, rate, ETA
// ---------------------------------------------------------------------------

fn render_charging(fb: &mut Fb, s: &m::SystemState, pal: &Palette) {
    fb.text(8, 48, "CHARGING", 3, pal.ink);
    let (dir_word, dir_kw) = demo::batt_direction(s.batt_kw);
    fb.text(
        8,
        84,
        &match s.batt_soc {
            Some(v) => format!("{:.0}%", v),
            None => "—%".to_string(),
        },
        8,
        pal.ink,
    );
    fb.text(
        8,
        162,
        &format!("{} - {} KW", dir_word, fmt1(dir_kw.map(|k| k.abs()))),
        3,
        pal.batt,
    );
    let eta = demo::hours_to_full(s.batt_kw, s.batt_kwh);
    fb.text(
        8,
        200,
        &match eta {
            Some(h) => format!("ETA {:.1} H TO FULL", h),
            None => "NOT CHARGING".to_string(),
        },
        2,
        pal.muted,
    );
    fb.text(
        8,
        224,
        &format!("{} / 51.2 KWH STORED", fmt1(s.batt_kwh)),
        2,
        pal.muted,
    );
    fb.text(8, 248, &format!("BUS {} V", fmt1(s.batt_v)), 2, pal.muted);
    fb.text(
        8,
        272,
        &format!("SOLAR {} - LOAD {}", kw(s.solar_kw), kw(s.load_kw)),
        2,
        pal.muted,
    );
}

// ---------------------------------------------------------------------------
// Battery detail — five pack rows per page, big pager pills
// ---------------------------------------------------------------------------

fn render_battery(fb: &mut Fb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = LayoutSmall::for_480x320();
    fb.text(8, 46, "BATTERY - 10 PACKS", 2, pal.ink);
    let page = (ui.battery_page as usize).min(1);
    for i in 0..5 {
        let idx = page * 5 + i;
        let r = Rect::new(8, 70 + i as i32 * 36, 464, 32);
        card(fb, r, pal.batt, pal);
        let pack = s.packs[idx];
        fb.text(r.x + 8, r.y + 9, &format!("PACK {}", idx + 1), 2, pal.ink);
        let soc_txt = match pack {
            Some(p) => format!("{:.0}%", p.soc),
            None => "—%".to_string(),
        };
        fb.text(r.x + 96, r.y + 6, &soc_txt, 3, pal.batt);
        // Mini SoC bar. No live pack: empty under "—%".
        let bar = Rect::new(r.x + 176, r.y + 11, 110, 10);
        fb.rect_thick(bar.x, bar.y, bar.w, bar.h, pal.line, 1);
        let fill_w = match pack {
            Some(p) => ((bar.w - 2) as f32 * (p.soc.clamp(0.0, 100.0) / 100.0)) as i32,
            None => 0,
        };
        if fill_w > 0 {
            fb.fill_rect(bar.x + 1, bar.y + 1, fill_w, bar.h - 2, pal.batt);
        }
        let detail = match pack {
            Some(p) => format!(
                "{:.1}V {}C {}",
                p.volts,
                p.temp_c as i32,
                if demo::pack_healthy(&p) {
                    "HEALTHY"
                } else {
                    "CHECK"
                }
            ),
            None => "— V — C —".to_string(),
        };
        fb.text_right(r.x + r.w - 8, r.y + 9, &detail, 2, pal.muted);
    }

    pager_button(fb, lay.pager_prev, "< PREV", page == 1, pal);
    pager_button(fb, lay.pager_next, "NEXT >", page == 0, pal);
    let pill = lay.pager_pill;
    fb.fill_rect(pill.x, pill.y, pill.w, pill.h, pal.ink);
    fb.text_center(
        pill.cx(),
        pill.y + 20,
        &format!("PAGE {} OF 2", page + 1),
        2,
        pal.bg,
    );
}

// ---------------------------------------------------------------------------
// History — today totals (chart dropped at this size, honestly)
// ---------------------------------------------------------------------------

fn render_history(fb: &mut Fb, s: &m::SystemState, pal: &Palette) {
    fb.text(8, 48, "HISTORY - TODAY", 3, pal.ink);
    let rows: [(&str, String, u16); 4] = [
        ("SOLAR", kwh(s.solar_today_kwh), pal.solar),
        ("HOME", kwh(s.load_today_kwh), pal.home),
        (
            "LOAD PEAK",
            match s.load_peak_kw {
                Some(v) => format!("{:.1} KW", v),
                None => "— KW".to_string(),
            },
            pal.home,
        ),
        (
            "LOAD AVERAGE",
            match s.load_avg_kw {
                Some(v) => format!("{:.1} KW", v),
                None => "— KW".to_string(),
            },
            pal.home,
        ),
    ];
    for (i, (label, value, c)) in rows.iter().enumerate() {
        let r = Rect::new(8, 88 + i as i32 * 54, 464, 48);
        card(fb, r, *c, pal);
        fb.text(r.x + 10, r.y + 8, label, 2, pal.muted);
        fb.text_right(r.x + r.w - 10, r.y + 12, value, 3, pal.ink);
    }
}

// ---------------------------------------------------------------------------
// Generator — state + LOCKED Start/Stop (only place it exists)
// ---------------------------------------------------------------------------

fn render_generator(fb: &mut Fb, s: &m::SystemState, pal: &Palette) {
    let lay = LayoutSmall::for_480x320();
    fb.text(8, 48, "GENERATOR", 3, pal.ink);
    let running = demo::gen_running(s.gen_kw);
    fb.text(8, 84, if running { "RUNNING" } else { "OFF" }, 5, pal.ink);
    fb.text(
        8,
        136,
        &if running {
            format!("{} - CHARGING BATTERY", kw(s.gen_kw))
        } else {
            format!("{} - STANDBY", kw(s.gen_kw))
        },
        2,
        pal.muted,
    );
    fb.text(
        8,
        160,
        &format!("{} H RUN TOTAL - {} STARTS", s.gen_runtime_h, s.gen_starts),
        2,
        pal.muted,
    );
    fb.text(8, 184, &format!("AC {} V", fmt1(s.gen_v)), 2, pal.muted);

    let btn = lay.gen_button;
    let locked = s.gen_locked;
    let btn_c = if locked { pal.muted } else { pal.accent };
    fb.rect_thick(btn.x, btn.y, btn.w, btn.h, btn_c, 2);
    fb.text_center(
        btn.cx(),
        btn.y + 18,
        if running { "GEN STOP" } else { "GEN START" },
        3,
        btn_c,
    );
    if locked {
        fb.text(btn.x + btn.w + 12, btn.y + 8, "LOCKED", 2, pal.warn);
        fb.text(btn.x + btn.w + 12, btn.y + 28, "NO LIVE LINK", 2, pal.warn);
    }
}

// ---------------------------------------------------------------------------
// Hamburger drawer — full-height rows, DEVICES with honesty tags
// ---------------------------------------------------------------------------

/// Inverter detail at 480x320: essentials-first, detail paged at
/// full type size (6 rows/page) — never shrunk to cram.
fn render_inverter_detail(fb: &mut Fb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    fb.text(
        8,
        48,
        &format!("INVERTER - {}", sel.inverter_model_short()),
        3,
        pal.ink,
    );
    fb.text(8, 76, "ALL READINGS - READ ONLY", 2, pal.muted);
    let rows = &s.detail_rows;
    if rows.is_empty() {
        fb.text(8, 120, "NO DATA - NOT ANSWERING", 2, pal.muted);
        return;
    }
    const PER_PAGE: usize = 6;
    let pages = rows.len().div_ceil(PER_PAGE).max(1);
    let page = (ui.detail_page as usize).min(pages - 1);
    let mut y = 104;
    for row in rows.iter().skip(page * PER_PAGE).take(PER_PAGE) {
        let label = row.label.to_uppercase();
        let label = if label.len() > 26 {
            &label[..26]
        } else {
            &label
        };
        fb.text(8, y, label, 2, pal.ink);
        let vw = AtlasFont.text_width(&row.value, 2) as i32;
        fb.text(W - 8 - vw, y, &row.value, 2, pal.ink);
        y += 24;
    }
    let lay = LayoutSmall::for_480x320();
    pager_button(fb, lay.pager_prev, "PREV", page > 0, pal);
    pager_button(fb, lay.pager_next, "NEXT", page + 1 < pages, pal);
    fb.text_center(
        lay.pager_pill.cx(),
        lay.pager_pill.y + 20,
        &format!("{} / {}", page + 1, pages),
        2,
        pal.muted,
    );
}

fn render_drawer(fb: &mut Fb, s: &m::SystemState, ui: &Ui, pal: &Palette) {
    let lay = LayoutSmall::for_480x320();
    fb.fill_rect(0, 0, DRAWER_W, H, pal.panel);
    fb.vline(DRAWER_W - 1, 0, H - 1, pal.line);
    if pal.outline_w > 1 {
        fb.vline(DRAWER_W - 2, 0, H - 1, pal.line);
        fb.vline(DRAWER_W - 3, 0, H - 1, pal.line);
    }
    fb.text(12, 10, "MENU", 3, pal.ink);
    let close = lay.drawer_close;
    fb.rect_thick(close.x, close.y, close.w, close.h, pal.line, pal.outline_w);
    fb.text_center(close.cx(), close.y + 9, "X", 2, pal.ink);

    // Theme buttons in the header row (drawer height is nav+devices).
    let eink = pal.outline_w > 1;
    let draw_theme_btn = |fb: &mut Fb, r: Rect, label: &str, pressed: bool| {
        if eink {
            fb.rect_thick(r.x, r.y, r.w, r.h, pal.muted, 1);
            fb.text_center(r.cx(), r.y + 9, label, 2, pal.muted);
        } else if pressed {
            fb.fill_rect(r.x, r.y, r.w, r.h, pal.ink);
            fb.text_center(r.cx(), r.y + 9, label, 2, pal.bg);
        } else {
            fb.rect_thick(r.x, r.y, r.w, r.h, pal.line, 1);
            fb.text_center(r.cx(), r.y + 9, label, 2, pal.ink);
        }
    };
    draw_theme_btn(fb, lay.theme_light_btn, "LIGHT", ui.theme == Theme::Light);
    draw_theme_btn(fb, lay.theme_dark_btn, "DARK", ui.theme == Theme::Dark);

    let items = [
        ("FLOW", CrowScreen::Flow),
        ("CHARGING", CrowScreen::Charging),
        ("BATTERY DETAIL", CrowScreen::Battery),
        ("BATTERY HISTORY", CrowScreen::History),
        ("GENERATOR", CrowScreen::Generator),
        ("INVERTER DETAIL", CrowScreen::Inverter),
    ];
    for (i, (label, sc)) in items.iter().enumerate() {
        let r = lay.drawer_items[i];
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        let c = if ui.screen == *sc {
            pal.accent
        } else {
            pal.ink
        };
        fb.text(r.x + 10, r.y + 5, label, 2, c);
        fb.text(r.x + r.w - 24, r.y + 5, ">", 2, pal.muted);
    }

    fb.text(12, 196, "DEVICES (TAP TO CHANGE)", 2, pal.muted);
    let sel = BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
    // Honesty tag on the kind line, never truncated; the brand name
    // below truncates to fit the 284 px row.
    for (r, kind, value) in [
        (
            lay.brand_inv_row,
            format!("INVERTER - {}", sel.inverter_support_tag()),
            sel.inverter_name_fit(24),
        ),
        (
            lay.brand_batt_row,
            format!("BATTERY - {}", sel.battery_support_tag()),
            sel.battery_name_fit(24),
        ),
    ] {
        fb.fill_rect(r.x, r.y, r.w, r.h, pal.soft);
        fb.text(r.x + 10, r.y + 2, &kind, 2, pal.muted);
        fb.text(r.x + 10, r.y + 18, &value.to_uppercase(), 2, pal.ink);
        fb.text(r.x + r.w - 24, r.y + 10, ">", 2, pal.muted);
    }

    // NETWORK row: Wi-Fi station / MQTT / OTA settings + link state.
    let net_row = lay.drawer_network;
    fb.fill_rect(net_row.x, net_row.y, net_row.w, net_row.h, pal.soft);
    let c = if ui.screen == CrowScreen::Network {
        pal.accent
    } else {
        pal.ink
    };
    fb.text(
        net_row.x + 10,
        net_row.y + 9,
        &network::drawer_network_label(s),
        2,
        c,
    );
    fb.text(net_row.x + net_row.w - 24, net_row.y + 9, ">", 2, pal.muted);
}

// ---------------------------------------------------------------------------
// Hit testing
// ---------------------------------------------------------------------------

pub fn hit_at(x: i32, y: i32, s: &m::SystemState, ui: &Ui, lay: &LayoutSmall) -> Option<Action> {
    // Keyboard overlay first: it covers the bottom of the panel
    // while an editor is open.
    if let Some(a) = network::keyboard_hit(s, &lay.net, x, y) {
        return Some(a);
    }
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
        ];
        for (i, r) in lay.drawer_items.iter().enumerate() {
            if r.contains(x, y) {
                return Some(Action::Goto(screens[i]));
            }
        }
        if lay.brand_inv_row.contains(x, y) {
            return Some(Action::CycleInverter);
        }
        if lay.brand_batt_row.contains(x, y) {
            return Some(Action::CycleBattery);
        }
        if lay.drawer_network.contains(x, y) {
            return Some(Action::Goto(CrowScreen::Network));
        }
        if ui.theme != Theme::EInk {
            if lay.theme_light_btn.contains(x, y) {
                return Some(Action::ThemeLight);
            }
            if lay.theme_dark_btn.contains(x, y) {
                return Some(Action::ThemeDark);
            }
        }
        if x >= DRAWER_W {
            return Some(Action::CloseDrawer);
        }
        return None;
    }

    if lay.hamburger.contains(x, y) {
        return Some(Action::OpenDrawer);
    }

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
        CrowScreen::Network => network::network_hit(s, ui, &lay.net, x, y),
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

    fn render_ok(s: &m::SystemState, ui: &Ui) {
        let mut fb = Fb::new_sized(W as usize, H as usize);
        render(&mut fb, s, ui);
        assert!(!fb.clipped, "clipped draw at 480x320: {:?}", ui.screen);
    }

    #[test]
    fn all_screens_all_themes_render_without_clipping() {
        let s = state();
        for screen in CrowScreen::ALL {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                render_ok(
                    &s,
                    &Ui {
                        screen,
                        theme,
                        ..Default::default()
                    },
                );
            }
        }
    }

    #[test]
    fn drawer_and_battery_page_two_render_without_clipping() {
        let s = state();
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            render_ok(
                &s,
                &Ui {
                    drawer_open: true,
                    theme,
                    ..Default::default()
                },
            );
            render_ok(
                &s,
                &Ui {
                    screen: CrowScreen::Battery,
                    battery_page: 1,
                    theme,
                    ..Default::default()
                },
            );
        }
    }

    #[test]
    fn empty_state_renders_dashes_without_clipping() {
        // Live boot with no data: every screen must fit with "—".
        let s = m::SystemState::empty();
        for screen in CrowScreen::ALL {
            render_ok(
                &s,
                &Ui {
                    screen,
                    ..Default::default()
                },
            );
        }
        render_ok(
            &s,
            &Ui {
                drawer_open: true,
                ..Default::default()
            },
        );
    }

    #[test]
    fn pager_pills_are_big_touch_targets() {
        let lay = LayoutSmall::for_480x320();
        for r in [lay.pager_prev, lay.pager_next] {
            assert!(r.w >= 140 && r.h >= 52, "pager pill too small: {r:?}");
            assert!(r.x >= 0 && r.x + r.w <= W && r.y + r.h <= H);
        }
        // Whole pill is the target, centre and corners alike.
        let s = state();
        let ui = Ui {
            screen: CrowScreen::Battery,
            ..Default::default()
        };
        assert_eq!(
            hit_at(lay.pager_next.cx(), lay.pager_next.cy(), &s, &ui, &lay),
            Some(Action::BatteryPageNext)
        );
        assert_eq!(
            hit_at(lay.pager_prev.x + 2, lay.pager_prev.y + 2, &s, &ui, &lay),
            Some(Action::BatteryPagePrev)
        );
    }

    #[test]
    fn drawer_rows_fill_height_and_hit() {
        let lay = LayoutSmall::for_480x320();
        // NETWORK row ends flush at the panel bottom.
        assert_eq!(lay.drawer_network.y + lay.drawer_network.h, H - 4);
        let s = state();
        let ui = Ui {
            drawer_open: true,
            ..Default::default()
        };
        assert_eq!(
            hit_at(
                lay.drawer_items[4].cx(),
                lay.drawer_items[4].cy(),
                &s,
                &ui,
                &lay
            ),
            Some(Action::Goto(CrowScreen::Generator))
        );
        assert_eq!(
            hit_at(
                lay.brand_inv_row.cx(),
                lay.brand_inv_row.cy(),
                &s,
                &ui,
                &lay
            ),
            Some(Action::CycleInverter)
        );
        assert_eq!(
            hit_at(
                lay.brand_batt_row.cx(),
                lay.brand_batt_row.cy(),
                &s,
                &ui,
                &lay
            ),
            Some(Action::CycleBattery)
        );
        // Tap on the exposed strip closes.
        assert_eq!(hit_at(470, 160, &s, &ui, &lay), Some(Action::CloseDrawer));
    }

    #[test]
    fn network_tabs_and_keyboard_render_without_clipping() {
        let mut s = state();
        s.wifi.enabled = true;
        s.wifi.ssid = "HomeNet".into();
        s.wifi.password = "correct horse".into();
        s.wifi.sync_edit();
        s.wifi.status = 2;
        s.current_ip = Some([192, 168, 1, 142]);
        s.mqtt.enabled = true;
        s.mqtt.host = "192.168.1.10".into();
        s.mqtt.password = "secret".into();
        s.mqtt.sync_edit();
        s.ota.host = "192.168.1.10".into();
        for tab in 0..3u8 {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                render_ok(
                    &s,
                    &Ui {
                        screen: CrowScreen::Network,
                        theme,
                        net_tab: tab,
                        ..Default::default()
                    },
                );
            }
        }
        s.mqtt.begin_edit(3);
        s.mqtt.symbols = true;
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            render_ok(
                &s,
                &Ui {
                    screen: CrowScreen::Network,
                    theme,
                    net_tab: 1,
                    ..Default::default()
                },
            );
        }
        s.mqtt.cancel_edit();
        let lay = LayoutSmall::for_480x320();
        let ui = Ui {
            drawer_open: true,
            ..Default::default()
        };
        assert_eq!(
            hit_at(
                lay.drawer_network.cx(),
                lay.drawer_network.cy(),
                &s,
                &ui,
                &lay
            ),
            Some(Action::Goto(CrowScreen::Network))
        );
    }

    #[test]
    fn generator_button_is_locked_by_default() {
        let lay = LayoutSmall::for_480x320();
        let s = state();
        assert!(s.gen_locked);
        let ui = Ui {
            screen: CrowScreen::Generator,
            ..Default::default()
        };
        assert_eq!(
            hit_at(lay.gen_button.cx(), lay.gen_button.cy(), &s, &ui, &lay),
            Some(Action::GenLocked)
        );
    }
}
