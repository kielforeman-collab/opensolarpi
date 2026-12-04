//! LCARS power-flow main screen, in the style of the LCARS Website
//! Template Classic theme (thelcars.com main screen): top elbow bar with
//! a segmented arm, left column of pill buttons, black content panels,
//! Classic palette — and the warp-core display photo (USS SEKVAL
//! NCC-1923) for the shape language.
//!
//! Settled layout, left to right (1024x600 design space, scaled to the
//! window): battery rack at centre (the biggest element), inverter row
//! to its right, solar strings far right. Animated flow runs
//! PV string input -> inverter -> battery rack; charging flows into the
//! rack, discharging flows back out toward the loads.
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
//! arc (r=28) and a concave inner arc (r=10) — and the buttons are
//! bar-end pills (rectangle + semicircle) or segmented pill strips.
//! Colours alone are not the theme here; the shapes are the theme.
//! (lcarsde is GPL-2.0, so none of its code is copied — only the
//! geometry and constants, re-derived here in Rust/egui.)

use crate::{Pack, Sample, View};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2};

// LCARS palette from the photo.
pub const LCARS_ORANGE: Color32 = Color32::from_rgb(0xFF, 0x99, 0x00);
pub const LCARS_PEACH: Color32 = Color32::from_rgb(0xFF, 0xCC, 0x99);
pub const LCARS_PINK: Color32 = Color32::from_rgb(0xCC, 0x66, 0x66);
pub const LCARS_LAVENDER: Color32 = Color32::from_rgb(0xCC, 0x99, 0xCC);
pub const LCARS_BLUE: Color32 = Color32::from_rgb(0x99, 0xCC, 0xFF);
pub const LCARS_SKY: Color32 = Color32::from_rgb(0x66, 0x99, 0xCC);
pub const LCARS_RED: Color32 = Color32::from_rgb(0xCC, 0x00, 0x00);
pub const LCARS_GREEN: Color32 = Color32::from_rgb(0x33, 0xCC, 0x99);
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
/// square on the right where it joins the next segment.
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

/// Right segment: square on the left, rounded on the right end only.
fn seg_right_path(rect: Rect) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let r = rect.height() / 2.0;
    let mut pts = vec![
        Pos2::new(rect.min.x, rect.max.y),
        Pos2::new(rect.min.x, rect.min.y),
    ];
    arc_pts(&mut pts, Pos2::new(rect.max.x - r, rect.center().y), r, -PI / 2.0, PI / 2.0);
    pts
}

/// lcarsde colours come in (base, light, dark) triples: hover uses the
/// light variant, pressed the dark one. These mix toward white/black.
fn lighten(c: Color32) -> Color32 {
    let mix = |v: u8| (v as f32 * 0.65 + 255.0 * 0.35) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

fn darken(c: Color32) -> Color32 {
    let mix = |v: u8| (v as f32 * 0.65) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

/// Mix a colour toward dark grey by `t` (0 = the colour, 1 = grey).
fn dim_to(c: Color32, t: f32) -> Color32 {
    let mix = |v: u8| (v as f32 * (1.0 - t) + 0x2A as f32 * t) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

#[derive(Clone, Copy, PartialEq)]
enum BtnShape {
    Pill,
    SegLeft,
    SegRight,
}

fn shape_path(shape: BtnShape, rect: Rect) -> Vec<Pos2> {
    match shape {
        BtnShape::Pill => pill_path(rect),
        BtnShape::SegLeft => seg_left_path(rect),
        BtnShape::SegRight => seg_right_path(rect),
    }
}

fn pill(p: &Painter, rect: Rect, color: Color32) {
    path_fill(p, pill_path(rect), color);
}

fn seg_fill(p: &Painter, shape: BtnShape, rect: Rect, color: Color32) {
    path_fill(p, shape_path(shape, rect), color);
}

/// Draw a button from an explicit path shape and return true when clicked.
/// The colour follows the lcarsde triple rule: light on hover, dark while
/// pressed, base otherwise. Interaction is resolved before drawing so the
/// feedback colour is the one painted.
#[allow(clippy::too_many_arguments)]
fn shape_btn(
    p: &Painter,
    ui: &mut egui::Ui,
    rect: Rect,
    base: Color32,
    shape: BtnShape,
    label: &str,
    font_size: f32,
    text_color: Color32,
) -> bool {
    let resp = ui.interact(
        rect,
        ui.id().with((rect.min.x as i32, rect.min.y as i32)),
        egui::Sense::click(),
    );
    let color = if resp.is_pointer_button_down_on() {
        darken(base)
    } else if resp.hovered() {
        lighten(base)
    } else {
        base
    };
    path_fill(p, shape_path(shape, rect), color);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(font_size),
        text_color,
    );
    resp.clicked()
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
    shape_btn(p, ui, rect, color, BtnShape::Pill, label, font_size, text_color)
}

fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, FontId::proportional(size), color);
}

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
        p.circle_stroke(center, r, Stroke::new(1.0, dim_to(color, 0.5)));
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
    let bright = dim_to(color, 1.0 - (0.35 + 0.65 * frac));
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

