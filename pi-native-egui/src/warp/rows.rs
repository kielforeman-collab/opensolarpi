//! Split from `warp.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars::{self, Palette};
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Vec2};

/// Split a formatted power string into number + unit
/// ("10.33 kW" -> ("10.33", "kW")).
pub(crate) fn split_w_str(s: &str) -> (&str, &str) {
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
pub(crate) fn stat_pill(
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
        FontId::new(
            m.fs(22.0),
            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
        ),
        pal.text_on_light,
    );
    p.galley(
        Pos2::new(tx, rect.min.y + 16.0 * m.s),
        galley.clone(),
        pal.text_on_light,
    );
    text_bold(
        &p,
        Pos2::new(
            tx + galley.size().x + 3.0 * m.s,
            rect.min.y + 16.0 * m.s + 7.0 * m.s,
        ),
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
pub(crate) fn status_row(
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
pub(crate) fn gauge_row(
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
pub(crate) fn flow_pipe_v(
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
    let pipe = Rect::from_min_size(Pos2::new(x - 4.0 * s, y0), Vec2::new(8.0 * s, y1 - y0));
    p.rect_filled(pipe, 4.0 * s, Color32::from_rgb(0x2A, 0x2A, 0x2A));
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
            let r = Rect::from_min_size(Pos2::new(x - 3.0 * s, d0), Vec2::new(6.0 * s, d1 - d0));
            p.rect_filled(r, 3.0 * s, bright);
        }
        y += spacing;
    }
}

/// One subsystems row: capped badge with a letter, name + detail, state
/// word right-aligned. 24 px rows (the bottom frame is 254 px tall, so
/// the four rows fit under the output chart with room to spare).
#[allow(clippy::too_many_arguments)]
pub(crate) fn subsystem_row(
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
