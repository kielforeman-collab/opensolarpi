//! Split from `widgets.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::panel;
use super::super::static_number;
use super::super::text::alpha;
use super::super::text::fit_to_width;
use super::super::text::measure_bold;
use super::super::text::measure_line;
use super::super::text::text_bold;
use super::super::text::text_mono;
use super::super::text::truncate;
use super::super::text::typo;
use super::super::theme::status_color;
use super::super::theme::DIM_GRAY;
use super::super::theme::GAUGE_TRACK;
use super::super::theme::SUBLABEL_GRAY;
use super::super::theme::TRACK_BG;
use super::super::Ctx;
#[allow(unused_imports)]
use super::*;
use crate::layout::BindingStatus;
use crate::layout::ColorToken;
use crate::layout::Widget;
use egui::Align2;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// Readout (and hero-readout when `hero`): panel + header, centred
/// value in the secondary colour (threshold-recoloured), unit beside
/// it at 55% (50% for hero), sublabel below. The value + unit line is
/// measured from the loaded font and shrunk to fit rather than
/// clipping (Studio HeroReadoutWidget); the measure keeps it truly
/// centred — a char-width estimate shifts it left.
pub(crate) fn draw_readout(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, hero: bool) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Primary));
    let live = ctx.live(w.binding.as_ref());
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    // The live text already carries its unit; the static number does
    // not, so the unit span is only drawn for the static case.
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(w.value.unwrap_or(0.0), w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_default(),
        )
    };
    let value_color = status_color(&ctx.pal, secondary, live.status);
    let mut value_size = t.value * s;
    let sub_h = if w.sublabel.is_some() {
        t.sublabel * s + 2.0 * s
    } else {
        0.0
    };
    if value_size + sub_h > body.height() {
        value_size = (body.height() - sub_h).max(10.0 * s);
    }
    // Width fit, measured from the real font: the old code estimated
    // the value width at 0.62 em/char, which overstates digits and
    // lowercase ("28.4 kWh" ≈ 179 px estimated vs ~144 real), so the
    // group started left of the panel edge and read as shifted left.
    // Measure, shrink to fit, re-measure once (linear in font size).
    // Applies to every readout, not just hero — a 36 px "28.4 kWh"
    // in a 2-column panel overflows the same way a hero value does.
    let unit_frac = if hero { 0.5 } else { 0.55 };
    let max_w = body.width() - 16.0 * s;
    let mut total_w = measure_line(p, &value_text, &unit, value_size, unit_frac, s);
    if total_w > max_w {
        value_size = fit_to_width(value_size, total_w, max_w, 10.0 * s);
        total_w = measure_line(p, &value_text, &unit, value_size, unit_frac, s);
    }
    // Value + sublabel are centred as a group (Studio: justify-center).
    // The old code centred the value alone and hung the sublabel
    // `value_size * 0.75` below it, so in a 2-row panel the sublabel
    // spilled past the panel's bottom edge ("CHARGED TODAY" clipped).
    let group_h = value_size + sub_h;
    let group_top = body.center().y - group_h / 2.0;
    let cy = group_top + value_size / 2.0;
    // Value + unit on one centred line: measure the value width, then
    // place value and unit side by side.
    let value_w = measure_bold(p, &value_text, value_size);
    let unit_size = value_size * unit_frac;
    let x0 = body.center().x - total_w / 2.0;
    text_bold(
        p,
        Pos2::new(x0, cy),
        Align2::LEFT_CENTER,
        &value_text,
        value_size,
        value_color,
    );
    if !unit.is_empty() {
        text_bold(
            p,
            Pos2::new(x0 + value_w + 4.0 * s, cy),
            Align2::LEFT_CENTER,
            &unit,
            unit_size,
            alpha(value_color, 0.8),
        );
    }
    if let Some(sub) = &w.sublabel {
        text_mono(
            p,
            Pos2::new(body.center().x, group_top + value_size + 2.0 * s),
            Align2::CENTER_TOP,
            &truncate(sub, body.width() - 16.0 * s, t.sublabel * s),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
    }
}

