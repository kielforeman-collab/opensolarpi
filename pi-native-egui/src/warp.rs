//! LCARS power-flow main screen, in the style of the LCARS Website
//! Template Classic theme (thelcars.com main screen): top elbow bar with
//! a segmented arm, left column of pill buttons, black content panels,
//! Classic palette — and the warp-core display photo (USS SEKVAL
//! NCC-1923) for the shape language.
//!
//! Layout — the LCARdS Picard Split Screen (live demo), in the
//! 1024x600 design space, scaled to the window: four stat pills, then
//! a status table beside a gauge bank; a segmented cut; then the
//! power-flow schematic in place of the Enterprise — battery rack at
//! centre (10 RX-LFP48100 pods), RX-12K inverter to its right, solar
//! strings across the top, sub generator and home load at the right —
//! with a code-block column on the left and today's-output chart +
//! subsystems on the right. Animated flow runs PV string input ->
//! inverter -> battery rack; charging flows into the rack, discharging
//! flows back out toward the loads. Stand-alone system: the sub
//! generator replaces every grid element — no grid anywhere.
//!
//! Labels use the manufacturers' own terms (RUiXU RX series User Manual
//! and RX-LFP48100 Operation and Maintenance Manual), not invented ones:
//! battery pack / battery module, battery system / cluster, BMS, SOC,
//! SOH, Positive / Negative terminal, RUN, ALM, PV string input, MPPT,
//! battery port, AC output, backup mode, GEN input, load monitor. The
//! stardate, registry and LCARS look are the theme; the hardware words
//! are real.
//!
//! The geometry is drawn with egui paths (arcs sampled explicitly):
//! the panels' corners are true LCARS elbows — a vertical strip
//! sweeping 90 deg into a horizontal bar, one path with a convex outer
//! arc and a concave inner arc — and the buttons are bar-end pills
//! (rectangle + semicircle) or capped slabs (round left, flat right).
//! Colours alone are not the theme here; the shapes are the theme.
//! (lcarsde is GPL-2.0, so none of its code is copied — only the
//! geometry and constants, re-derived here in Rust/egui.)
//!
//! Theme layer (LCARdS alignment, 2026-12-04): every colour, font and
//! gap comes from `crate::lcars` — no literals here. The shell (top bar
//! elbow + arm, left nav slabs, bottom bar) is drawn by the `draw_shell_*`
//! helpers so the sub-views in `main.rs` share exactly the same frame.

use crate::lcars::{self, AlertMode, Palette};
use crate::{Pack, Sample, View};
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Stroke, Vec2};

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

/// Append points along an arc to `pts`. Angles are radians in egui's
/// y-down coordinate space (0 = +x/right, PI/2 = +y/down).
fn arc_pts(pts: &mut Vec<Pos2>, center: Pos2, r: f32, a0: f32, a1: f32) {
    use std::f32::consts::PI;
    let _ = PI;
    let span = (a1 - a0).abs();
    let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
    for i in 0..=n {
        let a = a0 + (a1 - a0) * (i as f32 / n as f32);
        pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
}

fn path_fill(p: &Painter, pts: Vec<Pos2>, color: Color32) {
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: color,
        stroke: egui::Stroke::NONE.into(),
    }));
}

fn path_stroke(p: &Painter, pts: Vec<Pos2>, color: Color32, width: f32) {
    p.add(egui::Shape::Path(egui::epaint::PathShape {
        points: pts,
        closed: true,
        fill: Color32::TRANSPARENT,
        stroke: egui::Stroke::new(width, color).into(),
    }));
}

/// Rounded-rect outline as a path, with an independent radius per corner
/// (nw/ne/se/sw, in live pixels). Arcs are sampled explicitly — this is
/// the primitive the LCARS elbow is built from, not a fill shortcut.
fn rounded_rect_path(rect: Rect, nw: f32, ne: f32, se: f32, sw: f32) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let mut pts = Vec::new();
    // NW corner: left point -> top point.
    arc_pts(&mut pts, Pos2::new(rect.min.x + nw, rect.min.y + nw), nw, PI, 3.0 * PI / 2.0);
    // NE corner: top point -> right point.
    arc_pts(&mut pts, Pos2::new(rect.max.x - ne, rect.min.y + ne), ne, -PI / 2.0, 0.0);
    // SE corner: right point -> bottom point.
    arc_pts(&mut pts, Pos2::new(rect.max.x - se, rect.max.y - se), se, 0.0, PI / 2.0);
    // SW corner: bottom point -> left point.
    arc_pts(&mut pts, Pos2::new(rect.min.x + sw, rect.max.y - sw), sw, PI / 2.0, PI);
    pts
}

/// Bar-end pill (lcarsde `drawBarEndLeft`/`drawBarEndRight`): a rectangle
/// with a semicircle of radius height/2 at each end.
fn pill_path(rect: Rect) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let r = rect.height() / 2.0;
    let mut pts = Vec::new();
    // Right end: top -> bottom through +x.
    arc_pts(&mut pts, Pos2::new(rect.max.x - r, rect.center().y), r, -PI / 2.0, PI / 2.0);
    // Left end: bottom -> top through -x.
    arc_pts(&mut pts, Pos2::new(rect.min.x + r, rect.center().y), r, PI / 2.0, 3.0 * PI / 2.0);
    pts
}

/// Left segment of a segmented pill strip: rounded on the left end only,
/// square on the right where it joins the next segment. Also the `capped`
/// menu slab (round left, flat right abutting content).
fn seg_left_path(rect: Rect) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let r = rect.height() / 2.0;
    let mut pts = vec![
        Pos2::new(rect.max.x, rect.min.y),
        Pos2::new(rect.max.x, rect.max.y),
    ];
    arc_pts(&mut pts, Pos2::new(rect.min.x + r, rect.center().y), r, PI / 2.0, 3.0 * PI / 2.0);
    pts
}


/// Scale a path's points about a centre (for hover glow / tap bounce).
fn scale_pts(pts: Vec<Pos2>, center: Pos2, f: f32) -> Vec<Pos2> {
    pts.into_iter()
        .map(|pt| Pos2::new(center.x + (pt.x - center.x) * f, center.y + (pt.y - center.y) * f))
        .collect()
}

/// Shrink/grow a rect about its centre.
fn scaled_rect(rect: Rect, f: f32) -> Rect {
    let c = rect.center();
    let half = rect.size() * 0.5 * f;
    Rect::from_center_size(c, half * 2.0)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum BtnShape {
    SegLeft,
}

fn shape_path(shape: BtnShape, rect: Rect) -> Vec<Pos2> {
    match shape {
        BtnShape::SegLeft => seg_left_path(rect),
    }
}

fn pill(p: &Painter, rect: Rect, color: Color32) {
    path_fill(p, pill_path(rect), color);
}


/// Draw a button from an explicit path shape and return true when clicked.
/// Feedback follows LCARdS §1.8: glow on hover, bounce on tap, a small
/// press scale while held — never the flat lighten/darken. The label sits
/// bottom-right (LCARdS preset default), never centred. Interaction is
/// resolved before drawing so the feedback colour is the one painted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_btn(
    p: &Painter,
    ui: &mut egui::Ui,
    rect: Rect,
    base: Color32,
    shape: BtnShape,
    label: &str,
    font_size: f32,
    text_color: Color32,
) -> bool {
    let id = ui.id().with((rect.min.x as i32, rect.min.y as i32));
    let resp = ui.interact(rect, id, egui::Sense::click());
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        ui.ctx().memory_mut(|m| m.data.insert_temp(id, now));
        crate::sound::play(lcars::SoundEvent::CardTap);
    }
    // Hover-start sound (once per entry, not every frame).
    let was_hovered = ui.ctx().memory(|m| m.data.get_temp::<bool>(id));
    if resp.hovered() && was_hovered != Some(true) {
        crate::sound::play(lcars::SoundEvent::CardHover);
    }
    ui.ctx().memory_mut(|m| m.data.insert_temp(id, resp.hovered()));
    // Tap bounce: 400 ms from the stored click time.
    let tap_t = ui
        .ctx()
        .memory(|m| m.data.get_temp::<f64>(id))
        .map(|t| (now - t) as f32)
        .unwrap_or(99.0);
    let mut scale = if lcars::reduced_motion() {
        1.0
    } else {
        lcars::bounce_scale(tap_t)
    };
    if resp.is_pointer_button_down_on() {
        scale *= 0.96;
    }
    let vis = scaled_rect(rect, scale);
    // Hover glow: a slightly enlarged halo of the base colour.
    let glow = if lcars::reduced_motion() {
        0.0
    } else {
        lcars::glow_alpha(ui.ctx(), id, resp.hovered())
    };
    if glow > 0.01 {
        path_fill(
            p,
            scale_pts(shape_path(shape, rect), rect.center(), 1.0 + 0.05 * glow),
            lcars::alpha(base, 0.30 * glow),
        );
    }
    path_fill(p, shape_path(shape, vis), base);
    p.text(
        Pos2::new(vis.max.x - font_size * 0.6, vis.max.y - font_size * 0.45),
        Align2::RIGHT_BOTTOM,
        label,
        FontId::new(font_size, FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
        text_color,
    );
    resp.clicked()
}


