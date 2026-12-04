//! LCARS warp-core power-flow view, drawn to match Kiel's reference photo
//! (USS SEKVAL NCC-1923 warp-core display) as closely as egui shapes allow.
//!
//! Layout in the photo (1024x600 design space, scaled to the window):
//! - Left vertical column of pill buttons (CHANGE MODE, HOME, SYS ALLOC,
//!   WARP CORE, GS-3567, 78-213956, 23-5977, 11-41083, SIMULATOR, CONFIGURE)
//! - Top horizontal bar with rounded ends, ship name at the right
//! - Big central black panel with elbow-curved corners holding the vertical
//!   warp-core column of stacked segments
//! - Right side: two rows of oval Bussard-collector segments
//! - Bottom bar with STARDATE, TIME, ALERT STATUS
//!
//! The geometry is drawn with egui shapes (rounded rects with per-corner
//! radii, pills, ellipses) — colours alone are not the theme here.

use crate::{Sample, View};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2};

// LCARS palette from the photo.
pub const LCARS_ORANGE: Color32 = Color32::from_rgb(0xFF, 0x99, 0x00);
pub const LCARS_PEACH: Color32 = Color32::from_rgb(0xFF, 0xCC, 0x99);
pub const LCARS_PINK: Color32 = Color32::from_rgb(0xCC, 0x66, 0x66);
pub const LCARS_LAVENDER: Color32 = Color32::from_rgb(0xCC, 0x99, 0xCC);
pub const LCARS_BLUE: Color32 = Color32::from_rgb(0x99, 0xCC, 0xFF);
pub const LCARS_SKY: Color32 = Color32::from_rgb(0x66, 0x99, 0xCC);
pub const LCARS_RED: Color32 = Color32::from_rgb(0xCC, 0x00, 0x00);
pub const LCARS_BLACK: Color32 = Color32::BLACK;
pub const LCARS_DARK: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);

/// A point in the 1024x600 design space, mapped into the live rect.
#[derive(Clone, Copy)]
struct Map {
    origin: Pos2,
    s: f32,
}

impl Map {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x * self.s, self.origin.y + y * self.s)
    }
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.p(x, y), Vec2::new(w * self.s, h * self.s))
    }
    fn fs(&self, px: f32) -> f32 {
        (px * self.s).max(6.0)
    }
}

fn pill(p: &Painter, rect: Rect, color: Color32) {
    let r = rect.height() / 2.0;
    p.rect_filled(rect, r, color);
}

fn pill_btn(
    p: &Painter,
    ui: &mut egui::Ui,
    rect: Rect,
    color: Color32,
    label: &str,
    font_size: f32,
    text_color: Color32,
) -> bool {
    pill(p, rect, color);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(font_size),
        text_color,
    );
    let resp = ui.interact(rect, ui.id().with((rect.min.x as i32, rect.min.y as i32)), egui::Sense::click());
    resp.clicked()
}

fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, FontId::proportional(size), color);
}

fn mono(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, FontId::monospace(size), color);
}

fn fmt_w(w: f64) -> String {
    let a = w.abs();
    if a >= 1000.0 {
        format!("{:.2} kW", a / 1000.0)
    } else {
        format!("{:.0} W", a)
    }
}