/// Bar-graph: panel + header ("N CH"), one bar per datum — value on
/// top, track, fill, label below in the bar colour (Studio).
pub(crate) fn draw_bar_graph(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let bars = w.bars.as_deref().unwrap_or(&[]);
    // "N CH" at the header's right end.
    text_mono(
        p,
        Pos2::new(
            rect.max.x - 12.0 * s,
            rect.min.y + (t.label * s * 1.6 + 4.0 * s).max(18.0 * s) / 2.0,
        ),
        Align2::RIGHT_CENTER,
        &format!("{} CH", bars.len()),
        t.sublabel * s,
        ctx.pal.text_on_block,
    );
    if bars.is_empty() {
        return;
    }
    let pad_x = 12.0 * s;
    let gap = 8.0 * s;
    let n = bars.len() as f32;
    let bw = (body.width() - 2.0 * pad_x - gap * (n - 1.0)) / n;
    let label_h = t.value * s + 4.0 * s;
    let value_h = t.sublabel * s + 4.0 * s;
    for (i, bar) in bars.iter().enumerate() {
        let x = body.min.x + pad_x + i as f32 * (bw + gap);
        let clamped = bar.value.clamp(5.0, 100.0);
        text_mono(
            p,
            Pos2::new(x + bw / 2.0, body.min.y + 4.0 * s),
            Align2::CENTER_TOP,
            &format!("{}", clamped as i64),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        let track = Rect::from_min_max(
            Pos2::new(x, body.min.y + value_h),
            Pos2::new(x + bw, body.max.y - label_h),
        );
        p.rect_filled(track, 4.0 * s, TRACK_BG);
        let fill_h = track.height() * (clamped as f32 / 100.0);
        if fill_h > 1.0 {
            let fill = Rect::from_min_size(
                Pos2::new(track.min.x + 2.0 * s, track.max.y - fill_h),
                Vec2::new(track.width() - 4.0 * s, fill_h),
            );
            p.rect_filled(fill, 2.0 * s, ctx.token(bar.color));
        }
        text_bold(
            p,
            Pos2::new(x + bw / 2.0, body.max.y - 2.0 * s),
            Align2::CENTER_BOTTOM,
            &truncate(&bar.label, bw + 4.0 * s, t.value * s),
            t.value * s,
            ctx.token(bar.color),
        );
    }
}

/// Arc gauge (Studio `gauge`): 72% arc, rotated 140°, track #1A1D24,
/// value arc in the status colour, value + unit centred, min–max
/// below. Unavailable → `—` on the dial.
pub(crate) fn draw_gauge(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let live = ctx.live(w.binding.as_ref());
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let value = if live.unavailable {
        min
    } else {
        live.numeric.unwrap_or(w.value.unwrap_or(50.0))
    };
    // The live text already carries its unit; the static number gets
    // the widget/binding unit appended in its own span.
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(w.value.unwrap_or(50.0), w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_else(|| "%".to_string()),
        )
    };
    let pct = ((value - min) / (max - min).max(1e-9)).clamp(0.0, 1.0) as f32;
    let gauge_color = status_color(&ctx.pal, secondary, live.status);
    let arc_color = if live.status == BindingStatus::Alert {
        ctx.pal.alert
    } else if pct > 0.85 {
        primary
    } else {
        gauge_color
    };
    // Arc geometry in the Studio's 110×100 viewBox, scaled to the body.
    let cx = body.center().x;
    let cy = body.min.y + body.height() * 0.52;
    let radius = (body.height() * 0.30).min(body.width() * 0.30);
    let stroke_w = (10.0 * s).max(2.0);
    let span_deg = 360.0 * 0.72;
    let start_deg = 140.0;
    let arc_pts = |a0: f32, a1: f32| -> Vec<Pos2> {
        let n = 48;
        (0..=n)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                Pos2::new(cx + radius * a.cos(), cy + radius * a.sin())
            })
            .collect()
    };
    let track = arc_pts(start_deg, start_deg + span_deg);
    p.add(egui::Shape::line(
        track,
        egui::Stroke::new(stroke_w, GAUGE_TRACK),
    ));
    if pct > 0.0 && !live.unavailable {
        let val = arc_pts(start_deg, start_deg + span_deg * pct);
        p.add(egui::Shape::line(
            val,
            egui::Stroke::new(stroke_w, arc_color),
        ));
    }
    let value_size = t.value * s;
    let shown = if unit.is_empty() {
        value_text.clone()
    } else {
        format!("{value_text} {unit}")
    };
    text_bold(
        p,
        Pos2::new(cx, cy - value_size * 0.15),
        Align2::CENTER_CENTER,
        &shown,
        value_size,
        primary,
    );
    text_mono(
        p,
        Pos2::new(cx, cy + radius * 0.62),
        Align2::CENTER_CENTER,
        &format!("{min}–{max}"),
        t.sublabel * s,
        DIM_GRAY,
    );
}