/// Antonio label text.
fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(
        pos,
        align,
        s,
        FontId::new(size, FontFamily::Name(lcars::FONT_ANTONIO.into())),
        color,
    );
}

/// Antonio bold — titles, numbers, button labels.
fn text_bold(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(
        pos,
        align,
        s,
        FontId::new(size, FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
        color,
    );
}

/// Monospace — only for code numbers and cascades, never for labels.
fn mono(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, FontId::monospace(size), color);
}

fn fmt_w(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.2} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// Compact power for the narrow per-string readouts ("2.6 kW", "850 W").
fn fmt_w_short(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.1} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// LED state, mirroring the RX-12K manual's indicator behaviour (§2.8)
/// where the live data supports it: solid = the OK/active state, blinking
/// = the manual's blink state, off = the manual's off state.
#[derive(Clone, Copy, PartialEq)]
enum Led {
    Off,
    Solid,
    BlinkSlow, // ~4 s period, brief on-blip (manual standby blink)
    BlinkFast, // ~1 s period (manual charging / fault blink)
}

fn led_on(state: Led, now: f32) -> bool {
    match state {
        Led::Off => false,
        Led::Solid => true,
        Led::BlinkSlow => now % 4.0 < 0.25,
        Led::BlinkFast => now % 1.0 < 0.5,
    }
}

fn led_dot(p: &Painter, center: Pos2, r: f32, color: Color32, state: Led, now: f32) {
    if led_on(state, now) {
        p.circle_filled(center, r, color);
    } else {
        p.circle_filled(center, r, Color32::from_rgb(0x33, 0x33, 0x33));
        p.circle_stroke(center, r, Stroke::new(1.0, lcars::darken(color, 0.5)));
    }
}

/// Animated power-flow conduit: a dim pipe with bright dashes travelling
/// along it. `dir` +1 moves right, -1 moves left. Speed and brightness
/// come from the live power; below ~2% of max the pipe is dim and still.
/// `power_w` is signed for the battery conduit only through `dir` — the
/// caller picks the direction from the sign and passes |power| here.
fn flow_pipe(
    p: &Painter,
    x0: f32,
    x1: f32,
    y: f32,
    dir: f32,
    power_w: f64,
    max_w: f64,
    now: f32,
    s: f32,
    color: Color32,
) {
    let pipe = Rect::from_min_size(Pos2::new(x0, y - 3.0 * s), Vec2::new(x1 - x0, 6.0 * s));
    p.rect_filled(pipe, 3.0 * s, Color32::from_rgb(0x2A, 0x2A, 0x2A));
    let frac = (power_w.abs() / max_w).clamp(0.0, 1.0) as f32;
    if frac < 0.02 {
        return; // dim and still at zero power (night / idle)
    }
    let speed = (30.0 + 140.0 * frac) * s; // live px per second
    let spacing = 30.0 * s;
    let dash = 12.0 * s;
    let offset = (now * speed * dir).rem_euclid(spacing);
    let bright = lcars::darken(color, 1.0 - (0.35 + 0.65 * frac));
    let mut x = x0 - spacing + offset;
    while x < x1 {
        let d0 = x.max(x0);
        let d1 = (x + dash).min(x1);
        if d1 > d0 {
            let r = Rect::from_min_size(
                Pos2::new(d0, y - 2.0 * s),
                Vec2::new(d1 - d0, 4.0 * s),
            );
            p.rect_filled(r, 2.0 * s, bright);
        }
        x += spacing;
    }
}

/// One readings-table row: label left, value right-aligned, on black.
/// (LCARdS readings-table pattern; spec §4 right data blocks.)
#[allow(clippy::too_many_arguments)]
fn table_row(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    label: &str,
    value: &str,
    size: f32,
    pal: &Palette,
) {
    text(p, m.p(x, y), Align2::LEFT_TOP, label, m.fs(size), pal.text_on_dark);
    text_bold(
        &p,
        m.p(x + w, y),
        Align2::RIGHT_TOP,
        value,
        m.fs(size),
        pal.text_number,
    );
}

/// One RX-LFP48100 battery pack as a rack-module panel, in the style of
/// the real unit's front panel (manual §3.3): Positive terminal (red)
/// one end, Negative terminal (black) the other, four SOC segment LEDs,
/// RUN and ALM dots, RX-LFP48100 label — plus the live pack SOC. The
/// four SOC segments match the displayed SOC.
///
/// LCARS panel (`panel-dark` / `panel-flagged`): square corners, no
/// outline stroke — a thin accent flag on the left edge marks the
/// active (charging) or alarmed pod. Labels in Antonio, numbers
/// right-aligned. The layout is relative to the rect width, so the same
/// pod works in the split screen's narrow rack (per-pack voltage is
/// shown only when the pod is wide enough for it — the bank voltage is
/// in the status table and the Energy view).
fn draw_pack_pod(p: &Painter, rect: Rect, pod: &Pack, label: &str, now: f32, s: f32, pal: &Palette) {
    // Square-cornered dark panel, no stroke.
    p.rect_filled(rect, 0.0, lcars::DARK);
    // Accent flag on the left edge: green while charging, mars when the
    // BMS reports alarms, none otherwise.
    let flag = if pod.alarms {
        Some(lcars::MARS)
    } else if pod.online && pod.current_a > 0.5 {
        Some(lcars::GREEN)
    } else {
        None
    };
    if let Some(c) = flag {
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(4.0 * s, rect.height())),
            0.0,
            c,
        );
    }
    let cy = rect.center().y;
    let text_c = if pod.online {
        pal.text_on_dark
    } else {
        Color32::from_rgb(0x88, 0x88, 0x88)
    };
    // Positive terminal: red dot with a white +.
    let plus = Pos2::new(rect.min.x + 12.0 * s, cy);
    p.circle_filled(plus, 4.0 * s, lcars::RED);
    text(p, plus, Align2::CENTER_CENTER, "+", 8.0 * s, Color32::WHITE);
    // Negative terminal: dark dot with a grey ring and −.
    let minus = Pos2::new(rect.max.x - 10.0 * s, cy);
    p.circle_filled(minus, 4.0 * s, Color32::from_rgb(0x11, 0x11, 0x11));
    p.circle_stroke(minus, 4.0 * s, Stroke::new(1.0 * s, lcars::TAN));
    text(p, minus, Align2::CENTER_CENTER, "−", 8.0 * s, Color32::from_rgb(0xCC, 0xCC, 0xCC));
    // Pack label, Antonio.
    text(
        &p,
        Pos2::new(rect.min.x + 24.0 * s, cy),
        Align2::LEFT_CENTER,
        label,
        9.0 * s,
        text_c,
    );
    // RUN dot (manual §3.3.3.4): charging = on, discharging = flashing,
    // standby = slow flash, offline = off.
    let run_state = if !pod.online {
        Led::Off
    } else if pod.current_a > 0.5 {
        Led::Solid
    } else if pod.current_a < -0.5 {
        Led::BlinkFast
    } else {
        Led::BlinkSlow
    };
    led_dot(p, Pos2::new(rect.min.x + 74.0 * s, cy), 3.5 * s, lcars::GREEN, run_state, now);
    // ALM dot: on when the BMS reports alarms for this pack.
    let alm_state = if pod.alarms { Led::Solid } else { Led::Off };
    led_dot(p, Pos2::new(rect.min.x + 86.0 * s, cy), 3.5 * s, lcars::RED, alm_state, now);
    // Four SOC segments (manual §3.3.3.4): lit per charge quartile,
    // right-aligned so they end before the SOC readout.
    let wide = rect.width() > 260.0 * s;
    let soc_x = rect.max.x - if wide { 62.0 * s } else { 26.0 * s };
    let seg_w = 10.0 * s;
    let seg_h = 7.0 * s;
    let mut sx = soc_x - 4.0 * seg_w - 3.0 * 2.0 * s;
    for i in 0..4 {
        let lit = pod.online && pod.soc_pct >= (i as f64 + 1.0) * 25.0;
        let r = Rect::from_min_size(Pos2::new(sx, cy - seg_h / 2.0), Vec2::new(seg_w, seg_h));
        p.rect_filled(r, 2.0 * s, if lit { lcars::GREEN } else { Color32::from_rgb(0x33, 0x33, 0x33) });
        sx += seg_w + 2.0 * s;
    }
    // Live voltage (wide pods only) + SOC, right-aligned before the
    // negative terminal.
    if pod.online {
        if wide {
            text_bold(
                &p,
                Pos2::new(rect.max.x - 58.0 * s, cy),
                Align2::RIGHT_CENTER,
                &format!("{:.1} V", pod.voltage_v),
                9.0 * s,
                pal.text_number,
            );
        }
        text_bold(
            &p,
            Pos2::new(rect.max.x - 22.0 * s, cy),
            Align2::RIGHT_CENTER,
            &format!("{:.0}%", pod.soc_pct),
            9.0 * s,
            pal.text_number,
        );
    } else {
        text(
            &p,
            Pos2::new(rect.max.x - 22.0 * s, cy),
            Align2::RIGHT_CENTER,
            "OFFLINE",
            9.0 * s,
            lcars::TAN,
        );
    }
}


