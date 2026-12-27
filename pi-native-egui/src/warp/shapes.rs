//! Split from `warp.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars::{self};
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Vec2};

/// A point in the 1024x600 design space, mapped into the live rect.
#[derive(Clone, Copy)]
pub(crate) struct Map {
    pub(crate) origin: Pos2,
    pub(crate) s: f32,
}

impl Map {
    pub(crate) fn p(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + x * self.s, self.origin.y + y * self.s)
    }
    pub(crate) fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.p(x, y), Vec2::new(w * self.s, h * self.s))
    }
    pub(crate) fn fs(&self, px: f32) -> f32 {
        (px * self.s).max(6.0)
    }
}

/// Append points along an arc to `pts`. Angles are radians in egui's
/// y-down coordinate space (0 = +x/right, PI/2 = +y/down).
pub(crate) fn arc_pts(pts: &mut Vec<Pos2>, center: Pos2, r: f32, a0: f32, a1: f32) {
    use std::f32::consts::PI;
    let _ = PI;
    let span = (a1 - a0).abs();
    let n = ((r * span / 3.0).ceil() as usize).clamp(4, 64);
    for i in 0..=n {
        let a = a0 + (a1 - a0) * (i as f32 / n as f32);
        pts.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
}

pub(crate) fn path_fill(p: &Painter, pts: Vec<Pos2>, color: Color32) {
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
pub(crate) fn rounded_rect_path(rect: Rect, nw: f32, ne: f32, se: f32, sw: f32) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let mut pts = Vec::new();
    // NW corner: left point -> top point.
    arc_pts(
        &mut pts,
        Pos2::new(rect.min.x + nw, rect.min.y + nw),
        nw,
        PI,
        3.0 * PI / 2.0,
    );
    // NE corner: top point -> right point.
    arc_pts(
        &mut pts,
        Pos2::new(rect.max.x - ne, rect.min.y + ne),
        ne,
        -PI / 2.0,
        0.0,
    );
    // SE corner: right point -> bottom point.
    arc_pts(
        &mut pts,
        Pos2::new(rect.max.x - se, rect.max.y - se),
        se,
        0.0,
        PI / 2.0,
    );
    // SW corner: bottom point -> left point.
    arc_pts(
        &mut pts,
        Pos2::new(rect.min.x + sw, rect.max.y - sw),
        sw,
        PI / 2.0,
        PI,
    );
    pts
}

/// Bar-end pill (lcarsde `drawBarEndLeft`/`drawBarEndRight`): a rectangle
/// with a semicircle of radius height/2 at each end.
pub(crate) fn pill_path(rect: Rect) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let r = rect.height() / 2.0;
    let mut pts = Vec::new();
    // Right end: top -> bottom through +x.
    arc_pts(
        &mut pts,
        Pos2::new(rect.max.x - r, rect.center().y),
        r,
        -PI / 2.0,
        PI / 2.0,
    );
    // Left end: bottom -> top through -x.
    arc_pts(
        &mut pts,
        Pos2::new(rect.min.x + r, rect.center().y),
        r,
        PI / 2.0,
        3.0 * PI / 2.0,
    );
    pts
}

/// Left segment of a segmented pill strip: rounded on the left end only,
/// square on the right where it joins the next segment. Also the `capped`
/// menu slab (round left, flat right abutting content).
pub(crate) fn seg_left_path(rect: Rect) -> Vec<Pos2> {
    use std::f32::consts::PI;
    let r = rect.height() / 2.0;
    let mut pts = vec![
        Pos2::new(rect.max.x, rect.min.y),
        Pos2::new(rect.max.x, rect.max.y),
    ];
    arc_pts(
        &mut pts,
        Pos2::new(rect.min.x + r, rect.center().y),
        r,
        PI / 2.0,
        3.0 * PI / 2.0,
    );
    pts
}

/// Scale a path's points about a centre (for hover glow / tap bounce).
pub(crate) fn scale_pts(pts: Vec<Pos2>, center: Pos2, f: f32) -> Vec<Pos2> {
    pts.into_iter()
        .map(|pt| {
            Pos2::new(
                center.x + (pt.x - center.x) * f,
                center.y + (pt.y - center.y) * f,
            )
        })
        .collect()
}

/// Shrink/grow a rect about its centre.
pub(crate) fn scaled_rect(rect: Rect, f: f32) -> Rect {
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
    /// Square rectangle, no rounding at all; 15 px orange-red side bar +
    /// 15 px black strip (site `.sidebar-nav button` — the SDK rule has
    /// no `border-radius`). All six nav buttons use this: the rounded
    /// Flatside end overlapped the elbow curves and looked wrong.
    Sidebar,
}

pub(crate) fn shape_path(shape: BtnShape, rect: Rect) -> Vec<Pos2> {
    match shape {
        BtnShape::Standard => rounded_rect_path(rect, 0.0, 0.0, 0.0, 0.0),
        BtnShape::Pill => pill_path(rect),
        BtnShape::Sidebar => rounded_rect_path(rect, 0.0, 0.0, 0.0, 0.0),
    }
}