/// One RX-LFP48100 battery pack as a horizontal rack-module pill, in the
/// style of the real unit's front panel (manual §3.3): Positive terminal
/// (red) one end, Negative terminal (black) the other, four SOC segment
/// LEDs, RUN and ALM dots, RX-LFP48100 label — plus the live pack voltage
/// and SOC. The four SOC segments match the displayed SOC.
fn draw_pack_pod(p: &Painter, rect: Rect, pod: &Pack, label: &str, now: f32, s: f32) {
    // Pill shell: dark fill, lavender outline (dimmed when offline).
    let outline = if pod.online { LCARS_LAVENDER } else { Color32::from_rgb(0x55, 0x55, 0x55) };
    path_fill(p, pill_path(rect), LCARS_DARK);
    path_stroke(p, pill_path(rect), outline, 1.0 * s);
    let cy = rect.center().y;
    let text_c = if pod.online { LCARS_PEACH } else { Color32::from_rgb(0x88, 0x88, 0x88) };
    // Positive terminal: red dot with a white +.
    let plus = Pos2::new(rect.min.x + 12.0 * s, cy);
    p.circle_filled(plus, 4.5 * s, LCARS_RED);
    text(p, plus, Align2::CENTER_CENTER, "+", 9.0 * s, Color32::WHITE);
    // Negative terminal: dark dot with a grey ring and −.
    let minus = Pos2::new(rect.max.x - 12.0 * s, cy);
    p.circle_filled(minus, 4.5 * s, Color32::from_rgb(0x11, 0x11, 0x11));
    p.circle_stroke(minus, 4.5 * s, Stroke::new(1.0 * s, Color32::from_rgb(0x99, 0x99, 0x99)));
    text(p, minus, Align2::CENTER_CENTER, "−", 9.0 * s, Color32::from_rgb(0xCC, 0xCC, 0xCC));
    // Pack label.
    mono(
        p,
        Pos2::new(rect.min.x + 26.0 * s, cy),
        Align2::LEFT_CENTER,
        label,
        10.0 * s,
        text_c,
    );
    // Four SOC segments (manual §3.3.3.4): lit per charge quartile.
    let seg_w = 16.0 * s;
    let seg_h = 9.0 * s;
    let mut sx = rect.min.x + 168.0 * s;
    for i in 0..4 {
        let lit = pod.online && pod.soc_pct >= (i as f64 + 1.0) * 25.0;
        let r = Rect::from_min_size(Pos2::new(sx, cy - seg_h / 2.0), Vec2::new(seg_w, seg_h));
        p.rect_filled(r, 2.0 * s, if lit { LCARS_GREEN } else { Color32::from_rgb(0x33, 0x33, 0x33) });
        sx += seg_w + 3.0 * s;
    }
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
    led_dot(p, Pos2::new(sx + 8.0 * s, cy), 4.0 * s, LCARS_GREEN, run_state, now);
    // ALM dot: on when the BMS reports alarms for this pack.
    let alm_state = if pod.alarms { Led::Solid } else { Led::Off };
    led_dot(p, Pos2::new(sx + 22.0 * s, cy), 4.0 * s, LCARS_RED, alm_state, now);
    // Live voltage + SOC, right-aligned before the negative terminal.
    if pod.online {
        mono(
            p,
            Pos2::new(rect.max.x - 100.0 * s, cy),
            Align2::LEFT_CENTER,
            &format!("{:.1} V", pod.voltage_v),
            12.0 * s,
            LCARS_ORANGE,
        );
        mono(
            p,
            Pos2::new(rect.max.x - 48.0 * s, cy),
            Align2::LEFT_CENTER,
            &format!("{:.0}%", pod.soc_pct),
            12.0 * s,
            LCARS_ORANGE,
        );
    } else {
        mono(
            p,
            Pos2::new(rect.max.x - 100.0 * s, cy),
            Align2::LEFT_CENTER,
            "OFFLINE",
            10.0 * s,
            Color32::from_rgb(0x99, 0x99, 0x99),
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

/// Draw the power-flow main screen into the whole central panel.
/// Returns a navigation target when a left-column button is clicked.
pub fn draw_warp_core(
    ui: &mut egui::Ui,
    sample: &Sample,
    site_name: &str,
    clock: &str,
    stardate: &str,
    alert_green: bool,
    daemon_state: &str,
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
    let now = ui.input(|i| i.time) as f32;

    // Background: black.
    p.rect_filled(avail, 0.0, LCARS_BLACK);

    let mut nav: Option<View> = None;

    // ---- Left pill-button column (thelcars.com main screen) ----
    let col: [(&str, Color32, View); 6] = [
        ("POWER FLOW", LCARS_PINK, View::WarpCore),
        ("ENERGY", LCARS_ORANGE, View::Energy),
        ("DEVICES", LCARS_BLUE, View::Devices),
        ("CONTROLS", LCARS_ORANGE, View::Controls),
        ("ALERTS", LCARS_PINK, View::Alerts),
        ("SETTINGS", LCARS_BLUE, View::Settings),
    ];
    for (i, (label, color, target)) in col.iter().enumerate() {
        let y = 8.0 + i as f32 * 70.0;
        let rect = m.r(8.0, y, 108.0, 40.0);
        let active = *target == View::WarpCore;
        let mut btn = pill_btn(&p, ui, rect, *color, label, m.fs(13.0), LCARS_BLACK);
        if active {
            // Active view: white outline (same marker the sub-view nav uses).
            p.add(egui::Shape::Path(egui::epaint::PathShape {
                points: pill_path(rect),
                closed: true,
                fill: Color32::TRANSPARENT,
                stroke: egui::Stroke::new(2.0 * s, Color32::WHITE).into(),
            }));
        }
        if btn {
            nav = Some(*target);
        }
        let _ = &mut btn;
    }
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
    path_fill(&p, frame_pts, LCARS_PINK);

    // ---- Top elbow bar with segmented arm (thelcars.com main screen) ----
    let top = m.r(124.0, 8.0, 892.0, 32.0);
    pill(&p, top, LCARS_PINK);
    text(
        &p,
        Pos2::new(top.min.x + 16.0 * s, top.center().y),
        Align2::LEFT_CENTER,
        "OPEN SOLAR PI",
        m.fs(15.0),
        LCARS_BLACK,
    );
    text(
        &p,
        Pos2::new(top.right() - 16.0 * s, top.center().y),
        Align2::RIGHT_CENTER,
        &format!("{}  •  NCC-1923", site_name.to_uppercase()),
        m.fs(15.0),
        LCARS_BLACK,
    );
    // "POWER FLOW" pill under the top bar, left, then the segmented arm.
    let sec = m.r(124.0, 48.0, 170.0, 24.0);
    pill(&p, sec, LCARS_BLUE);
    text(
        &p,
        sec.center(),
        Align2::CENTER_CENTER,
        "POWER FLOW",
        m.fs(12.0),
        LCARS_BLACK,
    );
    let arm_segs: [(f32, f32, Color32, BtnShape); 4] = [
        (302.0, 240.0, LCARS_PINK, BtnShape::SegLeft),
        (546.0, 200.0, LCARS_ORANGE, BtnShape::Pill),
        (750.0, 140.0, LCARS_BLUE, BtnShape::Pill),
        (894.0, 122.0, LCARS_PINK, BtnShape::SegRight),
    ];
    for (x, w, color, shape) in arm_segs {
        let r = m.r(x, 48.0, w, 24.0);
        match shape {
            BtnShape::Pill => {
                p.rect_filled(r, 0.0, color);
            }
            _ => seg_fill(&p, shape, r, color),
        }
    }

    // ---- Centre: battery rack (the biggest element) ----
    // lcarsde's corner is not a rounded rect: it is a vertical strip
    // sweeping 90 deg into a horizontal bar, one path with two arcs — a
    // convex outer arc (r=28) and a concave inner arc (r=10). A thin
    // frame cannot carry those two arcs (they pinch), so the frame
    // thickens at the corners: the top/bottom bars are 24 deep and the
    // left strip 20 wide at the elbows, stepping back to 6 on the
    // straight runs.
    let outer = m.r(124.0, 80.0, 416.0, 460.0);
    path_fill(
        &p,
        rounded_rect_path(outer, 28.0 * s, 6.0 * s, 6.0 * s, 28.0 * s),
        LCARS_PINK,
    );
    // Inner black panel: the top/bottom edges step in at x=204 where the
    // elbow bars end; the TL/BL corners are concave arcs (r=10).
    let mut inner_pts: Vec<Pos2> = vec![
        m.p(154.0, 104.0),
        m.p(204.0, 104.0),
        m.p(204.0, 86.0),
        m.p(534.0, 86.0),
        m.p(534.0, 534.0),
        m.p(204.0, 534.0),
        m.p(204.0, 512.0),
        m.p(154.0, 512.0),
    ];
    arc_pts(
        &mut inner_pts,
        m.p(154.0, 502.0),
        10.0 * s,
        std::f32::consts::PI / 2.0,
        std::f32::consts::PI,
    );
    inner_pts.push(m.p(144.0, 114.0));
    arc_pts(
        &mut inner_pts,
        m.p(154.0, 114.0),
        10.0 * s,
        std::f32::consts::PI,
        3.0 * std::f32::consts::PI / 2.0,
    );
    path_fill(&p, inner_pts, LCARS_BLACK);

    // Rack header: battery system + pack count.
    let n_packs = sample.packs.len();
    text(
        &p,
        m.p(146.0, 100.0),
        Align2::LEFT_TOP,
        "BATTERY SYSTEM",
        m.fs(14.0),
        LCARS_ORANGE,
    );
    let rack_label = if n_packs > 0 {
        format!("RX-LFP48100 × {}", n_packs)
    } else {
        "BATTERY BANK".to_string()
    };
    mono(
        &p,
        m.p(528.0, 100.0),
        Align2::RIGHT_TOP,
        &rack_label,
        m.fs(12.0),
        LCARS_PEACH,
    );
    // Bank summary: SOC, voltage, charge/discharge power, energy.
    let batt_dir = if sample.batt_w > 50.0 {
        "CHARGING"
    } else if sample.batt_w < -50.0 {
        "DISCHARGING"
    } else {
        "IDLE"
    };
    mono(
        &p,
        m.p(146.0, 124.0),
        Align2::LEFT_TOP,
        &format!(
            "SOC {:.0}%  •  {:.1} V  •  {} {}  •  {:.1} / {:.1} kWh",
            sample.soc,
            sample.batt_v,
            fmt_w(sample.batt_w),
            batt_dir,
            sample.batt_remaining_kwh.unwrap_or(0.0),
            sample.batt_full_kwh.unwrap_or(0.0),
        ),
        m.fs(11.0),
        LCARS_PEACH,
    );

    // Pod stack: one pod per pack the BMS reports; the pod height adapts
    // to the count so the stack fills the rack (10 pods in his bank,
    // 2 in demo mode). With no per-pack data, one bank-level pod.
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
    let labels: Vec<String> = if sample.packs.is_empty() {
        vec!["BATTERY BANK".to_string()]
    } else {
        (0..n_packs)
            .map(|i| format!("PACK {:02} • RX-LFP48100", i + 1))
            .collect()
    };
    let rack_top = 150.0;
    let rack_h = 378.0;
    let n = pods.len() as f32;
    let ph = ((rack_h - (n - 1.0) * 4.0) / n).clamp(28.0, 52.0);
    let total_h = n * ph + (n - 1.0) * 4.0;
    let mut py = rack_top + (rack_h - total_h) / 2.0;
    for (pod, label) in pods.iter().zip(labels.iter()) {
        let rect = m.r(146.0, py, 388.0, ph);
        draw_pack_pod(&p, rect, pod, label, now, s);
        py += ph + 4.0;
    }

    // ---- Flow conduit: inverter -> battery rack ----
    // Charging flows left into the rack; discharging flows right, back
    // out through the inverter toward the loads.
    let batt_dir_flow = if sample.batt_w > 50.0 { -1.0 } else { 1.0 };
    flow_pipe(
        &p,
        m.p(540.0, 0.0).x,
        m.p(620.0, 0.0).x,
        m.p(0.0, 300.0).y,
        batt_dir_flow,
        sample.batt_w.abs(),
        10_000.0,
        now,
        s,
        LCARS_LAVENDER,
    );

    // ---- Inverter row, right of the rack ----
    let inv_x = 620.0;
    let inv_w = 150.0;
    let is_rx12k = sample.inv_name.contains("RX-12K");
    let head = m.r(inv_x, 88.0, inv_w, 26.0);
    pill(&p, head, LCARS_BLUE);
    text(
        &p,
        head.center(),
        Align2::CENTER_CENTER,
        &short_model(&sample.inv_name),
        m.fs(13.0),
        LCARS_BLACK,
    );
    text(
        &p,
        m.p(inv_x, 122.0),
        Align2::LEFT_TOP,
        if is_rx12k { "SPLIT-PHASE HYBRID" } else { "HYBRID INVERTER" },
        m.fs(10.0),
        LCARS_PEACH,
    );
    let mut iy = 140.0;
    if is_rx12k {
        // Manual §2.9 limits — only shown for the RX-12K they describe.
        for line in [
            "AC OUTPUT 11.4 kW",
            "PV MAX 17.1 kWp",
            "MPPT 4 × 16 A",
            "BATTERY 228 A",
            "EFF 97.2%",
        ] {
            mono(&p, m.p(inv_x, iy), Align2::LEFT_TOP, line, m.fs(10.0), LCARS_PEACH);
            iy += 15.0;
        }
    }
    iy += 6.0;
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
        mono(
            &p,
            m.p(inv_x, iy),
            Align2::LEFT_TOP,
            &format!("{label} {value}"),
            m.fs(11.0),
            LCARS_ORANGE,
        );
        iy += 17.0;
    }
    mono(
        &p,
        m.p(inv_x, iy),
        Align2::LEFT_TOP,
        &sample.mode,
        m.fs(10.0),
        LCARS_PEACH,
    );
    iy += 17.0;
    // Split-phase legs L1/L2 (manual: split-phase 120/240 V) when the
    // inverter reports them.
    if sample.grid_l1_w.abs() > 1.0 || sample.grid_l2_w.abs() > 1.0 {
        mono(
            &p,
            m.p(inv_x, iy),
            Align2::LEFT_TOP,
            &format!(
                "GRID L1 {} · L2 {}",
                fmt_w_short(sample.grid_l1_w),
                fmt_w_short(sample.grid_l2_w)
            ),
            m.fs(10.0),
            LCARS_PEACH,
        );
        iy += 15.0;
    }
    if sample.load_l1_w.abs() > 1.0 || sample.load_l2_w.abs() > 1.0 {
        mono(
            &p,
            m.p(inv_x, iy),
            Align2::LEFT_TOP,
            &format!(
                "LOAD L1 {} · L2 {}",
                fmt_w_short(sample.load_l1_w),
                fmt_w_short(sample.load_l2_w)
            ),
            m.fs(10.0),
            LCARS_PEACH,
        );
        iy += 15.0;
    }
    iy += 8.0;
    // LED indicators (manual §2.8), each driven by live data where the
    // app has it; CLOUD has no cloud link here, so it stays off.
    let leds: [(&str, Led); 7] = [
        (
            "SYSTEM",
            if sample.live { Led::Solid } else { Led::Off },
        ),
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
            "GRID",
            match sample.grid_present {
                Some(true) => Led::Solid,
                Some(false) => Led::BlinkSlow,
                None => Led::Off,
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
        (
            "COMMS",
            if sample.live && sample.inv_online && !sample.packs.is_empty() {
                Led::Solid
            } else if sample.live {
                Led::BlinkFast
            } else {
                Led::Off
            },
        ),
        ("CLOUD", Led::Off),
    ];
    for (label, state) in leds {
        led_dot(
            &p,
            m.p(inv_x + 6.0, iy + 6.0),
            4.5 * s,
            LCARS_GREEN,
            state,
            now,
        );
        mono(
            &p,
            m.p(inv_x + 16.0, iy),
            Align2::LEFT_TOP,
            label,
            m.fs(10.0),
            LCARS_PEACH,
        );
        iy += 20.0;
    }

    // ---- Right panel: controls up top, PV string input, totals ----
    // POWER / SHUTDOWN / INJECT / RESTART, moved up to make room for the
    // per-string data below.
    let pw = m.r(830.0, 88.0, 56.0, 28.0);
    seg_fill(&p, BtnShape::SegLeft, pw, LCARS_BLUE);
    text(&p, pw.center(), Align2::CENTER_CENTER, "POWER", m.fs(11.0), LCARS_BLACK);
    mono(
        &p,
        Pos2::new((830.0 + 62.0) * s + origin.x, pw.center().y),
        Align2::LEFT_CENTER,
        "11",
        m.fs(16.0),
        LCARS_ORANGE,
    );
    let sd = m.r(918.0, 88.0, 98.0, 28.0);
    if shape_btn(&p, ui, sd, LCARS_PINK, BtnShape::SegRight, "SHUTDOWN", m.fs(11.0), LCARS_BLACK) {
        // Shutdown is a Controls action; jump there.
        nav = Some(View::Controls);
    }
    let inj = m.r(830.0, 124.0, 186.0, 28.0);
    pill_btn(&p, ui, inj, LCARS_BLUE, "INJECT", m.fs(12.0), LCARS_BLACK);
    let rs = m.r(830.0, 160.0, 186.0, 28.0);
    if pill_btn(&p, ui, rs, LCARS_BLUE, "RESTART", m.fs(12.0), LCARS_BLACK) {
        nav = Some(View::Controls);
    }

    // PV string input: one capsule icon per MPPT the live data reports
    // (RX-12K: 4, EG4 12000XP: 2) — never a hardcoded count.
    let n_str = sample.strings.len();
    mono(
        &p,
        m.p(830.0, 202.0),
        Align2::LEFT_TOP,
        &format!("PV STRING INPUT — {} MPPT", n_str),
        m.fs(11.0),
        LCARS_PEACH,
    );
    if n_str == 0 {
        mono(
            &p,
            m.p(830.0, 232.0),
            Align2::LEFT_TOP,
            "NO PV STRING INPUT DATA",
            m.fs(10.0),
            LCARS_PEACH,
        );
    } else {
        let pitch = 186.0 / n_str as f32;
        let cap_w = (pitch - 8.0).max(24.0);
        let cap_y = 216.0;
        let cap_h = 64.0;
        for (i, (label, pw_w, v)) in sample.strings.iter().enumerate() {
            let cx = 830.0 + pitch * i as f32 + pitch / 2.0;
            let rect = m.r(cx - cap_w / 2.0, cap_y, cap_w, cap_h);
            // Dim shell + live fill by string power.
            p.rect_filled(rect, rect.height() / 2.0, Color32::from_rgb(0x2A, 0x3A, 0x4A));
            let frac = (*pw_w / 6000.0).clamp(0.0, 1.0) as f32;
            if frac > 0.02 {
                let fill_h = rect.height() * frac;
                let fill = Rect::from_min_size(
                    Pos2::new(rect.min.x, rect.max.y - fill_h),
                    Vec2::new(rect.width(), fill_h),
                );
                p.rect_filled(
                    fill,
                    0.0,
                    LCARS_BLUE,
                );
                // Round the fill's bottom corners to sit inside the shell.
                let br = Rect::from_min_size(
                    Pos2::new(rect.min.x, rect.max.y - fill_h.min(19.0 * s)),
                    Vec2::new(rect.width(), fill_h.min(19.0 * s)),
                );
                p.rect_filled(br, 9.0 * s, LCARS_BLUE);
            }
            p.rect_stroke(rect, rect.height() / 2.0, Stroke::new(1.0 * s, LCARS_BLUE), egui::StrokeKind::Middle);
            // Flow conduit from this string into the inverter (leftward).
            flow_pipe(
                &p,
                m.p(770.0, 0.0).x,
                m.p(830.0, 0.0).x,
                rect.center().y,
                -1.0,
                *pw_w,
                6000.0,
                now,
                s,
                LCARS_BLUE,
            );
            // Per-string readouts under the capsule.
            let tx = m.p(cx, 284.0);
            text(&p, tx, Align2::CENTER_TOP, &format!("MPPT {}", i + 1), m.fs(9.0), LCARS_PEACH);
            mono(
                &p,
                m.p(cx, 298.0),
                Align2::CENTER_TOP,
                &fmt_w_short(*pw_w),
                m.fs(10.0),
                LCARS_ORANGE,
            );
            mono(
                &p,
                m.p(cx, 312.0),
                Align2::CENTER_TOP,
                &format!("{v:.0} V"),
                m.fs(10.0),
                LCARS_PEACH,
            );
            let _ = label;
        }
    }

    // Live totals + energy counters (ELEKEEPER hierarchy: power flow
    // first, then the day's energy).
    let mut ty = 340.0;
    for line in [
        format!("PV {}", fmt_w(sample.pv_w)),
        format!("GRID {}", fmt_w(sample.grid_w)),
        format!("LOAD {}", fmt_w(sample.load_w)),
        format!("BATTERY {} ({:.0}%)", fmt_w(sample.batt_w), sample.soc),
    ] {
        mono(&p, m.p(830.0, ty), Align2::LEFT_TOP, &line, m.fs(12.0), LCARS_PEACH);
        ty += 19.0;
    }
    if sample.generator_w > 50.0 {
        mono(
            &p,
            m.p(830.0, ty),
            Align2::LEFT_TOP,
            &format!("GEN {}", fmt_w(sample.generator_w)),
            m.fs(12.0),
            LCARS_PEACH,
        );
        ty += 19.0;
    }
    ty += 10.0;
    mono(
        &p,
        m.p(830.0, ty),
        Align2::LEFT_TOP,
        &format!(
            "PV TODAY {:.1} kWh",
            sample.pv_today_kwh.unwrap_or(0.0)
        ),
        m.fs(11.0),
        LCARS_PEACH,
    );
    ty += 17.0;
    mono(
        &p,
        m.p(830.0, ty),
        Align2::LEFT_TOP,
        &format!(
            "LOAD TODAY {:.1} kWh",
            sample.load_today_kwh.unwrap_or(0.0)
        ),
        m.fs(11.0),
        LCARS_PEACH,
    );

    // ---- Bottom bar: STARDATE / TIME / DAEMON / ALERT STATUS ----
    let bot = m.r(124.0, 548.0, 892.0, 36.0);
    pill(&p, bot, LCARS_PINK);
    mono(
        &p,
        Pos2::new(bot.min.x + 16.0 * s, bot.center().y),
        Align2::LEFT_CENTER,
        &format!("STARDATE: {}  •  TIME: {}  •  DAEMON: {}", stardate, clock, daemon_state),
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