/// Short inverter display name: the model when it is a known one, else
/// the raw name truncated.
fn short_model(inv_name: &str) -> String {
    if inv_name.contains("RX-12K") {
        "RX-12K".to_string()
    } else if inv_name.contains("12000XP") {
        "EG4 12000XP".to_string()
    } else {
        inv_name.chars().take(12).collect()
    }
}

// ---------------------------------------------------------------------------
// Shared shell — one frame for every view (warp + sub-views)
// ---------------------------------------------------------------------------

/// The 1024x600 design space mapped into `avail`: origin + scale.
pub fn shell_scale(avail: Rect) -> (Pos2, f32) {
    let s = (avail.width() / 1024.0).min(avail.height() / 600.0);
    let w = 1024.0 * s;
    let h = 600.0 * s;
    let origin = Pos2::new(
        avail.min.x + (avail.width() - w) / 2.0,
        avail.min.y + (avail.height() - h) / 2.0,
    );
    (origin, s)
}

/// Top bar: `header-left` elbow + segmented arm (LCARdS §1.5). The elbow
/// block is 210 px wide with a vertical leg descending to the rack top;
/// the arm is 20 px in 4 segments; the title sits top-right on the arm.
pub fn draw_shell_top(p: &Painter, origin: Pos2, s: f32, site_name: &str, pal: &Palette) {
    let m = Map { origin, s };
    // Elbow: bar x=124..334, y=8..40, leg x=124..156 down to y=80.
    // Outer convex arc r=16 top-left; inner concave fillet r=8 at (156,40).
    let mut pts: Vec<Pos2> = vec![m.p(140.0, 8.0), m.p(334.0, 8.0), m.p(334.0, 40.0), m.p(164.0, 40.0)];
    arc_pts(&mut pts, m.p(164.0, 48.0), 8.0 * s, 3.0 * std::f32::consts::PI / 2.0, std::f32::consts::PI);
    pts.push(m.p(156.0, 80.0));
    pts.push(m.p(124.0, 80.0));
    pts.push(m.p(124.0, 24.0));
    arc_pts(&mut pts, m.p(140.0, 24.0), 16.0 * s, std::f32::consts::PI, 3.0 * std::f32::consts::PI / 2.0);
    path_fill(p, pts, pal.primary);
    text_bold(
        &p,
        Pos2::new(m.p(334.0, 0.0).x - 8.0 * s, m.p(0.0, 40.0).y - 5.0 * s),
        Align2::RIGHT_BOTTOM,
        "OPEN SOLAR PI",
        m.fs(15.0),
        pal.text_on_light,
    );
    // Segmented arm: 4 segments, 20 px tall, GAP apart.
    let arm_colors = [pal.tertiary, pal.secondary, pal.blue, pal.primary];
    let x0 = 339.0;
    let total = 1016.0 - x0;
    let seg_w = (total - 3.0 * lcars::GAP) / 4.0;
    for (i, color) in arm_colors.iter().enumerate() {
        let r = m.r(x0 + i as f32 * (seg_w + lcars::GAP), 14.0, seg_w, 20.0);
        p.rect_filled(r, 0.0, *color);
    }
    // Title top-right, black on the last (orange) segment. The arm's
    // segments sit 5 px apart, so a title straddling a gap loses the
    // glyph that lands in it — measure and shrink (then drop the
    // registry suffix) until it fits inside the orange segment.
    let seg_start = m.p(x0 + 3.0 * (seg_w + lcars::GAP), 0.0).x;
    let title_right = m.p(1016.0, 0.0).x - 8.0 * s;
    let title_max_w = (title_right - (seg_start + 8.0 * s)).max(40.0 * s);
    let fit_title = |p: &Painter, text: &str, fs: f32| {
        p.layout_no_wrap(
            text.to_string(),
            FontId::new(fs, FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
            pal.text_on_light,
        )
    };
    let mut title = format!("{}  •  NCC-1923", site_name.to_uppercase());
    let mut fs = m.fs(14.0);
    let mut galley = fit_title(p, &title, fs);
    while galley.size().x > title_max_w && fs > m.fs(10.0) {
        fs -= 1.0 * s;
        galley = fit_title(p, &title, fs);
    }
    if galley.size().x > title_max_w {
        title = site_name.to_uppercase();
        fs = m.fs(14.0);
        galley = fit_title(p, &title, fs);
        while galley.size().x > title_max_w && fs > m.fs(10.0) {
            fs -= 1.0 * s;
            galley = fit_title(p, &title, fs);
        }
    }
    p.galley(
        Pos2::new(title_right - galley.size().x, m.p(0.0, 24.0).y - galley.size().y / 2.0),
        galley,
        pal.text_on_light,
    );
}

/// Section bar (second row): `bar-label` on the left, segmented arm to
/// the right edge. The label bar starts clear of the top bar's elbow leg.
pub fn draw_shell_section(p: &Painter, origin: Pos2, s: f32, label: &str, pal: &Palette) {
    let m = Map { origin, s };
    let bar = m.r(161.0, 48.0, 133.0, 24.0);
    p.rect_filled(bar, 0.0, pal.blue);
    text_bold(
        &p,
        Pos2::new(bar.max.x - 8.0 * s, bar.max.y - 4.0 * s),
        Align2::RIGHT_BOTTOM,
        label,
        m.fs(13.0),
        pal.text_on_light,
    );
    let arm_colors = [pal.brick, pal.gold, pal.sky, pal.tertiary];
    let x0 = 299.0;
    let total = 1016.0 - x0;
    let seg_w = (total - 3.0 * lcars::GAP) / 4.0;
    for (i, color) in arm_colors.iter().enumerate() {
        let r = m.r(x0 + i as f32 * (seg_w + lcars::GAP), 48.0, seg_w, 24.0);
        p.rect_filled(r, 0.0, *color);
    }
}

/// Code-block column (LCARdS texture blocks, 54x24) under the nav.
fn draw_code_blocks(p: &Painter, m: &Map, pal: &Palette) {
    // Filler slab down to the bottom-left elbow.
    let slab = m.r(8.0, 278.0, 180.0, 145.0);
    p.rect_filled(slab, 0.0, pal.quaternary);
    const CODES: [&str; 15] = [
        "13-650", "0099•06", "07-411", "22-908", "31-207", "45-113", "08-662", "19-304", "27-551",
        "03-778", "12-409", "06-235", "18-940", "29-316", "05-187",
    ];
    let colors = [
        pal.primary,
        pal.tertiary,
        pal.blue,
        pal.secondary,
        pal.gold,
        pal.brick,
        pal.sky,
        lcars::tone(&lcars::GRAY_TONES, 70),
        lcars::tone(&lcars::ORANGE_TONES, 30),
        pal.primary,
        pal.tertiary,
        pal.blue,
        pal.secondary,
        pal.gold,
        pal.brick,
    ];
    for row in 0..5 {
        for col in 0..3 {
            let i = row * 3 + col;
            let r = m.r(13.0 + col as f32 * 59.0, 283.0 + row as f32 * 29.0, 54.0, 24.0);
            p.rect_filled(r, 0.0, colors[i]);
            mono(
                &p,
                Pos2::new(r.max.x - 4.0 * m.s, r.max.y - 3.0 * m.s),
                Align2::RIGHT_BOTTOM,
                CODES[i],
                m.fs(9.0),
                pal.text_on_light,
            );
        }
    }
}

/// Left nav: `capped` slabs (round left, flat right), 180x40 at GAP
/// pitch, labels bottom-right; code-block column + filler below; the
/// bottom-left frame elbow. Returns a navigation target on click.
pub fn draw_shell_nav(
    p: &Painter,
    ui: &mut egui::Ui,
    origin: Pos2,
    s: f32,
    current: View,
    pal: &Palette,
) -> Option<View> {
    let m = Map { origin, s };
    let mut nav: Option<View> = None;
    let col: [(View, &str, Color32); 6] = [
        (View::WarpCore, "POWER FLOW", pal.secondary),
        (View::Energy, "ENERGY", pal.secondary),
        (View::Devices, "DEVICES", pal.blue),
        (View::Controls, "CONTROLS", pal.gold),
        (View::Alerts, "ALERTS", pal.brick),
        (View::Settings, "SETTINGS", pal.sky),
    ];
    for (i, (target, label, color)) in col.iter().enumerate() {
        let y = 8.0 + i as f32 * (40.0 + lcars::GAP);
        let rect = m.r(8.0, y, 180.0, 40.0);
        let active = *target == current;
        // Active view is the primary fill (plus a toggle-tab line on top);
        // inactive slabs cycle the secondary roles. No white outlines.
        let fill = if active { pal.primary } else { *color };
        if shape_btn(p, ui, rect, fill, BtnShape::SegLeft, label, m.fs(16.0), pal.text_on_light) {
            nav = Some(*target);
        }
        if active {
            let line = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y),
                Vec2::new(rect.width(), 3.0 * s),
            );
            p.rect_filled(line, 0.0, pal.text_on_dark);
        }
    }
    draw_code_blocks(p, &m, pal);
    // Elbow under the column: the photo's left frame sweeps down and
    // right along the bottom — a big convex outer arc (r=40), one path,
    // not a rounded rect.
    let mut frame_pts = vec![
        m.p(8.0, 428.0),
        m.p(116.0, 428.0),
        m.p(116.0, 592.0),
        m.p(48.0, 592.0),
    ];
    arc_pts(
        &mut frame_pts,
        m.p(48.0, 552.0),
        40.0 * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    path_fill(p, frame_pts, pal.primary);
    nav
}