/// Draw the warp-core view into the whole central panel.
/// Returns a navigation target when a left-column button is clicked.
pub fn draw_warp_core(
    ui: &mut egui::Ui,
    sample: &Sample,
    site_name: &str,
    clock: &str,
    stardate: &str,
    alert_green: bool,
) -> Option<View> {
    let avail = ui.available_rect_before_wrap();
    let s = (avail.width() / 1024.0).min(avail.height() / 600.0);
    let w = 1024.0 * s;
    let h = 600.0 * s;
    let origin = Pos2::new(
        avail.min.x + (avail.width() - w) / 2.0,
        avail.min.y + (avail.height() - h) / 2.0,
    );
    let m = Map { origin, s };
    let p = ui.painter().clone();

    // Background: black.
    p.rect_filled(avail, 0.0, LCARS_BLACK);

    let mut nav: Option<View> = None;

    // ---- Left pill-button column (photo: x 8..116) ----
    let col: [(&str, Color32, Option<View>); 10] = [
        ("CHANGE MODE", LCARS_PINK, None),
        ("HOME", LCARS_PINK, Some(View::WarpCore)),
        ("SYS ALLOC", LCARS_ORANGE, Some(View::Energy)),
        ("WARP CORE", LCARS_LAVENDER, Some(View::WarpCore)),
        ("GS-3567", LCARS_BLUE, Some(View::Devices)),
        ("78-213956", LCARS_ORANGE, Some(View::Controls)),
        ("23-5977", LCARS_PINK, Some(View::Alerts)),
        ("11-41083", LCARS_BLUE, Some(View::Settings)),
        ("SIMULATOR", LCARS_PINK, Some(View::Energy)),
        ("CONFIGURE", LCARS_PINK, Some(View::Settings)),
    ];
    for (i, (label, color, target)) in col.iter().enumerate() {
        let y = 8.0 + i as f32 * 42.0;
        let rect = m.r(8.0, y, 108.0, 34.0);
        // CHANGE MODE cycles the theme in the real app; here it is a button
        // that does nothing yet (kept for layout fidelity).
        if pill_btn(&p, ui, rect, *color, label, m.fs(13.0), LCARS_BLACK) {
            if let Some(v) = target {
                nav = Some(*v);
            }
        }
    }
    // Elbow curve under the column: the photo's left frame sweeps down and
    // right along the bottom.
    let frame = m.r(8.0, 428.0, 108.0, 164.0);
    p.rect_filled(
        frame,
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: (24.0 * s) as u8,
            se: 0,
        },
        LCARS_PINK,
    );

    // ---- Top bar (photo: long salmon bar, ship name right) ----
    let top = m.r(124.0, 8.0, 892.0, 32.0);
    pill(&p, top, LCARS_PINK);
    text(
        &p,
        Pos2::new(top.right() - 16.0 * s, top.center().y),
        Align2::RIGHT_CENTER,
        &format!("{}  •  NCC-1923", site_name.to_uppercase()),
        m.fs(15.0),
        LCARS_BLACK,
    );
    // "ENGINEERING 1" pill under the top bar, left.
    let eng = m.r(124.0, 48.0, 150.0, 24.0);
    pill(&p, eng, LCARS_BLUE);
    text(
        &p,
        eng.center(),
        Align2::CENTER_CENTER,
        "ENGINEERING 1",
        m.fs(12.0),
        LCARS_BLACK,
    );
    // Thin horizontal bar next to it.
    let bar2 = m.r(282.0, 48.0, 734.0, 24.0);
    p.rect_filled(bar2, 12.0 * s, LCARS_PINK);

    // ---- Central black panel with elbow corners (photo frame) ----
    // Outer frame: pink, big radius top-left + bottom-left (the elbows).
    let outer = m.r(124.0, 80.0, 592.0, 456.0);
    p.rect_filled(
        outer,
        egui::CornerRadius {
            nw: (44.0 * s) as u8,
            ne: (6.0 * s) as u8,
            sw: (44.0 * s) as u8,
            se: (6.0 * s) as u8,
        },
        LCARS_PINK,
    );
    // Inner black panel, inset.
    let inner = outer.shrink(6.0 * s);
    p.rect_filled(
        inner,
        egui::CornerRadius {
            nw: (38.0 * s) as u8,
            ne: (4.0 * s) as u8,
            sw: (38.0 * s) as u8,
            se: (4.0 * s) as u8,
        },
        LCARS_BLACK,
    );

    // ---- Readouts on the left inside the panel ----
    // (label pill, value) rows mapped to live data.
    let rows: [(&str, String, Color32); 6] = [
        ("PRESSURE", format!("{:.0}", sample.dc_bus_v.unwrap_or(0.0)), LCARS_LAVENDER),
        ("SPEED", format!("{:.0}", sample.inv_temp_c.unwrap_or(0.0)), LCARS_BLUE),
        ("MATTER", fmt_w(sample.pv_w), LCARS_BLUE),
        ("ANTIMATTER", fmt_w(sample.batt_w), LCARS_BLUE),
        ("74524-45", format!("{:.0}%", sample.soc), LCARS_ORANGE),
        ("2083-44", format!("{:.0}%", sample.load_pct), LCARS_ORANGE),
    ];
    for (i, (label, value, color)) in rows.iter().enumerate() {
        let y = 108.0 + i as f32 * 62.0;
        let lab = m.r(146.0, y, 92.0, 26.0);
        p.rect_filled(lab, 4.0 * s, *color);
        text(
            &p,
            lab.center(),
            Align2::CENTER_CENTER,
            label,
            m.fs(12.0),
            LCARS_BLACK,
        );
        mono(
            &p,
            Pos2::new(246.0 * s + origin.x, lab.center().y),
            Align2::LEFT_CENTER,
            value,
            m.fs(20.0),
            LCARS_ORANGE,
        );
    }
    // Small status text block (photo has tiny lines beside the core).
    mono(
        &p,
        m.p(146.0, 500.0),
        Align2::LEFT_TOP,
        &format!("{}\n{}", sample.inv_name, sample.mode),
        m.fs(10.0),
        LCARS_PEACH,
    );

    // ---- Warp core column: stacked segments + centre ring ----
    let core_x = 420.0;
    let seg_w = 96.0;
    let seg_h = 24.0;
    let gap = 5.0;
    let top_y = 100.0;
    for i in 0..12 {
        let y = top_y + i as f32 * (seg_h + gap);
        let rect = m.r(core_x, y, seg_w, seg_h);
        let lit = (sample.load_pct / 100.0 * 12.0) as i32 > i;
        let color = if i % 3 == 0 {
            if lit { LCARS_BLUE } else { Color32::from_rgb(0x3A, 0x4A, 0x5A) }
        } else if lit {
            Color32::from_rgb(0xDD, 0xEE, 0xFF)
        } else {
            Color32::from_rgb(0x3A, 0x4A, 0x5A)
        };
        p.rect_filled(rect, 10.0 * s, color);
    }
    // Centre ring (the photo's grey collar around the middle of the core).
    let ring_c = m.p(core_x + seg_w / 2.0, top_y + 6.0 * (seg_h + gap) - gap / 2.0);
    let ring_r = 22.0 * s;
    p.circle_filled(ring_c, ring_r, Color32::from_rgb(0x88, 0x88, 0x88));
    p.circle_filled(ring_c, ring_r * 0.55, LCARS_BLACK);
    p.circle_stroke(ring_c, ring_r * 0.55, Stroke::new(2.0 * s, Color32::from_rgb(0xCC, 0xCC, 0xCC)));
    // Core base + cap.
    let cap = m.r(core_x - 8.0, top_y - 14.0, seg_w + 16.0, 10.0);
    p.rect_filled(cap, 5.0 * s, Color32::from_rgb(0x99, 0x99, 0x99));
    let base = m.r(core_x - 8.0, top_y + 12.0 * (seg_h + gap) + 4.0, seg_w + 16.0, 10.0);
    p.rect_filled(base, 5.0 * s, Color32::from_rgb(0x99, 0x99, 0x99));

    // ---- Numbers to the right of the core inside the panel ----
    let nums: [(&str, &str); 5] = [
        ("787-2", "PV"),
        ("2938-2", "GRID"),
        ("8895-29", "LOAD"),
        ("783-1", "BATT"),
        ("67084-4", "SOC"),
    ];
    for (i, (code, _)) in nums.iter().enumerate() {
        let y = 108.0 + i as f32 * 62.0;
        mono(
            &p,
            m.p(560.0, y + 6.0),
            Align2::LEFT_TOP,
            code,
            m.fs(13.0),
            LCARS_PEACH,
        );
        let bar = m.r(560.0, y + 28.0, 120.0, 8.0);
        p.rect_filled(bar, 4.0 * s, Color32::from_rgb(0x33, 0x33, 0x33));
        let frac = match i {
            0 => (sample.pv_w / 12000.0).clamp(0.0, 1.0) as f32,
            1 => (sample.grid_w.abs() / 5000.0).clamp(0.0, 1.0) as f32,
            2 => (sample.load_w / 12000.0).clamp(0.0, 1.0) as f32,
            3 => (sample.batt_w.abs() / 5000.0).clamp(0.0, 1.0) as f32,
            _ => (sample.soc / 100.0).clamp(0.0, 1.0) as f32,
        };
        if frac > 0.0 {
            let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, bar.height()));
            p.rect_filled(fill, 4.0 * s, LCARS_ORANGE);
        }
    }
    // Bottom strip inside the panel.
    let strip = m.r(300.0, 500.0, 380.0, 20.0);
    pill(&p, strip, LCARS_ORANGE);
    mono(
        &p,
        strip.center(),
        Align2::CENTER_CENTER,
        &format!("{}  •  {}  •  {:.1} / {:.1} kWh", sample.inv_name, sample.mode, sample.batt_remaining_kwh.unwrap_or(0.0), sample.batt_full_kwh.unwrap_or(0.0)),
        m.fs(11.0),
        LCARS_BLACK,
    );

    // ---- Right side: two rows of Bussard-collector ovals ----
    for row in 0..2 {
        let y = 100.0 + row as f32 * 96.0;
        for i in 0..8 {
            let x = 724.0 + i as f32 * 38.0;
            let rect = m.r(x, y, 32.0, 56.0);
            // Dim shell + lit fill by string power.
            p.rect_filled(rect, 16.0 * s, Color32::from_rgb(0x2A, 0x3A, 0x4A));
            let frac = sample
                .strings
                .get(i % 4.max(1))
                .map(|(_, pw, _)| (*pw / 3000.0).clamp(0.0, 1.0) as f32)
                .unwrap_or(0.0);
            if frac > 0.05 {
                let fill_h = rect.height() * frac;
                let fill = Rect::from_min_size(
                    Pos2::new(rect.min.x, rect.max.y - fill_h),
                    Vec2::new(rect.width(), fill_h),
                );
                p.rect_filled(fill, 16.0 * s, LCARS_BLUE);
            }
            p.rect_stroke(rect, 16.0 * s, Stroke::new(1.0 * s, LCARS_BLUE), egui::StrokeKind::Middle);
        }
    }
    // Collector labels.
    mono(
        &p,
        m.p(724.0, 88.0),
        Align2::LEFT_TOP,
        "BUSSARD COLLECTORS — SOLAR STRINGS",
        m.fs(11.0),
        LCARS_PEACH,
    );

    // ---- Right side controls: POWER / SHUTDOWN / EJECT / RESTART ----
    let pw = m.r(724.0, 300.0, 90.0, 28.0);
    p.rect_filled(pw, 4.0 * s, LCARS_BLUE);
    text(&p, pw.center(), Align2::CENTER_CENTER, "POWER", m.fs(12.0), LCARS_BLACK);
    mono(
        &p,
        Pos2::new((724.0 + 100.0) * s + origin.x, pw.center().y),
        Align2::LEFT_CENTER,
        "11",
        m.fs(16.0),
        LCARS_ORANGE,
    );
    let sd = m.r(860.0, 300.0, 156.0, 28.0);
    if pill_btn(&p, ui, sd, LCARS_PINK, "SHUTDOWN", m.fs(13.0), LCARS_BLACK) {
        // Shutdown is a Controls action; jump there.
        nav = Some(View::Controls);
    }
    let pw2 = m.r(724.0, 344.0, 90.0, 28.0);
    p.rect_filled(pw2, 4.0 * s, LCARS_BLUE);
    text(&p, pw2.center(), Align2::CENTER_CENTER, "Power", m.fs(12.0), LCARS_BLACK);
    mono(
        &p,
        Pos2::new((724.0 + 100.0) * s + origin.x, pw2.center().y),
        Align2::LEFT_CENTER,
        "01",
        m.fs(16.0),
        LCARS_ORANGE,
    );
    let ej = m.r(860.0, 344.0, 156.0, 28.0);
    pill_btn(&p, ui, ej, LCARS_BLUE, "EJECT", m.fs(13.0), LCARS_BLACK);
    let rs = m.r(860.0, 388.0, 156.0, 28.0);
    if pill_btn(&p, ui, rs, LCARS_BLUE, "RESTART", m.fs(13.0), LCARS_BLACK) {
        nav = Some(View::Controls);
    }
    // Live totals under the controls.
    mono(
        &p,
        m.p(724.0, 440.0),
        Align2::LEFT_TOP,
        &format!(
            "PV  {}\nGRID  {}\nLOAD  {}\nBATT  {}  ({:.0}%)",
            fmt_w(sample.pv_w),
            fmt_w(sample.grid_w),
            fmt_w(sample.load_w),
            fmt_w(sample.batt_w),
            sample.soc
        ),
        m.fs(14.0),
        LCARS_PEACH,
    );

    // ---- Bottom bar: STARDATE / TIME / ALERT STATUS ----
    let bot = m.r(124.0, 548.0, 892.0, 36.0);
    pill(&p, bot, LCARS_PINK);
    mono(
        &p,
        Pos2::new(bot.min.x + 16.0 * s, bot.center().y),
        Align2::LEFT_CENTER,
        &format!("STARDATE: {}  •  TIME: {}", stardate, clock),
        m.fs(14.0),
        LCARS_BLACK,
    );
    mono(
        &p,
        Pos2::new(bot.max.x - 260.0 * s, bot.center().y),
        Align2::LEFT_CENTER,
        "ALERT STATUS:",
        m.fs(13.0),
        LCARS_BLACK,
    );
    let g = m.r(906.0, 556.0, 52.0, 20.0);
    p.rect_filled(g, 4.0 * s, if alert_green { LCARS_BLUE } else { Color32::from_rgb(0x55, 0x55, 0x55) });
    text(&p, g.center(), Align2::CENTER_CENTER, "GREEN", m.fs(11.0), LCARS_BLACK);
    let r = m.r(964.0, 556.0, 52.0, 20.0);
    p.rect_filled(r, 4.0 * s, if alert_green { Color32::from_rgb(0x55, 0x55, 0x55) } else { LCARS_RED });
    text(&p, r.center(), Align2::CENTER_CENTER, "RED", m.fs(11.0), LCARS_BLACK);

    nav
}