/// Side-bar + black strip widths for a button of this shape and height
/// (SDK geometry at the 58 px baseline, scaled by height).
pub(crate) fn bar_strip_w(shape: BtnShape, height: f32) -> (f32, f32) {
    let unit = height / 58.0;
    match shape {
        BtnShape::Standard => (12.0 * unit, 12.0 * unit),
        BtnShape::Sidebar => (15.0 * unit, 15.0 * unit),
        BtnShape::Pill => (0.0, 0.0),
    }
}

/// Like `shape_draw`, but with an explicit side-bar colour (disabled
/// buttons desaturate the bar with the fill).
pub(crate) fn shape_draw_bar(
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
    shape_draw_bar(
        p, rect, base, bar_color, shape, label, font_size, text_color,
    );
}

pub(crate) fn pill(p: &Painter, rect: Rect, color: Color32) {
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
    ui.ctx()
        .memory_mut(|m| m.data.insert_temp(id, resp.hovered()));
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
pub(crate) fn text(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(
        pos,
        align,
        s,
        FontId::new(size, FontFamily::Name(lcars::FONT_ANTONIO.into())),
        color,
    );
}

/// Antonio bold — titles, numbers, button labels.
pub(crate) fn text_bold(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(
        pos,
        align,
        s,
        FontId::new(size, FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into())),
        color,
    );
}

/// Monospace — only for code numbers and cascades, never for labels.
pub(crate) fn mono(p: &Painter, pos: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(pos, align, s, FontId::monospace(size), color);
}

pub(crate) fn fmt_w(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.2} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// Compact power for the narrow per-string readouts ("2.6 kW", "850 W").
pub(crate) fn fmt_w_short(w: f64) -> String {
    let a = w.abs();
    let sign = if w < -0.5 { "−" } else { "" };
    if a >= 1000.0 {
        format!("{}{:.1} kW", sign, a / 1000.0)
    } else {
        format!("{}{:.0} W", sign, a)
    }
}

/// Animated power-flow conduit: a dim pipe with bright dashes travelling
/// along it. `dir` +1 moves right, -1 moves left. Speed and brightness
/// come from the live power; below ~2% of max the pipe is dim and still.
/// `power_w` is signed for the battery conduit only through `dir` — the
/// caller picks the direction from the sign and passes |power| here.
pub(crate) fn flow_pipe(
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
    // 8 px pipe, 6 px dashes — slightly wider than the old 6/4 px
    // stroke, so the flow reads at a glance on a 10-inch screen.
    let pipe = Rect::from_min_size(Pos2::new(x0, y - 4.0 * s), Vec2::new(x1 - x0, 8.0 * s));
    p.rect_filled(pipe, 4.0 * s, Color32::from_rgb(0x2A, 0x2A, 0x2A));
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
            let r = Rect::from_min_size(Pos2::new(d0, y - 3.0 * s), Vec2::new(d1 - d0, 6.0 * s));
            p.rect_filled(r, 3.0 * s, bright);
        }
        x += spacing;
    }
}

/// Short inverter display name: the model when it is a known one, else
/// the raw name truncated.
pub(crate) fn short_model(inv_name: &str) -> String {
    if inv_name.contains("RX-12K") {
        "RX-12K".to_string()
    } else if inv_name.contains("SUNON") {
        "SUNON 12".to_string()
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
/// Bottom frame (site `.bottom-wrapper`): the left column in the
/// theme's structure gray. The bottom-left column is ONE continuous
/// shape, y 286..540, mirroring the top column: top elbow (top-left
/// corner rounded 42 px) above the nav, three nav buttons, then the
/// bottom elbow (bottom-left corner rounded 42 px) turning the corner
/// into the baseboard. 42 + 5 + 3x50 + 2x5 + 5 + 42 = 254, so the
/// buttons are 50 px like the top nav — 58 px buttons leave no room
/// for two elbows in the 254 px column, same as the top fix. The old
/// R80 top corner dipped its arc across the CONTROLS button (the arc
/// runs from (8,366) to (88,286) straight through the button's
/// top-left), and there was no bottom elbow at all below SETTINGS —
/// just the filler slabs and a straight cut. Both elbows are fully
/// visible now; no button covers any part of either arc. The site's
/// own `.left-frame` rounds only its top-left corner
/// (`border-radius: 80px 0 0 0`, bottom-left square); its `#topBtn`
/// is a hidden fixed-position button, not a precedent for covering an
/// arc — nothing on the site overlaps an elbow. The filler slabs
/// (panel-7/panel-8) are gone: there is no room for them once the
/// bottom elbow is in, and they show no information.
pub(crate) const BOT_Y: f32 = 286.0;
pub(crate) const BOT_END: f32 = 540.0;
/// Bottom elbow radius, both ends of the bottom-left column. The
/// first bottom button starts at BOT_Y + BOT_ELBOW_R + GAP (333).
pub(crate) const BOT_ELBOW_R: f32 = 42.0;
pub(crate) const BASE_Y: f32 = 548.0;
pub(crate) const BASE_H: f32 = 36.0;