/// Bottom bar: bottom-left grey elbow (leg overlapping the rack's
/// bottom-left corner — an interlocking sweep) + 16 px segmented arm,
/// stardate/time gold right-aligned, and ONE alert pill (no chips).
pub fn draw_shell_bottom(
    p: &Painter,
    origin: Pos2,
    s: f32,
    clock: &str,
    stardate: &str,
    mode: AlertMode,
    pal: &Palette,
    now: f32,
) {
    let m = Map { origin, s };
    // Elbow: bar x=124..1016, y=548..584, leg x=124..142 up to y=512.
    // Outer convex arc r=18 bottom-left; inner concave fillet r=6.
    let mut pts: Vec<Pos2> = vec![m.p(1016.0, 548.0), m.p(148.0, 548.0)];
    arc_pts(&mut pts, m.p(148.0, 554.0), 6.0 * s, 3.0 * std::f32::consts::PI / 2.0, std::f32::consts::PI);
    pts.push(m.p(142.0, 512.0));
    pts.push(m.p(124.0, 512.0));
    pts.push(m.p(124.0, 566.0));
    arc_pts(&mut pts, m.p(142.0, 566.0), 18.0 * s, std::f32::consts::PI, std::f32::consts::PI / 2.0);
    pts.push(m.p(1016.0, 584.0));
    path_fill(p, pts, pal.quaternary);
    // Segmented arm: 4 segments, 16 px tall.
    let arm_colors = [pal.primary, pal.tertiary, pal.secondary, pal.blue];
    let x0 = 147.0;
    let total = 700.0 - x0;
    let seg_w = (total - 3.0 * lcars::GAP) / 4.0;
    for (i, color) in arm_colors.iter().enumerate() {
        let r = m.r(x0 + i as f32 * (seg_w + lcars::GAP), 558.0, seg_w, 16.0);
        p.rect_filled(r, 0.0, *color);
    }
    // Stardate / time, gold, right-aligned.
    text_bold(
        &p,
        Pos2::new(m.p(880.0, 0.0).x, m.p(0.0, 566.0).y),
        Align2::RIGHT_CENTER,
        &format!("STARDATE {stardate}  •  {clock}"),
        m.fs(13.0),
        pal.text_number,
    );
    // One alert pill, pulsing while the mode is not nominal.
    let pill_rect = m.r(890.0, 556.0, 80.0, 20.0);
    let pill_rect = if mode == AlertMode::Green || lcars::reduced_motion() {
        pill_rect
    } else {
        scaled_rect(pill_rect, lcars::pulse_scale(now))
    };
    pill(p, pill_rect, mode.pill_color());
    text_bold(
        &p,
        pill_rect.center(),
        Align2::CENTER_CENTER,
        mode.label(),
        m.fs(11.0),
        pal.text_on_light,
    );
}

/// Split a formatted power string into number + unit
/// ("10.33 kW" -> ("10.33", "kW")).
fn split_w_str(s: &str) -> (&str, &str) {
    match s.find(' ') {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    }
}

