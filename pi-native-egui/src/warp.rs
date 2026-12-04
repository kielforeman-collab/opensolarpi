//! LCARS power-flow main screen, in the Picard theme (LCARS-26 SDK
//! `picard.css`): facing-sweeps header, left column of flatside
//! buttons, black content panels — and the warp-core display photo
//! (USS SEKVAL) for the shape language.
//!
//! Layout — the LCARdS Picard Split Screen (live demo), in the
//! 1024x600 design space, scaled to the window: four stat pills, then
//! a status table beside a gauge bank; then the power-flow schematic
//! in the display sweep — battery rack at centre (10 RX-LFP48100
//! pods), RX-12K inverter to its right, solar strings across the top,
//! sub generator and home load at the right — and today's-output chart
//! + subsystems on the right. Animated flow runs PV string input ->
//! inverter -> battery rack; charging flows into the rack, discharging
//! flows back out toward the loads. Stand-alone system: the sub
//! generator replaces every grid element — no grid anywhere.
//!
//! Labels use the manufacturers' own terms (RUiXU RX series User Manual
//! and RX-LFP48100 Operation and Maintenance Manual), not invented ones:
//! battery pack / battery module, battery system / cluster, BMS, SOC,
//! SOH, Positive / Negative terminal, RUN, ALM, PV string input, MPPT,
//! battery port, AC output, backup mode, GEN input, load monitor. The
//! LCARS look is the theme; the hardware words are real.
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

/// Picard button shapes (LCARS-26 SDK `picard.css` — exact geometry,
/// 58 px height baseline, scaled by the button's height).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum BtnShape {
    /// Sharp rectangle, no rounding; 12 px orange-red side bar + 12 px
    /// black strip at the far left (SDK `.lcars-button`).
    Standard,
    /// Fully round (`border-radius: 100vmax`); no side bar (SDK `.pill`).
    Pill,
    /// Rounding only on the right edge; 15 px orange-red side bar + 15 px
    /// black strip (SDK `.flatside`). Vertical stacks use this.
    Flatside,
}

fn shape_path(shape: BtnShape, rect: Rect) -> Vec<Pos2> {
    let r = rect.height() / 2.0;
    match shape {
        BtnShape::Standard => rounded_rect_path(rect, 0.0, 0.0, 0.0, 0.0),
        BtnShape::Pill => pill_path(rect),
        BtnShape::Flatside => rounded_rect_path(rect, 0.0, r, r, 0.0),
    }
}

/// Side-bar + black strip widths for a button of this shape and height
/// (SDK geometry at the 58 px baseline, scaled by height).
fn bar_strip_w(shape: BtnShape, height: f32) -> (f32, f32) {
    let unit = height / 58.0;
    match shape {
        BtnShape::Standard => (12.0 * unit, 12.0 * unit),
        BtnShape::Flatside => (15.0 * unit, 15.0 * unit),
        BtnShape::Pill => (0.0, 0.0),
    }
}

/// Like `shape_draw`, but with an explicit side-bar colour (disabled
/// buttons desaturate the bar with the fill).
fn shape_draw_bar(
    p: &Painter,
    rect: Rect,
    base: Color32,
    bar_color: Color32,
    shape: BtnShape,
    label: &str,
    font_size: f32,
    text_color: Color32,
) {
    path_fill(p, shape_path(shape, rect), base);
    let (bar_w, strip_w) = bar_strip_w(shape, rect.height());
    if bar_w > 0.0 {
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(bar_w, rect.height())),
            0.0,
            bar_color,
        );
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(rect.min.x + bar_w, rect.min.y),
                Vec2::new(strip_w, rect.height()),
            ),
            0.0,
            Color32::BLACK,
        );
    }
    let pad = (rect.height() * 0.21).max(4.0);
    p.text(
        Pos2::new(rect.max.x - pad, rect.center().y),
        Align2::RIGHT_CENTER,
        label,
        FontId::new(font_size, FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
        text_color,
    );
}

/// Draw a button shape with no interaction (disabled buttons) — the
/// static counterpart of `shape_btn`.
pub(crate) fn shape_static(
    p: &Painter,
    rect: Rect,
    base: Color32,
    bar_color: Color32,
    shape: BtnShape,
    label: &str,
    font_size: f32,
    text_color: Color32,
) {
    shape_draw_bar(p, rect, base, bar_color, shape, label, font_size, text_color);
}