/// One stat pill (Figma ref, capped-left like the preview): label top,
/// big number + small unit, sub-line — all left-aligned behind a
/// 22 px stripe. Display-only (no interaction).
#[allow(clippy::too_many_arguments)]
fn stat_pill(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    color: Color32,
    stripe: Color32,
    label: &str,
    num: &str,
    unit: &str,
    sub: &str,
    pal: &Palette,
) {
    let rect = m.r(x, y, w, 54.0);
    path_fill(p, seg_left_path(rect), color);
    let stripe_rect = Rect::from_min_size(rect.min, Vec2::new(22.0 * m.s, rect.height()));
    path_fill(p, seg_left_path(stripe_rect), stripe);
    let tx = rect.min.x + 30.0 * m.s;
    text_bold(
        &p,
        Pos2::new(tx, rect.min.y + 5.0 * m.s),
        Align2::LEFT_TOP,
        label,
        m.fs(9.0),
        pal.text_on_light,
    );
    let galley = p.layout_no_wrap(
        num.to_string(),
        FontId::new(m.fs(22.0), FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
        pal.text_on_light,
    );
    p.galley(
        Pos2::new(tx, rect.min.y + 16.0 * m.s),
        galley.clone(),
        pal.text_on_light,
    );
    text_bold(
        &p,
        Pos2::new(tx + galley.size().x + 3.0 * m.s, rect.min.y + 16.0 * m.s + 7.0 * m.s),
        Align2::LEFT_TOP,
        unit,
        m.fs(11.0),
        pal.text_on_light,
    );
    text(
        &p,
        Pos2::new(tx, rect.max.y - 3.0 * m.s),
        Align2::LEFT_BOTTOM,
        sub,
        m.fs(8.0),
        pal.text_on_light,
    );
}

/// One status-table row (LCARdS data-grid: number, name, value, state):
/// number in mono, label left, value right-aligned in gold, state
/// right-aligned in its state colour. 17 px rows on black.
#[allow(clippy::too_many_arguments)]
fn status_row(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    num: &str,
    label: &str,
    value: &str,
    state: &str,
    state_color: Color32,
    pal: &Palette,
) {
    mono(
        &p,
        m.p(x, y + 2.0),
        Align2::LEFT_TOP,
        num,
        m.fs(9.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    text(
        &p,
        m.p(x + 24.0, y + 2.0),
        Align2::LEFT_TOP,
        label,
        m.fs(11.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(x + w - 84.0, y + 2.0),
        Align2::RIGHT_TOP,
        value,
        m.fs(11.0),
        pal.text_number,
    );
    text_bold(
        &p,
        m.p(x + w, y + 2.0),
        Align2::RIGHT_TOP,
        state,
        m.fs(11.0),
        state_color,
    );
    p.rect_filled(
        Rect::from_min_size(m.p(x, y + 17.0), Vec2::new(w * m.s, 1.0 * m.s)),
        0.0,
        Color32::from_rgb(0x22, 0x22, 0x22),
    );
}

/// One gauge-bank row (LCARdS gauge-basic: 64 px panel-dark label, 10 px
/// bar, right-aligned value). 18 px rows.
#[allow(clippy::too_many_arguments)]
fn gauge_row(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    label: &str,
    frac: f32,
    value: &str,
    color: Color32,
    pal: &Palette,
) {
    let lr = m.r(x, y, 64.0, 18.0);
    p.rect_filled(lr, 0.0, lcars::DARK);
    text_bold(
        &p,
        Pos2::new(lr.max.x - 5.0 * m.s, lr.max.y - 3.0 * m.s),
        Align2::RIGHT_BOTTOM,
        label,
        m.fs(10.0),
        pal.text_on_dark,
    );
    let track = Rect::from_min_size(
        m.p(x + 69.0, y + 4.0),
        Vec2::new((w - 69.0 - 48.0) * m.s, 10.0 * m.s),
    );
    p.rect_filled(track, 0.0, Color32::from_rgb(0x22, 0x22, 0x22));
    let f = frac.clamp(0.0, 1.0);
    if f > 0.005 {
        let fill = Rect::from_min_size(track.min, Vec2::new(track.width() * f, track.height()));
        p.rect_filled(fill, 0.0, color);
    }
    text_bold(
        &p,
        m.p(x + w, y + 2.0),
        Align2::RIGHT_TOP,
        value,
        m.fs(12.0),
        pal.text_number,
    );
}

/// Animated power-flow conduit, vertical twin of `flow_pipe`.
#[allow(clippy::too_many_arguments)]
fn flow_pipe_v(
    p: &Painter,
    y0: f32,
    y1: f32,
    x: f32,
    dir: f32,
    power_w: f64,
    max_w: f64,
    now: f32,
    s: f32,
    color: Color32,
) {
    let pipe = Rect::from_min_size(Pos2::new(x - 3.0 * s, y0), Vec2::new(6.0 * s, y1 - y0));
    p.rect_filled(pipe, 3.0 * s, Color32::from_rgb(0x2A, 0x2A, 0x2A));
    let frac = (power_w.abs() / max_w).clamp(0.0, 1.0) as f32;
    if frac < 0.02 {
        return; // dim and still at zero power
    }
    let speed = (30.0 + 140.0 * frac) * s;
    let spacing = 30.0 * s;
    let dash = 12.0 * s;
    let offset = (now * speed * dir).rem_euclid(spacing);
    let bright = lcars::darken(color, 1.0 - (0.35 + 0.65 * frac));
    let mut y = y0 - spacing + offset;
    while y < y1 {
        let d0 = y.max(y0);
        let d1 = (y + dash).min(y1);
        if d1 > d0 {
            let r = Rect::from_min_size(Pos2::new(x - 2.0 * s, d0), Vec2::new(4.0 * s, d1 - d0));
            p.rect_filled(r, 2.0 * s, bright);
        }
        y += spacing;
    }
}

/// Leader line, vertical then horizontal (down from a bar label into a
/// part below-right). One bend, small corner radius — LCARdS labelled
/// schematic: bends read as curves, never square corners.
fn leader_line_vh(p: &Painter, from: Pos2, to: Pos2, color: Color32, s: f32) {
    use std::f32::consts::PI;
    let r = 8.0 * s;
    let w = 1.5 * s;
    p.line_segment([from, Pos2::new(from.x, to.y - r)], Stroke::new(w, color));
    let mut pts = Vec::new();
    arc_pts(&mut pts, Pos2::new(from.x + r, to.y - r), r, PI, PI / 2.0);
    p.add(egui::Shape::line(pts, Stroke::new(w, color)));
    p.line_segment([Pos2::new(from.x + r, to.y), to], Stroke::new(w, color));
}

/// Leader line, horizontal then vertical (up from a label below into a
/// part above). One bend, small corner radius.
fn leader_line_hv(p: &Painter, from: Pos2, to: Pos2, color: Color32, s: f32) {
    use std::f32::consts::PI;
    let r = 8.0 * s;
    let w = 1.5 * s;
    p.line_segment([from, Pos2::new(to.x - r, from.y)], Stroke::new(w, color));
    let mut pts = Vec::new();
    arc_pts(&mut pts, Pos2::new(to.x - r, from.y - r), r, 0.0, -PI / 2.0);
    p.add(egui::Shape::line(pts, Stroke::new(w, color)));
    p.line_segment([Pos2::new(to.x, from.y - r), to], Stroke::new(w, color));
}

/// Code-block column for the split's lower half (LCARdS Picard side
/// column: 64x24 tracks — 54x24 here in the 1024 design space — mostly
/// structure tones, one accent, broken by a short number cascade; the
/// screen's one cascade lives here).
fn draw_split_code_column(p: &Painter, m: &Map, pal: &Palette) {
    const ROWS_A: [[&str; 2]; 5] = [
        ["18-420", "53-784"],
        ["56-290", "82-656"],
        ["57-104", "71-815"],
        ["34-329", "85-268"],
        ["38-787", "37-778"],
    ];
    const ROWS_B: [[&str; 2]; 3] = [
        ["71-887", "66-831"],
        ["72-792", "49-355"],
        ["35-355", "67-953"],
    ];
    const CASCADE: [&str; 3] = ["1847•7734", "0291•5488", "61-772•08-19"];
    let colors = [
        pal.primary,
        pal.tertiary,
        pal.blue,
        pal.secondary,
        pal.gold,
        pal.brick,
        pal.sky,
        lcars::tone(&lcars::GRAY_TONES, 70),
        lcars::tone(&lcars::ORANGE_TONES, 30),
        pal.primary,
        pal.tertiary,
        pal.blue,
        pal.secondary,
        pal.gold,
        pal.brick,
        pal.sky,
    ];
    let mut ci = 0usize;
    let mut y = 269.0;
    for row in ROWS_A {
        for col in 0..2 {
            let r = m.r(196.0 + col as f32 * 59.0, y, 54.0, 24.0);
            p.rect_filled(r, 0.0, colors[ci % colors.len()]);
            mono(
                &p,
                Pos2::new(r.max.x - 4.0 * m.s, r.max.y - 3.0 * m.s),
                Align2::RIGHT_BOTTOM,
                row[col],
                m.fs(9.0),
                pal.text_on_light,
            );
            ci += 1;
        }
        y += 29.0;
    }
    for (i, c) in CASCADE.iter().enumerate() {
        mono(
            &p,
            m.p(309.0, 414.0 + i as f32 * 14.0),
            Align2::RIGHT_TOP,
            c,
            m.fs(10.0),
            lcars::tone(&lcars::GRAY_TONES, 70),
        );
    }
    y = 459.0;
    for row in ROWS_B {
        for col in 0..2 {
            let r = m.r(196.0 + col as f32 * 59.0, y, 54.0, 24.0);
            p.rect_filled(r, 0.0, colors[ci % colors.len()]);
            mono(
                &p,
                Pos2::new(r.max.x - 4.0 * m.s, r.max.y - 3.0 * m.s),
                Align2::RIGHT_BOTTOM,
                row[col],
                m.fs(9.0),
                pal.text_on_light,
            );
            ci += 1;
        }
        y += 29.0;
    }
}

/// Today's-output chart (right column, top): a smooth solar bell whose
/// area is scaled to today's energy and whose peak is today's running
/// peak — a model shape from the live totals, not sampled history
/// (the sampled 24 h chart lives on the Energy view). The dot marks
/// the current time of day on the curve.
fn draw_output_chart(p: &Painter, m: &Map, sample: &Sample, pal: &Palette) {
    use chrono::{Local, Timelike};
    let x0 = 745.0;
    let x1 = 1016.0;
    let y0 = 290.0;
    let y1 = 348.0;
    text(
        &p,
        m.p(x0, 269.0),
        Align2::LEFT_TOP,
        "TODAY'S OUTPUT",
        m.fs(11.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(x1, 269.0),
        Align2::RIGHT_TOP,
        &format!("{:.1} kWh", sample.pv_today_kwh.unwrap_or(0.0)),
        m.fs(20.0),
        pal.text_number,
    );
    // Bell: peak at 13:00, ~zero at 06:00/19:00.
    let peak_kw = sample
        .pv_w
        .max(sample.pv_today_kwh.unwrap_or(0.0) / 5.0)
        .max(100.0);
    let bell = |t: f64| -> f64 {
        let u = (t - 13.0) / 4.0;
        (-u * u).exp()
    };
    let mut pts: Vec<Pos2> = Vec::new();
    for i in 0..=24 {
        let t = 6.0 + 13.0 * i as f64 / 24.0;
        let frac = (bell(t) * peak_kw / 17100.0).clamp(0.0, 1.0) as f32;
        let x = x0 + (x1 - x0) * (i as f32 / 24.0);
        let y = y1 - frac * (y1 - y0);
        pts.push(m.p(x, y));
    }
    let mut fill_pts = pts.clone();
    fill_pts.push(m.p(x1, y1));
    fill_pts.push(m.p(x0, y1));
    path_fill(p, fill_pts, lcars::alpha(lcars::ORANGE, 0.22));
    p.add(egui::Shape::line(pts, Stroke::new(2.0 * m.s, lcars::ORANGE)));
    // "Now" dot on the curve.
    let now = Local::now();
    let now_h = (now.hour() as f64 + now.minute() as f64 / 60.0).clamp(6.0, 19.0);
    let nx = x0 + (x1 - x0) * ((now_h - 6.0) / 13.0) as f32;
    let nfrac = (bell(now_h) * peak_kw / 17100.0).clamp(0.0, 1.0) as f32;
    let ny = y1 - nfrac * (y1 - y0);
    p.circle_filled(m.p(nx, ny), 4.0 * m.s, lcars::GOLD_TEXT);
    p.circle_stroke(m.p(nx, ny), 4.0 * m.s, Stroke::new(1.0 * m.s, lcars::BLACK));
    // Axis labels.
    let grey = lcars::tone(&lcars::GRAY_TONES, 70);
    text(p, m.p(x0, 350.0), Align2::LEFT_TOP, "06:00", m.fs(8.0), grey);
    text(
        &p,
        m.p((x0 + x1) / 2.0, 350.0),
        Align2::CENTER_TOP,
        "12:00",
        m.fs(8.0),
        grey,
    );
    text(p, m.p(x1, 350.0), Align2::RIGHT_TOP, "19:00", m.fs(8.0), grey);
    // Stats: PV now / load today / peak-sun-hours yield.
    let stats = [
        ("PV NOW", fmt_w_short(sample.pv_w)),
        (
            "LOAD TODAY",
            format!("{:.1} kWh", sample.load_today_kwh.unwrap_or(0.0)),
        ),
        (
            "YIELD",
            format!("{:.1} h", sample.pv_today_kwh.unwrap_or(0.0) / 17.1),
        ),
    ];
    let col_w = (x1 - x0) / 3.0;
    for (i, (label, value)) in stats.iter().enumerate() {
        let sx = x0 + i as f32 * col_w;
        let g = p.layout_no_wrap(
            label.to_string(),
            FontId::new(m.fs(9.0), FontFamily::Name(lcars::FONT_ANTONIO.into())),
            grey,
        );
        p.galley(Pos2::new(m.p(sx, 361.0).x, m.p(0.0, 361.0).y), g.clone(), grey);
        text_bold(
            &p,
            m.p(sx + g.size().x / m.s + 4.0, 361.0),
            Align2::LEFT_TOP,
            value,
            m.fs(11.0),
            pal.text_number,
        );
    }
}

/// One subsystems row: capped badge with a letter, name + detail, state
/// word right-aligned. 33 px rows.
#[allow(clippy::too_many_arguments)]
fn subsystem_row(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    badge: &str,
    badge_color: Color32,
    name: &str,
    detail: &str,
    state: &str,
    state_color: Color32,
    pal: &Palette,
) {
    let br = m.r(x, y + 3.0, 26.0, 26.0);
    path_fill(p, seg_left_path(br), badge_color);
    text_bold(
        &p,
        br.center(),
        Align2::CENTER_CENTER,
        badge,
        m.fs(12.0),
        pal.text_on_light,
    );
    text_bold(
        &p,
        m.p(x + 34.0, y),
        Align2::LEFT_TOP,
        name,
        m.fs(13.0),
        Color32::WHITE,
    );
    text(
        &p,
        m.p(x + 34.0, y + 15.0),
        Align2::LEFT_TOP,
        detail,
        m.fs(10.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    text_bold(
        &p,
        m.p(x + w, y + 8.0),
        Align2::RIGHT_CENTER,
        state,
        m.fs(12.0),
        state_color,
    );
    p.rect_filled(
        Rect::from_min_size(m.p(x, y + 33.0), Vec2::new(w * m.s, 1.0 * m.s)),
        0.0,
        Color32::from_rgb(0x22, 0x22, 0x22),
    );
}

/// Draw the power-flow main screen into the whole central panel.
/// Picard Split Screen (LCARdS live demo): stat pills, then a status
/// table beside a gauge bank; a segmented cut; then the power-flow
/// schematic in place of the Enterprise — battery rack at centre, RX-12K
/// inverter to its right, solar strings across the top, sub generator
/// and home load at the right — with a code-block column on the left
/// and today's-output chart + subsystems on the right. Returns a
/// navigation target when a left-column button is clicked. The frame
/// (top bar, nav, bottom bar) is the shared shell.
pub fn draw_warp_core(
    ui: &mut egui::Ui,
    sample: &Sample,
    site_name: &str,
    clock: &str,
    stardate: &str,
    pal: &Palette,
    mode: AlertMode,
) -> Option<View> {
    let avail = ui.available_rect_before_wrap();
    let (origin, s) = shell_scale(avail);
    let m = Map { origin, s };
    let p = ui.painter().clone();
    let now = ui.input(|i| i.time) as f32;

    // Background: black.
    p.rect_filled(avail, 0.0, lcars::BLACK);

    // ---- Shared shell ----
    draw_shell_top(&p, origin, s, site_name, pal);
    draw_shell_section(&p, origin, s, "POWER FLOW", pal);
    let nav = draw_shell_nav(&p, ui, origin, s, View::WarpCore, pal);
    draw_shell_bottom(&p, origin, s, clock, stardate, mode, pal, now);

    // Content area: x 196..1016, y 80..540 (design space).
    let batt_dir = if sample.batt_w > 50.0 {
        "CHARGING"
    } else if sample.batt_w < -50.0 {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    let gen_running = sample.generator_w > 50.0;
    let strings_online = sample
        .strings
        .iter()
        .filter(|(_, pw, _)| *pw > 50.0)
        .count();
    let n_str = sample.strings.len();

    // ---- Stat pills (Figma ref): PV / load / battery / sub generator ----
    let pill_w = (1016.0 - 196.0 - 3.0 * lcars::GAP) / 4.0;
    let pv_str = fmt_w(sample.pv_w);
    let (pv_num, pv_unit) = split_w_str(&pv_str);
    stat_pill(
        &p,
        &m,
        196.0,
        pill_w,
        80.0,
        pal.primary,
        lcars::GOLD_TEXT,
        "PV PRODUCTION",
        pv_num,
        pv_unit,
        &format!("{:.1} kWh today", sample.pv_today_kwh.unwrap_or(0.0)),
        pal,
    );
    let load_str = fmt_w(sample.load_w);
    let (load_num, load_unit) = split_w_str(&load_str);
    stat_pill(
        &p,
        &m,
        196.0 + (pill_w + lcars::GAP),
        pill_w,
        80.0,
        pal.brick,
        pal.primary,
        "HOME CONSUMPTION",
        load_num,
        load_unit,
        &format!("{:.1} kWh today", sample.load_today_kwh.unwrap_or(0.0)),
        pal,
    );
    stat_pill(
        &p,
        &m,
        196.0 + 2.0 * (pill_w + lcars::GAP),
        pill_w,
        80.0,
        pal.tertiary,
        lcars::GOLD_TEXT,
        "BATTERY",
        &format!("{:.0}", sample.soc),
        "%",
        &format!("{} · {}", batt_dir, fmt_w(sample.batt_w)),
        pal,
    );
    let gen_str = fmt_w(sample.generator_w);
    let (gen_num, gen_unit) = split_w_str(&gen_str);
    stat_pill(
        &p,
        &m,
        196.0 + 3.0 * (pill_w + lcars::GAP),
        pill_w,
        80.0,
        pal.sky,
        lcars::ICE,
        "SUB GENERATOR",
        gen_num,
        gen_unit,
        if gen_running {
            "RUNNING"
        } else {
            "STANDBY · AUTO-START ARMED"
        },
        pal,
    );

    // ---- Top panel: status table (left) + gauge bank (right) ----
    let table_rows: [(&str, String, &str, Color32); 6] = [
        (
            "PV ARRAY",
            fmt_w(sample.pv_w),
            if sample.pv_w > 50.0 { "NOMINAL" } else { "IDLE" },
            pal.text_on_dark,
        ),
        (
            "BATTERY BANK",
            format!("{:.0}% · {:.1} V", sample.soc, sample.batt_v),
            batt_dir,
            pal.text_on_dark,
        ),
        (
            "RX-12K INVERTER",
            "97.2% EFF".to_string(),
            if sample.inv_online { "ONLINE" } else { "OFFLINE" },
            if sample.inv_online {
                pal.text_on_dark
            } else {
                lcars::MARS
            },
        ),
        (
            "HOME LOAD",
            fmt_w(sample.load_w),
            "NOMINAL",
            pal.text_on_dark,
        ),
        (
            "SUB GENERATOR",
            fmt_w(sample.generator_w),
            if gen_running { "RUNNING" } else { "STANDBY" },
            if gen_running {
                pal.text_on_dark
            } else {
                lcars::tone(&lcars::GRAY_TONES, 70)
            },
        ),
        (
            "SOLAR STRINGS",
            if n_str == 0 {
                "—".to_string()
            } else {
                format!("{} / {}", strings_online, n_str)
            },
            if n_str == 0 {
                "NO DATA"
            } else if strings_online == n_str {
                "ONLINE"
            } else {
                "PARTIAL"
            },
            pal.text_on_dark,
        ),
    ];
    for (i, (label, value, state, state_color)) in table_rows.iter().enumerate() {
        status_row(
            &p,
            &m,
            196.0,
            544.0,
            140.0 + i as f32 * 17.0,
            &format!("{:02}", i + 1),
            label,
            value,
            state,
            *state_color,
            pal,
        );
    }
    text(
        &p,
        m.p(745.0, 140.0),
        Align2::LEFT_TOP,
        "OUTPUT",
        m.fs(11.0),
        pal.text_on_dark,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        152.0,
        "SOLAR",
        (sample.pv_w / 17100.0) as f32,
        &fmt_w_short(sample.pv_w),
        lcars::ORANGE,
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        170.0,
        "BATTERY",
        (sample.soc / 100.0) as f32,
        &format!("{:.0}%", sample.soc),
        lcars::LILAC,
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        188.0,
        "LOAD",
        (sample.load_w / 11400.0) as f32,
        &fmt_w_short(sample.load_w),
        lcars::BRICK,
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        206.0,
        "GEN",
        (sample.generator_w / 11400.0) as f32,
        &fmt_w_short(sample.generator_w),
        lcars::SKY,
        pal,
    );
    text(
        &p,
        m.p(880.0, 222.0),
        Align2::RIGHT_TOP,
        "PV NOW",
        m.fs(10.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    text_bold(
        &p,
        m.p(1016.0, 219.0),
        Align2::RIGHT_TOP,
        &fmt_w(sample.pv_w),
        m.fs(26.0),
        pal.text_number,
    );

    // ---- The cut: segmented divider between the halves ----
    let div_colors = [pal.primary, pal.tertiary, pal.secondary, pal.sky, pal.brick];
    let div_labels = ["SPLIT · 01", "24-6610", "NCC-1923", "77-31", "02-654598"];
    for i in 0..5 {
        let x = 196.0 + i as f32 * 165.0;
        let r = m.r(x, 244.0, 160.0, 20.0);
        p.rect_filled(r, 0.0, div_colors[i]);
        text_bold(
            &p,
            Pos2::new(r.max.x - 8.0 * s, r.max.y - 3.0 * s),
            Align2::RIGHT_BOTTOM,
            div_labels[i],
            m.fs(11.0),
            pal.text_on_light,
        );
    }

    // ---- Bottom panel ----
    draw_split_code_column(&p, &m, pal);
    draw_output_chart(&p, &m, sample, pal);

    // ---- Schematic: display sweep (thin open-right frame, bars 12 px,
    // large outer curve r=48) round the power-flow drawing ----
    let mut frame_pts: Vec<Pos2> = vec![m.p(740.0, 269.0), m.p(362.0, 269.0)];
    arc_pts(
        &mut frame_pts,
        m.p(362.0, 317.0),
        48.0 * s,
        3.0 * std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    frame_pts.push(m.p(314.0, 492.0));
    arc_pts(
        &mut frame_pts,
        m.p(362.0, 492.0),
        48.0 * s,
        std::f32::consts::PI,
        std::f32::consts::PI / 2.0,
    );
    frame_pts.push(m.p(362.0, 540.0));
    frame_pts.push(m.p(740.0, 540.0));
    frame_pts.push(m.p(740.0, 528.0));
    frame_pts.push(m.p(362.0, 528.0));
    arc_pts(
        &mut frame_pts,
        m.p(362.0, 492.0),
        36.0 * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    frame_pts.push(m.p(326.0, 317.0));
    arc_pts(
        &mut frame_pts,
        m.p(362.0, 317.0),
        36.0 * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    frame_pts.push(m.p(362.0, 281.0));
    frame_pts.push(m.p(740.0, 281.0));
    path_fill(&p, frame_pts, pal.primary);
    // Inner black panel, same inner boundary as the frame: the frame is
    // one closed ring path, so its fill paints the interior solid — cover
    // it so only the 12 px bars show.
    let mut inner_pts: Vec<Pos2> = vec![m.p(362.0, 281.0), m.p(740.0, 281.0)];
    inner_pts.push(m.p(740.0, 528.0));
    inner_pts.push(m.p(362.0, 528.0));
    arc_pts(
        &mut inner_pts,
        m.p(362.0, 492.0),
        36.0 * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    inner_pts.push(m.p(326.0, 317.0));
    arc_pts(
        &mut inner_pts,
        m.p(362.0, 317.0),
        36.0 * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(&p, inner_pts, lcars::BLACK);
    // Sweep-bar labels: strings label left, title right, both black on
    // the orange bar.
    text_bold(
        &p,
        Pos2::new(m.p(366.0, 0.0).x, m.p(0.0, 281.0).y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        &format!("PV STRING INPUT — {} MPPT", n_str),
        m.fs(10.0),
        pal.text_on_light,
    );
    text_bold(
        &p,
        Pos2::new(m.p(740.0, 0.0).x - 8.0 * s, m.p(0.0, 281.0).y - 2.0 * s),
        Align2::RIGHT_BOTTOM,
        "LIVE POWER FLOW · 01-A",
        m.fs(10.0),
        pal.text_on_light,
    );
    // Leader from the strings label down to the second string pill.
    leader_line_vh(
        &p,
        m.p(441.0, 281.0),
        m.p(460.0, 295.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
        s,
    );

    // ---- Strings row: one capped pill per MPPT, fill level by power ----
    if n_str == 0 {
        text(
            &p,
            m.p(330.0, 295.0),
            Align2::LEFT_TOP,
            "NO PV STRING INPUT DATA",
            m.fs(10.0),
            pal.text_on_dark,
        );
    } else {
        let pitch = 410.0 / n_str as f32;
        let cap_w = pitch - lcars::GAP;
        for (i, (_label, pw_w, _v)) in sample.strings.iter().enumerate() {
            let x = 330.0 + pitch * i as f32;
            let rect = m.r(x, 295.0, cap_w, 22.0);
            path_fill(&p, seg_left_path(rect), Color32::from_rgb(0x2A, 0x3A, 0x4A));
            let frac = (*pw_w / 6000.0).clamp(0.0, 1.0) as f32;
            if frac > 0.005 {
                let fill_rect = m.r(x, 295.0, cap_w * frac, 22.0);
                path_fill(&p, seg_left_path(fill_rect), lcars::ICE);
            }
            let tc = if frac > 0.4 {
                pal.text_on_light
            } else {
                pal.text_on_dark
            };
            text_bold(
                &p,
                Pos2::new(rect.max.x - 4.0 * s, rect.max.y - 3.0 * s),
                Align2::RIGHT_BOTTOM,
                &format!("MPPT {} · {}", i + 1, fmt_w_short(*pw_w)),
                m.fs(9.0),
                tc,
            );
        }
    }
    // Flow bus under the strings, marching left toward the inverter,
    // plus the drop into the inverter pill.
    flow_pipe(
        &p,
        m.p(330.0, 0.0).x,
        m.p(740.0, 0.0).x,
        m.p(0.0, 321.0).y,
        -1.0,
        sample.pv_w,
        17100.0,
        now,
        s,
        lcars::ICE,
    );
    flow_pipe_v(
        &p,
        m.p(0.0, 317.0).y,
        m.p(0.0, 325.0).y,
        m.p(580.0, 0.0).x,
        1.0,
        sample.pv_w,
        17100.0,
        now,
        s,
        lcars::ICE,
    );

    // ---- Battery rack (centre) ----
    let n_packs = sample.packs.len();
    text(
        &p,
        m.p(330.0, 325.0),
        Align2::LEFT_TOP,
        "BATTERY SYSTEM",
        m.fs(12.0),
        pal.primary,
    );
    let rack_label = if n_packs > 0 {
        format!("RX-LFP48100 × {}", n_packs)
    } else {
        "BATTERY BANK".to_string()
    };
    text(
        &p,
        m.p(505.0, 325.0),
        Align2::RIGHT_TOP,
        &rack_label,
        m.fs(10.0),
        pal.text_on_dark,
    );
    let pods: Vec<Pack> = if sample.packs.is_empty() {
        vec![Pack {
            voltage_v: sample.batt_v,
            soc_pct: sample.soc,
            current_a: if sample.batt_w > 50.0 {
                1.0
            } else if sample.batt_w < -50.0 {
                -1.0
            } else {
                0.0
            },
            soh_pct: 100.0,
            online: sample.batt_v > 1.0,
            alarms: sample.fault,
        }]
    } else {
        sample.packs.clone()
    };
    if sample.packs.is_empty() {
        // No per-pack data: one bank-level panel filling the rack.
        let rect = m.r(330.0, 338.0, 175.0, 189.0);
        draw_pack_pod(&p, rect, &pods[0], "BATTERY BANK", now, s, pal);
    } else {
        let labels: Vec<String> = (0..n_packs).map(|i| format!("PACK {:02}", i + 1)).collect();
        let mut py = 338.0;
        for (pod, label) in pods.iter().zip(labels.iter()) {
            let rect = m.r(330.0, py, 175.0, 18.0);
            draw_pack_pod(&p, rect, pod, label, now, s, pal);
            py += 18.0 + 1.0;
        }
    }

    // ---- Inverter column, right of the rack (readings table) ----
    let inv_x = 525.0;
    let inv_w = 95.0;
    let is_rx12k = sample.inv_name.contains("RX-12K");
    let head = m.r(inv_x, 325.0, inv_w, 22.0);
    pill(&p, head, pal.blue);
    text_bold(
        &p,
        Pos2::new(head.max.x - 8.0 * s, head.max.y - 4.0 * s),
        Align2::RIGHT_BOTTOM,
        &short_model(&sample.inv_name),
        m.fs(13.0),
        pal.text_on_light,
    );
    text(
        &p,
        m.p(inv_x, 349.0),
        Align2::LEFT_TOP,
        if is_rx12k { "SPLIT-PHASE HYBRID" } else { "HYBRID INVERTER" },
        m.fs(9.0),
        pal.text_on_dark,
    );
    let mut iy = 361.0;
    if is_rx12k {
        // Manual §2.9 limits — only shown for the RX-12K they describe.
        for (label, value) in [
            ("AC OUTPUT", "11.4 kW"),
            ("PV MAX", "17.1 kWp"),
            ("MPPT", "4 × 16 A"),
            ("BATTERY", "228 A"),
        ] {
            table_row(&p, &m, inv_x, inv_w, iy, label, value, 10.0, pal);
            iy += 12.0;
        }
    }
    iy += 2.0;
    // Live inverter readings.
    for (label, value) in [
        ("PV", fmt_w(sample.pv_w)),
        ("LOAD", format!("{:.0}%", sample.load_pct)),
        (
            "DC BUS",
            format!("{:.0} V", sample.dc_bus_v.unwrap_or(0.0)),
        ),
        (
            "TEMP",
            sample
                .inv_temp_c
                .map(|t| format!("{t:.0} °C"))
                .unwrap_or_else(|| "—".to_string()),
        ),
    ] {
        table_row(&p, &m, inv_x, inv_w, iy, label, &value, 10.0, pal);
        iy += 12.0;
    }
    let mode_short = sample.mode.split(" (").next().unwrap_or(sample.mode.as_str());
    table_row(&p, &m, inv_x, inv_w, iy, "MODE", mode_short, 9.0, pal);
    iy += 12.0;
    // LED indicators (manual §2.8), each driven by live data where the
    // app has it. GRID is gone (stand-alone system) — GEN takes its
    // place; COMMS/CLOUD live in the status row and daemon state.
    let leds: [(&str, Led); 5] = [
        ("SYSTEM", if sample.live { Led::Solid } else { Led::Off }),
        (
            "BATTERY",
            if sample.batt_w > 50.0 {
                Led::BlinkFast
            } else if sample.batt_w < -50.0 {
                Led::Solid
            } else if sample.packs.is_empty() {
                Led::Off
            } else {
                Led::BlinkSlow
            },
        ),
        (
            "GEN",
            if gen_running {
                Led::Solid
            } else {
                Led::Off
            },
        ),
        (
            "PV",
            if sample.fault {
                Led::BlinkFast
            } else if sample.pv_w > 50.0 {
                Led::Solid
            } else {
                Led::Off
            },
        ),
        (
            "BACKUP",
            if sample.load_pct > 100.0 {
                Led::BlinkFast
            } else if sample.load_w > 50.0 {
                Led::Solid
            } else {
                Led::Off
            },
        ),
    ];
    for (label, state) in leds {
        led_dot(
            &p,
            m.p(inv_x + 6.0, iy + 5.0),
            4.0 * s,
            lcars::GREEN,
            state,
            now,
        );
        text(
            &p,
            m.p(inv_x + 16.0, iy),
            Align2::LEFT_TOP,
            label,
            m.fs(9.0),
            pal.text_on_dark,
        );
        iy += 10.0;
    }

    // Flow conduit: inverter -> battery rack (charging flows left into
    // the rack; discharging flows right, back out toward the loads).
    // Flow colours are data, pinned to the normal palette (they do not
    // shift in an alert).
    let batt_dir_flow = if sample.batt_w > 50.0 { -1.0 } else { 1.0 };
    flow_pipe(
        &p,
        m.p(505.0, 0.0).x,
        m.p(525.0, 0.0).x,
        m.p(0.0, 440.0).y,
        batt_dir_flow,
        sample.batt_w.abs(),
        10_000.0,
        now,
        s,
        lcars::LILAC,
    );

    // ---- Sub generator node (right of the inverter) ----
    let gen_rect = m.r(645.0, 325.0, 95.0, 50.0);
    p.rect_filled(gen_rect, 0.0, lcars::DARK);
    text(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.min.y + 4.0 * s),
        Align2::LEFT_TOP,
        "SUB GENERATOR",
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.min.y + 13.0 * s),
        Align2::LEFT_TOP,
        &fmt_w(sample.generator_w),
        m.fs(18.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(gen_rect.min.x + 6.0 * s, gen_rect.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        if gen_running {
            "RUNNING"
        } else {
            "STANDBY · AGS ARMED"
        },
        m.fs(9.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    // Flow: generator -> inverter (dim and still while on standby).
    flow_pipe(
        &p,
        m.p(620.0, 0.0).x,
        m.p(645.0, 0.0).x,
        m.p(0.0, 350.0).y,
        -1.0,
        sample.generator_w,
        11400.0,
        now,
        s,
        lcars::SKY,
    );

    // ---- Vertical gauge pair (demo's picard-gauge-column): bank SOC
    // and PV level, filling the void between generator and load ----
    let gauges = [
        ("SOC", (sample.soc / 100.0) as f32, lcars::LILAC, format!("{:.0}%", sample.soc)),
        ("PV", (sample.pv_w / 17100.0) as f32, lcars::ORANGE, fmt_w_short(sample.pv_w)),
    ];
    for (i, (name, frac, color, value)) in gauges.iter().enumerate() {
        let gx = 645.0 + i as f32 * 50.0;
        let shell = m.r(gx, 392.0, 45.0, 70.0);
        p.rect_filled(shell, 0.0, Color32::from_rgb(0x2A, 0x3A, 0x4A));
        let f = frac.clamp(0.0, 1.0);
        if f > 0.005 {
            let fill_h = shell.height() * f;
            let fill = Rect::from_min_size(
                Pos2::new(shell.min.x, shell.max.y - fill_h),
                Vec2::new(shell.width(), fill_h),
            );
            p.rect_filled(fill, 0.0, *color);
        }
        text_bold(
            &p,
            Pos2::new(shell.center().x, shell.min.y - 2.0 * s),
            Align2::CENTER_BOTTOM,
            value,
            m.fs(10.0),
            pal.text_number,
        );
        text(
            &p,
            Pos2::new(shell.center().x, shell.max.y + 2.0 * s),
            Align2::CENTER_TOP,
            name,
            m.fs(9.0),
            pal.text_on_dark,
        );
    }

    // ---- Home load node ----
    let load_rect = m.r(645.0, 474.0, 95.0, 50.0);
    p.rect_filled(load_rect, 0.0, lcars::DARK);
    text(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.min.y + 4.0 * s),
        Align2::LEFT_TOP,
        "HOME LOAD",
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.min.y + 13.0 * s),
        Align2::LEFT_TOP,
        &fmt_w(sample.load_w),
        m.fs(18.0),
        pal.text_number,
    );
    text(
        &p,
        Pos2::new(load_rect.min.x + 6.0 * s, load_rect.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        &format!("{:.0}% OF 11.4 kW", sample.load_pct),
        m.fs(9.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    // Flow: inverter -> home load.
    flow_pipe(
        &p,
        m.p(620.0, 0.0).x,
        m.p(645.0, 0.0).x,
        m.p(0.0, 499.0).y,
        1.0,
        sample.load_w,
        11400.0,
        now,
        s,
        lcars::BRICK,
    );
    // Leader from the AC OUTPUT label below up into the load node.
    text(
        &p,
        m.p(740.0, 530.0),
        Align2::RIGHT_BOTTOM,
        "AC OUTPUT · 120/240 V",
        m.fs(9.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
    );
    leader_line_hv(
        &p,
        m.p(648.0, 525.0),
        m.p(700.0, 524.0),
        lcars::tone(&lcars::GRAY_TONES, 70),
        s,
    );

    // ---- Subsystems (right column, bottom) ----
    text(
        &p,
        m.p(745.0, 380.0),
        Align2::LEFT_TOP,
        "SUBSYSTEMS",
        m.fs(13.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(1016.0, 380.0),
        Align2::RIGHT_TOP,
        if sample.fault { "FAULT" } else { "ALL NOMINAL" },
        m.fs(11.0),
        if sample.fault { lcars::MARS } else { pal.sky },
    );
    let subs: [(&str, Color32, &str, String, &str, Color32); 4] = [
        (
            "A",
            pal.primary,
            "PV ARRAY",
            format!("Strings 1–{} · {}", n_str, fmt_w(sample.pv_w)),
            "ONLINE",
            pal.text_on_dark,
        ),
        (
            "B",
            pal.tertiary,
            "STORAGE",
            format!(
                "{:.1} kWh available",
                sample.batt_remaining_kwh.unwrap_or(0.0)
            ),
            batt_dir,
            pal.text_on_dark,
        ),
        (
            "C",
            pal.sky,
            "SUB GENERATOR",
            "Auto-start armed".to_string(),
            if gen_running { "RUNNING" } else { "STANDBY" },
            if gen_running {
                pal.text_on_dark
            } else {
                lcars::tone(&lcars::GRAY_TONES, 70)
            },
        ),
        (
            "D",
            pal.brick,
            "RX-12K INVERTER",
            "11.4 kW max".to_string(),
            if sample.inv_online { "ONLINE" } else { "OFFLINE" },
            if sample.inv_online {
                pal.text_on_dark
            } else {
                lcars::MARS
            },
        ),
    ];
    for (i, (badge, badge_color, name, detail, state, state_color)) in subs.iter().enumerate() {
        subsystem_row(
            &p,
            &m,
            745.0,
            271.0,
            398.0 + i as f32 * 35.0,
            badge,
            *badge_color,
            name,
            detail,
            state,
            *state_color,
            pal,
        );
    }

    nav
}