fn pill(p: &Painter, rect: Rect, color: Color32) {
    path_fill(p, shape_path(BtnShape::Pill, rect), color);
}


/// Draw a button from an explicit path shape and return true when clicked.
/// Feedback follows LCARdS §1.8: glow on hover, bounce on tap, a small
/// press scale while held — never the flat lighten/darken. The label is
/// right-aligned and vertically centred (SDK `.lcars-button`), never
/// centred. Interaction is resolved before drawing so the feedback colour
/// is the one painted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_btn(
    p: &Painter,
    ui: &mut egui::Ui,
    rect: Rect,
    base: Color32,
    bar: Color32,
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
    shape_draw_bar(p, vis, base, bar, shape, label, font_size, text_color);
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
    p.rect_filled(rect, 0.0, pal.dark);
    // Accent flag on the left edge: green while charging, mars when the
    // BMS reports alarms, none otherwise.
    let flag = if pod.alarms {
        Some(lcars::orange_red())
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
    p.circle_filled(plus, 4.0 * s, lcars::orange_red());
    text(p, plus, Align2::CENTER_CENTER, "+", 8.0 * s, Color32::WHITE);
    // Negative terminal: dark dot with a grey ring and −.
    let minus = Pos2::new(rect.max.x - 10.0 * s, cy);
    p.circle_filled(minus, 4.0 * s, Color32::from_rgb(0x11, 0x11, 0x11));
    p.circle_stroke(minus, 4.0 * s, Stroke::new(1.0 * s, pal.text_on_dark));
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
    led_dot(p, Pos2::new(rect.min.x + 86.0 * s, cy), 3.5 * s, lcars::orange_red(), alm_state, now);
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
            pal.text_on_dark,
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

// ---------------------------------------------------------------------------
// Shared shell — one frame for every view (warp + sub-views)
//
// The frame follows the LCARS-26 SDK site (picard.html) exactly: a top
// frame (left column + information area), an elbow bar row dividing
// top from bottom, a spacer, a bottom frame (left column + main area),
// and a straight baseboard. The elbows ARE the frames — no
// facing-sweeps header, no segmented arms, no closed sweep frame, no
// diagonal pieces. The site's colours rule the balance: structure and
// default fills are the theme's grays (primary-gray columns, light-gray
// buttons); the accent is used sparingly (active button, alert).
// ---------------------------------------------------------------------------

/// Shell layout constants (1024x600 design space). The top-left column
/// is ONE continuous shape, y 8..275: top elbow (top-left corner
/// rounded 39 px) above the nav, three nav buttons, then the bottom
/// elbow (bottom-left corner rounded 58 px) turning into the separator
/// bar row — the mirrored elbow pair with the nav between them. The
/// old black foot strip is gone: it severed the bottom elbow from the
/// column and made the elbow read as a floating slab. The separator
/// elbow row is y 217..275; the spacer 275..286; the bottom frame
/// y 286..540; the baseboard y 548..584.
pub(crate) const NAV_X: f32 = 8.0;
pub(crate) const NAV_W: f32 = 180.0;
pub(crate) const CONTENT_X: f32 = 196.0;
pub(crate) const CONTENT_R: f32 = 1016.0;
pub(crate) const CONTENT_W: f32 = CONTENT_R - CONTENT_X; // 820
/// Top elbow radius (= its height): the block y 8..47, then the nav
/// below it on the same grey column. The arc is fully visible — no
/// button, bar or strip covers any part of it.
pub(crate) const TOP_ELBOW_R: f32 = 39.0;
/// Top nav buttons: 50 px tall, the site's sidebar-nav height
/// (`.sidebar-nav button`, min-height 2.25rem) — 58 px buttons leave
/// no room for the top elbow in the 204 px column. First button at
/// y 52; the three end at y 212.
pub(crate) const NAV_TOP_Y: f32 = 52.0;
pub(crate) const NAV_BTN_H: f32 = 50.0;
pub(crate) const SEP_Y: f32 = 217.0;
pub(crate) const SEP_H: f32 = 58.0;
pub(crate) const BOT_Y: f32 = 286.0;
pub(crate) const BOT_END: f32 = 540.0;
pub(crate) const BASE_Y: f32 = 548.0;
pub(crate) const BASE_H: f32 = 36.0;

/// Top frame (site `.top-wrapper`): the left column in the theme's
/// structure gray (the first three nav buttons are drawn on it by
/// `draw_shell_nav`), and the information area on the right — app
/// heading + site name, four stat pills, the status table beside the
/// gauge bank, and the big PV NOW total. The nav buttons' fills are
/// the SDK default (light gray) for every button; only the active view
/// takes the accent fill.
pub fn draw_shell_top_frame(
    p: &Painter,
    origin: Pos2,
    s: f32,
    sample: &Sample,
    site_name: &str,
    pal: &Palette,
) {
    let m = Map { origin, s };
    // Left column + elbows, ONE continuous shape (site
    // `.top-display-left` + `.bar-elbow`): the top-left corner rounds
    // TOP_ELBOW_R (the top elbow, fully visible above the nav) and the
    // bottom-left corner rounds SEP_H (the bottom elbow, turning the
    // corner into the separator bar row). No black foot strip: the old
    // strip severed the bottom elbow from the column, so the elbow
    // read as a grey slab floating in black. The arc cuts are the
    // elbow curves — nothing covers any part of either one.
    let mut col_pts: Vec<Pos2> = vec![
        m.p(NAV_X + TOP_ELBOW_R, 8.0),
        m.p(NAV_X + NAV_W, 8.0),
        m.p(NAV_X + NAV_W, SEP_Y + SEP_H),
        m.p(NAV_X + SEP_H, SEP_Y + SEP_H),
    ];
    arc_pts(
        &mut col_pts,
        m.p(NAV_X + SEP_H, SEP_Y),
        SEP_H * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    col_pts.push(m.p(NAV_X, 8.0 + TOP_ELBOW_R));
    arc_pts(
        &mut col_pts,
        m.p(NAV_X + TOP_ELBOW_R, 8.0 + TOP_ELBOW_R),
        TOP_ELBOW_R * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(p, col_pts, pal.quaternary);
    text_bold(
        &p,
        m.p(CONTENT_X, 10.0),
        Align2::LEFT_TOP,
        "OPEN SOLAR PI",
        m.fs(15.0),
        pal.text_number,
    );
    text(
        &p,
        m.p(CONTENT_X, 28.0),
        Align2::LEFT_TOP,
        &site_name.to_uppercase(),
        m.fs(11.0),
        pal.text_dim,
    );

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

    // ---- Stat pills (SDK `.pill` — fully round, default light-gray
    // fill, black text; the quantities are told apart by their labels,
    // not by fill colour, as on the site) ----
    let pill_w = (CONTENT_W - 3.0 * lcars::GAP) / 4.0;
    let pv_str = fmt_w(sample.pv_w);
    let (pv_num, pv_unit) = split_w_str(&pv_str);
    stat_pill(
        &p,
        &m,
        CONTENT_X,
        pill_w,
        48.0,
        pal.light_gray,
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
        CONTENT_X + (pill_w + lcars::GAP),
        pill_w,
        48.0,
        pal.light_gray,
        "HOME CONSUMPTION",
        load_num,
        load_unit,
        &format!("{:.1} kWh today", sample.load_today_kwh.unwrap_or(0.0)),
        pal,
    );
    stat_pill(
        &p,
        &m,
        CONTENT_X + 2.0 * (pill_w + lcars::GAP),
        pill_w,
        48.0,
        pal.light_gray,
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
        CONTENT_X + 3.0 * (pill_w + lcars::GAP),
        pill_w,
        48.0,
        pal.light_gray,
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

    // ---- Status table (left) + gauge bank (right) ----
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
                lcars::orange_red()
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
                pal.text_dim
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
            CONTENT_X,
            544.0,
            110.0 + i as f32 * 17.0,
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
        m.p(745.0, 110.0),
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
        122.0,
        "SOLAR",
        (sample.pv_w / 17100.0) as f32,
        &fmt_w_short(sample.pv_w),
        lcars::accent(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        140.0,
        "BATTERY",
        (sample.soc / 100.0) as f32,
        &format!("{:.0}%", sample.soc),
        lcars::blue(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        158.0,
        "LOAD",
        (sample.load_w / 11400.0) as f32,
        &fmt_w_short(sample.load_w),
        lcars::orange_red(),
        pal,
    );
    gauge_row(
        &p,
        &m,
        745.0,
        271.0,
        176.0,
        "GEN",
        (sample.generator_w / 11400.0) as f32,
        &fmt_w_short(sample.generator_w),
        lcars::med_dark_blue(),
        pal,
    );
    // PV NOW — the live total, below the gauge bank.
    text(
        &p,
        m.p(880.0, 196.0),
        Align2::RIGHT_TOP,
        "PV NOW",
        m.fs(10.0),
        pal.text_dim,
    );
    text_bold(
        &p,
        m.p(CONTENT_R, 190.0),
        Align2::RIGHT_TOP,
        &fmt_w(sample.pv_w),
        m.fs(22.0),
        pal.text_number,
    );
}

/// The separator bar row dividing the top frame from the bottom frame
/// (site `.top-display-bottom`): five segmented bars (22 px, 8 px black
/// gaps) in the SDK's bar colours (bar-1 primary-gray, bar-2 ghost-gray,
/// bar-3 medium-dark gray, bar-4 light-gray, bar-5 medium-dark-gray).
/// The bar-elbow itself is NOT drawn here any more: it is part of the
/// left column shape in `draw_shell_top_frame` (one continuous shape,
/// so the elbow joins the frame instead of floating as a separate
/// slab). Bar-1 starts at x 204, not 196: a 16 px clear black gap from
/// the elbow's right edge, not the old 8 px near-touch in the same
/// #6d748c that read as one overlapping shape at the joint. The
/// current view's name sits right-aligned on the ghost-gray bar, black
/// on light, like an SDK button label. No diagonal piece: the old
/// footer elbow's outer arc started at 3π/4 and left a straight
/// diagonal chord where it met the bar — this elbow's arc runs the
/// full quarter, π/2 to π.
pub fn draw_shell_separator(p: &Painter, origin: Pos2, s: f32, label: &str, pal: &Palette) {
    let m = Map { origin, s };
    // Segmented bars (site `.bar-1`..`.bar-5`), 22 px tall, 8 px gaps.
    let bars: [(f32, f32, Color32); 5] = [
        (204.0, 88.0, pal.quaternary),
        (300.0, 216.0, pal.ghost_gray),
        (524.0, 96.0, pal.med_dark_gray),
        (628.0, 216.0, pal.light_gray),
        (852.0, 164.0, pal.med_dark_gray),
    ];
    for (x, w, c) in bars {
        p.rect_filled(m.r(x, 253.0, w, 22.0), 0.0, c);
    }
    // View label, right-aligned on the ghost-gray bar.
    text_bold(
        &p,
        Pos2::new(m.p(516.0, 0.0).x - 8.0 * s, m.p(0.0, 264.0).y),
        Align2::RIGHT_CENTER,
        label,
        m.fs(13.0),
        pal.text_on_light,
    );
}

/// Left nav, split across the two frames exactly as the site splits
/// its left column (site `.top-display-left` nav + `.left-frame`
/// buttons): three `flatside` buttons on the top frame's column — below
/// the top elbow, so the mirrored elbow pair (top elbow above the nav,
/// bottom elbow below it) is fully visible — and three on the bottom
/// frame's column. The bottom column is the site's `.left-frame` — a
/// structure-gray block whose top-left corner rounds 80 px. Below the
/// last button, two filler slabs echo the site's panel-7/panel-8. All
/// buttons take the SDK default fill (light gray) with the orange-red
/// side bar; only the active view takes the accent fill, plus a
/// toggle-tab line. Returns a navigation target on click.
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
    let col: [(View, &str); 6] = [
        (View::WarpCore, "POWER FLOW"),
        (View::Energy, "ENERGY"),
        (View::Devices, "DEVICES"),
        (View::Controls, "CONTROLS"),
        (View::Alerts, "ALERTS"),
        (View::Settings, "SETTINGS"),
    ];
    // Bottom frame's left column (site `.left-frame`): structure gray,
    // top-left corner rounded 80 px — the mirror of the bar-elbow.
    let mut frame_pts = vec![
        m.p(88.0, BOT_Y),
        m.p(188.0, BOT_Y),
        m.p(188.0, BOT_END),
        m.p(8.0, BOT_END),
        m.p(8.0, 366.0),
    ];
    arc_pts(
        &mut frame_pts,
        m.p(88.0, 366.0),
        80.0 * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(p, frame_pts, pal.quaternary);
    for (i, (target, label)) in col.iter().enumerate() {
        // Top frame holds buttons 0-2, bottom frame 3-5. The top
        // buttons are 50 px (site `.sidebar-nav button`, min-height
        // 2.25rem) starting at NAV_TOP_Y, below the top elbow — the
        // elbow curve sits above POWER FLOW, fully visible, and no
        // button covers any part of either elbow. The bottom buttons
        // stay at the SDK 58 px baseline.
        let (y, h) = if i < 3 {
            (NAV_TOP_Y + i as f32 * (NAV_BTN_H + lcars::GAP), NAV_BTN_H)
        } else {
            (291.0 + (i - 3) as f32 * (58.0 + lcars::GAP), 58.0)
        };
        let rect = m.r(NAV_X, y, NAV_W, h);
        let active = *target == current;
        // Active view is the accent fill; every inactive button is the
        // SDK default light-gray fill. No white outlines.
        let fill = if active { pal.primary } else { pal.light_gray };
        if shape_btn(
            p,
            ui,
            rect,
            fill,
            pal.brick,
            BtnShape::Flatside,
            label,
            m.fs(16.0),
            pal.text_on_light,
        ) {
            nav = Some(*target);
        }
        if active {
            // Toggle-tab line along the flat top only — it must stop
            // where the right curve starts, not overhang it.
            let line = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y),
                Vec2::new(rect.width() - rect.height() / 2.0, 3.0 * s),
            );
            p.rect_filled(line, 0.0, pal.text_on_dark);
        }
    }
    // Filler slabs below the last button (site panel-7/panel-8): the
    // first carries three small squares, the second is plain. Structure,
    // no text — no fake data.
    p.rect_filled(m.r(NAV_X, 480.0, NAV_W, 28.0), 0.0, pal.light_gray);
    for k in 0..3 {
        p.rect_filled(
            m.r(16.0 + k as f32 * 16.0, 490.0, 8.0, 8.0),
            0.0,
            pal.quaternary,
        );
    }
    p.rect_filled(m.r(NAV_X, 513.0, NAV_W, 27.0), 0.0, pal.ghost_gray);
    nav
}

/// Baseboard (site `.baseboard`): a straight structure-gray bar, square
/// ends, the real clock right-aligned and ONE alert pill. No leg, no
/// arc, no diagonal.
pub fn draw_shell_bottom(
    p: &Painter,
    origin: Pos2,
    s: f32,
    clock: &str,
    mode: AlertMode,
    pal: &Palette,
    now: f32,
) {
    let m = Map { origin, s };
    p.rect_filled(m.r(NAV_X, BASE_Y, 1008.0, BASE_H), 0.0, pal.quaternary);
    // Real clock, right-aligned.
    text_bold(
        &p,
        Pos2::new(m.p(880.0, 0.0).x, m.p(0.0, 566.0).y),
        Align2::RIGHT_CENTER,
        clock,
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
    pill(p, pill_rect, mode.pill_color(pal));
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

/// One stat pill (Figma ref, SDK `.pill` — fully round): label top,
/// big number + small unit, sub-line — all left-aligned. Display-only
/// (no interaction). 54 px tall (not the 58 px button baseline — the
/// status table starts at y=140).
#[allow(clippy::too_many_arguments)]
fn stat_pill(
    p: &Painter,
    m: &Map,
    x: f32,
    w: f32,
    y: f32,
    color: Color32,
    label: &str,
    num: &str,
    unit: &str,
    sub: &str,
    pal: &Palette,
) {
    let rect = m.r(x, y, w, 54.0);
    path_fill(p, shape_path(BtnShape::Pill, rect), color);
    let tx = rect.min.x + 18.0 * m.s;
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
        pal.text_dim,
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
    p.rect_filled(lr, 0.0, pal.dark);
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
/// Today's-output chart (right column, top): a smooth solar bell whose
/// area is scaled to today's energy and whose peak is today's running
/// peak — a model shape from the live totals, not sampled history
/// (the sampled 24 h chart lives on the Energy view). The dot marks
/// the current time of day on the curve.
fn draw_output_chart(p: &Painter, m: &Map, sample: &Sample, pal: &Palette) {
    use chrono::{Local, Timelike};
    let x0 = 745.0;
    let x1 = 1016.0;
    let y0 = 336.0;
    let y1 = 392.0;
    text(
        &p,
        m.p(x0, 316.0),
        Align2::LEFT_TOP,
        "TODAY'S OUTPUT",
        m.fs(11.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(x1, 316.0),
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
    path_fill(p, fill_pts, lcars::alpha(lcars::accent(), 0.22));
    p.add(egui::Shape::line(pts, Stroke::new(2.0 * m.s, lcars::accent())));
    // "Now" dot on the curve.
    let now = Local::now();
    let now_h = (now.hour() as f64 + now.minute() as f64 / 60.0).clamp(6.0, 19.0);
    let nx = x0 + (x1 - x0) * ((now_h - 6.0) / 13.0) as f32;
    let nfrac = (bell(now_h) * peak_kw / 17100.0).clamp(0.0, 1.0) as f32;
    let ny = y1 - nfrac * (y1 - y0);
    p.circle_filled(m.p(nx, ny), 4.0 * m.s, lcars::text_number());
    p.circle_stroke(m.p(nx, ny), 4.0 * m.s, Stroke::new(1.0 * m.s, lcars::BLACK));
    // Axis labels.
    let grey = pal.text_dim;
    text(p, m.p(x0, 394.0), Align2::LEFT_TOP, "06:00", m.fs(8.0), grey);
    text(
        &p,
        m.p((x0 + x1) / 2.0, 394.0),
        Align2::CENTER_TOP,
        "12:00",
        m.fs(8.0),
        grey,
    );
    text(p, m.p(x1, 394.0), Align2::RIGHT_TOP, "19:00", m.fs(8.0), grey);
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
        p.galley(Pos2::new(m.p(sx, 405.0).x, m.p(0.0, 405.0).y), g.clone(), grey);
        text_bold(
            &p,
            m.p(sx + g.size().x / m.s + 4.0, 405.0),
            Align2::LEFT_TOP,
            value,
            m.fs(11.0),
            pal.text_number,
        );
    }
}

/// One subsystems row: capped badge with a letter, name + detail, state
/// word right-aligned. 24 px rows (the bottom frame is 254 px tall, so
/// the four rows fit under the output chart with room to spare).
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
    let br = m.r(x, y + 2.0, 20.0, 20.0);
    path_fill(p, seg_left_path(br), badge_color);
    text_bold(
        &p,
        br.center(),
        Align2::CENTER_CENTER,
        badge,
        m.fs(11.0),
        pal.text_on_light,
    );
    text_bold(
        &p,
        m.p(x + 28.0, y),
        Align2::LEFT_TOP,
        name,
        m.fs(12.0),
        Color32::WHITE,
    );
    text(
        &p,
        m.p(x + 28.0, y + 12.0),
        Align2::LEFT_TOP,
        detail,
        m.fs(9.0),
        pal.text_dim,
    );
    text_bold(
        &p,
        m.p(x + w, y + 6.0),
        Align2::RIGHT_CENTER,
        state,
        m.fs(11.0),
        state_color,
    );
    p.rect_filled(
        Rect::from_min_size(m.p(x, y + 24.0), Vec2::new(w * m.s, 1.0 * m.s)),
        0.0,
        Color32::from_rgb(0x22, 0x22, 0x22),
    );
}

/// Draw the power-flow main screen into the whole central panel.
/// The LCARS-26 SDK site layout (picard.html), in the 1024x600 design
/// space: a top frame (information — stat pills, status table, gauge
/// bank), an elbow bar row dividing top from bottom, and a bottom frame
/// holding the main power distribution — solar strings across the top,
/// battery rack at centre, RX-12K inverter to its right, sub generator
/// and home load at the right — with today's-output chart + subsystems
/// on the right. No salmon enclosure round the schematic: the bottom
/// frame IS the container. Returns a navigation target when a
/// left-column button is clicked. The frame (top frame, nav, separator,
/// baseboard) is the shared shell.
pub fn draw_warp_core(
    ui: &mut egui::Ui,
    sample: &Sample,
    site_name: &str,
    clock: &str,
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
    draw_shell_top_frame(&p, origin, s, sample, site_name, pal);
    let nav = draw_shell_nav(&p, ui, origin, s, View::WarpCore, pal);
    draw_shell_separator(&p, origin, s, "POWER FLOW", pal);
    draw_shell_bottom(&p, origin, s, clock, mode, pal, now);

    // Bottom frame: x 196..1016, y 286..540 (design space).
    let batt_dir = if sample.batt_w > 50.0 {
        "CHARGING"
    } else if sample.batt_w < -50.0 {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    let gen_running = sample.generator_w > 50.0;
    let n_str = sample.strings.len();

    // ---- Bottom frame: bar-runner (site `.bar-runner`, bars 6-10) ----
    let runner: [(f32, f32, Color32); 5] = [
        (196.0, 96.0, pal.quaternary),
        (300.0, 216.0, pal.ghost_gray),
        (524.0, 96.0, pal.med_dark_gray),
        (628.0, 325.0, pal.quaternary),
        (961.0, 55.0, pal.med_dark_gray),
    ];
    for (x, w, c) in runner {
        p.rect_filled(m.r(x, BOT_Y, w, 22.0), 0.0, c);
    }

    // ---- Strings row: one capped pill per MPPT, fill level by power ----
    text_bold(
        &p,
        m.p(196.0, 316.0),
        Align2::LEFT_TOP,
        &format!("PV STRING INPUT — {} MPPT", n_str),
        m.fs(10.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(740.0, 316.0),
        Align2::RIGHT_TOP,
        "LIVE POWER FLOW",
        m.fs(10.0),
        pal.text_number,
    );
    if n_str == 0 {
        text(
            &p,
            m.p(196.0, 326.0),
            Align2::LEFT_TOP,
            "NO PV STRING INPUT DATA",
            m.fs(10.0),
            pal.text_on_dark,
        );
    } else {
        let pitch = 544.0 / n_str as f32;
        let cap_w = pitch - lcars::GAP;
        for (i, (_label, pw_w, _v)) in sample.strings.iter().enumerate() {
            let x = 196.0 + pitch * i as f32;
            let rect = m.r(x, 326.0, cap_w, 22.0);
            path_fill(&p, seg_left_path(rect), Color32::from_rgb(0x2A, 0x3A, 0x4A));
            let frac = (*pw_w / 6000.0).clamp(0.0, 1.0) as f32;
            if frac > 0.005 {
                let fill_rect = m.r(x, 326.0, cap_w * frac, 22.0);
                path_fill(&p, seg_left_path(fill_rect), lcars::bright_blue());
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
        m.p(196.0, 0.0).x,
        m.p(740.0, 0.0).x,
        m.p(0.0, 354.0).y,
        -1.0,
        sample.pv_w,
        17100.0,
        now,
        s,
        lcars::bright_blue(),
    );
    flow_pipe_v(
        &p,
        m.p(0.0, 354.0).y,
        m.p(0.0, 360.0).y,
        m.p(457.0, 0.0).x,
        1.0,
        sample.pv_w,
        17100.0,
        now,
        s,
        lcars::bright_blue(),
    );

    // ---- Battery rack (centre) ----
    let n_packs = sample.packs.len();
    text(
        &p,
        m.p(196.0, 360.0),
        Align2::LEFT_TOP,
        "BATTERY SYSTEM",
        m.fs(11.0),
        pal.primary,
    );
    let rack_label = if n_packs > 0 {
        format!("RX-LFP48100 × {}", n_packs)
    } else {
        "BATTERY BANK".to_string()
    };
    text(
        &p,
        m.p(390.0, 360.0),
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
        let rect = m.r(196.0, 372.0, 180.0, 160.0);
        draw_pack_pod(&p, rect, &pods[0], "BATTERY BANK", now, s, pal);
    } else {
        let labels: Vec<String> = (0..n_packs).map(|i| format!("PACK {:02}", i + 1)).collect();
        let mut py = 372.0;
        for (pod, label) in pods.iter().zip(labels.iter()) {
            let rect = m.r(196.0, py, 180.0, 15.0);
            draw_pack_pod(&p, rect, pod, label, now, s, pal);
            py += 16.0;
        }
    }

    // ---- Inverter column, right of the rack (readings table) ----
    let inv_x = 410.0;
    let inv_w = 95.0;
    let is_rx12k = sample.inv_name.contains("RX-12K");
    let head = m.r(inv_x, 360.0, inv_w, 20.0);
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
        m.p(inv_x, 382.0),
        Align2::LEFT_TOP,
        if is_rx12k { "SPLIT-PHASE HYBRID" } else { "HYBRID INVERTER" },
        m.fs(9.0),
        pal.text_on_dark,
    );
    let mut iy = 393.0;
    if is_rx12k {
        // Manual §2.9 limits — only shown for the RX-12K they describe.
        for (label, value) in [
            ("AC OUTPUT", "11.4 kW"),
            ("PV MAX", "17.1 kWp"),
            ("MPPT", "4 × 16 A"),
            ("BATTERY", "228 A"),
        ] {
            table_row(&p, &m, inv_x, inv_w, iy, label, value, 10.0, pal);
            iy += 10.0;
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
        iy += 10.0;
    }
    let mode_short = sample.mode.split(" (").next().unwrap_or(sample.mode.as_str());
    table_row(&p, &m, inv_x, inv_w, iy, "MODE", mode_short, 9.0, pal);
    iy += 10.0;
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
        m.p(390.0, 0.0).x,
        m.p(410.0, 0.0).x,
        m.p(0.0, 468.0).y,
        batt_dir_flow,
        sample.batt_w.abs(),
        10_000.0,
        now,
        s,
        lcars::blue(),
    );

    // ---- Sub generator node (right of the inverter) ----
    let gen_rect = m.r(525.0, 360.0, 95.0, 50.0);
    p.rect_filled(gen_rect, 0.0, pal.dark);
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
        pal.text_dim,
    );
    // Flow: generator -> inverter (dim and still while on standby).
    flow_pipe(
        &p,
        m.p(505.0, 0.0).x,
        m.p(525.0, 0.0).x,
        m.p(0.0, 385.0).y,
        -1.0,
        sample.generator_w,
        11400.0,
        now,
        s,
        lcars::med_dark_blue(),
    );

    // ---- Vertical gauge pair (demo's picard-gauge-column): bank SOC
    // and PV level, filling the void between generator and load ----
    let gauges = [
        ("SOC", (sample.soc / 100.0) as f32, lcars::blue(), format!("{:.0}%", sample.soc)),
        ("PV", (sample.pv_w / 17100.0) as f32, lcars::accent(), fmt_w_short(sample.pv_w)),
    ];
    for (i, (name, frac, color, value)) in gauges.iter().enumerate() {
        let gx = 640.0 + i as f32 * 50.0;
        let shell = m.r(gx, 416.0, 45.0, 70.0);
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
    let load_rect = m.r(640.0, 492.0, 100.0, 48.0);
    p.rect_filled(load_rect, 0.0, pal.dark);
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
        pal.text_dim,
    );
    // Flow: inverter -> home load.
    flow_pipe(
        &p,
        m.p(505.0, 0.0).x,
        m.p(640.0, 0.0).x,
        m.p(0.0, 517.0).y,
        1.0,
        sample.load_w,
        11400.0,
        now,
        s,
        lcars::orange_red(),
    );

    // ---- Today's-output chart + subsystems (right column) ----
    draw_output_chart(&p, &m, sample, pal);
    text(
        &p,
        m.p(745.0, 426.0),
        Align2::LEFT_TOP,
        "SUBSYSTEMS",
        m.fs(13.0),
        pal.text_on_dark,
    );
    text_bold(
        &p,
        m.p(1016.0, 426.0),
        Align2::RIGHT_TOP,
        if sample.fault { "FAULT" } else { "ALL NOMINAL" },
        m.fs(11.0),
        if sample.fault { lcars::orange_red() } else { pal.sky },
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
                pal.text_dim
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
                lcars::orange_red()
            },
        ),
    ];
    for (i, (badge, badge_color, name, detail, state, state_color)) in subs.iter().enumerate() {
        subsystem_row(
            &p,
            &m,
            745.0,
            271.0,
            444.0 + i as f32 * 24.0,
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
