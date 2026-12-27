//! Split from `widgets.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::panel;
use super::super::shapes::path_fill;
use super::super::shapes::rr_path;
use super::super::text::alpha;
use super::super::text::fit_size;
use super::super::text::text_bold;
use super::super::text::text_mono;
use super::super::text::truncate;
use super::super::text::typo;
use super::super::text::CHAR_W;
use super::super::Ctx;
#[allow(unused_imports)]
use super::*;
use crate::layout;
use crate::layout::ColorToken;
use crate::layout::Widget;
use egui::Align2;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// A bar: primary fill, label on black, secondary end cap (Studio
/// `bar` case). `align` picks which side the label sits on;
/// `capStyle` rounds the cap end.
pub(crate) fn draw_bar(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let cap_w = (40.0 * s).min(rect.width() * 0.25);
    let align_left = w.align == Some(layout::Align::Left);
    let cap_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Pill => rect.height() / 2.0,
        layout::CapStyle::Right => rect.height() / 2.0,
        layout::CapStyle::Left => rect.height() / 2.0,
        layout::CapStyle::Square => 0.0,
    };
    // Label size: shrink to fit the black gap rather than clipping.
    // (Fit to avail - 8: the text is drawn 8 px into the label zone,
    // so fitting to the full avail leaves the tail one char short.)
    // A bound bar appends its live reading as plain text after the
    // label (Settings footer: "… 51.2 kWh · CPU 52.0 °C") — the
    // standalone CPU TEMP readout widget is gone, so the temp lives
    // in the bottom row next to the inverter info instead.
    let label_owned;
    let label = match &w.binding {
        Some(b) => {
            let live = ctx.live(Some(b));
            let reading = if live.unavailable {
                "—".to_string()
            } else {
                live.text.clone().unwrap_or_else(|| "—".to_string())
            };
            label_owned = format!("{} · CPU {}", w.label, reading);
            &label_owned
        }
        None => &w.label,
    };
    let mut label_size = t.label * s;
    let avail_w = rect.width() - cap_w - 48.0 * s;
    label_size = fit_size(
        label,
        label_size,
        (avail_w - 8.0 * s).max(40.0 * s),
        10.0 * s,
    );
    let label_w = (label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s).min(avail_w);
    let (fill_rect, cap_rect, label_x) = if align_left {
        // Label left, fill right of it, cap at the far right.
        let cap = Rect::from_min_size(
            Pos2::new(rect.max.x - cap_w, rect.min.y),
            Vec2::new(cap_w, rect.height()),
        );
        let fill = Rect::from_min_max(
            Pos2::new(rect.min.x + label_w, rect.min.y),
            Pos2::new(rect.max.x - cap_w, rect.max.y),
        );
        (fill, cap, rect.min.x + 8.0 * s)
    } else {
        // Fill left, label right of it, cap at the far right.
        let cap = Rect::from_min_size(
            Pos2::new(rect.max.x - cap_w, rect.min.y),
            Vec2::new(cap_w, rect.height()),
        );
        let fill = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.max.x - cap_w - label_w, rect.max.y),
        );
        (fill, cap, rect.max.x - cap_w - label_w + 8.0 * s)
    };
    // Fill: rounded on the left when capStyle is left/pill.
    let left_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Left | layout::CapStyle::Pill => rect.height() / 2.0,
        _ => 0.0,
    };
    if fill_rect.width() > 0.0 {
        path_fill(p, rr_path(fill_rect, left_r, 0.0, 0.0, left_r), primary);
        if let Some(code) = &w.code {
            if !align_left {
                text_mono(
                    p,
                    Pos2::new(fill_rect.min.x + 12.0 * s, fill_rect.center().y),
                    Align2::LEFT_CENTER,
                    code,
                    t.sublabel * s,
                    alpha(ctx.pal.text_on_block, 0.8),
                );
            }
        }
    }
    text_bold(
        p,
        Pos2::new(label_x, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(label, (label_w - 8.0 * s).max(20.0 * s), label_size),
        label_size,
        primary,
    );
    // End cap: rounded on the right when capStyle is right/pill.
    let right_r = match w.cap_style.unwrap_or(layout::CapStyle::Right) {
        layout::CapStyle::Right | layout::CapStyle::Pill => cap_r,
        _ => 0.0,
    };
    path_fill(p, rr_path(cap_rect, 0.0, right_r, right_r, 0.0), secondary);
}

/// A text-bar: a fixed 34 px bar centred vertically — secondary
/// round caps, primary fill, label on black (Studio `text-bar`).
pub(crate) fn draw_text_bar(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    let bar_h = 34.0 * s;
    let bar = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.center().y - bar_h / 2.0),
        Vec2::new(rect.width(), bar_h),
    );
    let cap_w = 36.0 * s;
    let label_size = if let Some(pct) = w.font_size_percent {
        // Zone-fill: capitals fill pct% of the 34 px zone.
        (bar_h * ((pct as f32).clamp(1.0, 100.0) / 100.0) / 0.86).max(8.0 * s)
    } else {
        t.label * s
    };
    let label_w = (w.label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s)
        .min(rect.width() - 2.0 * cap_w - 16.0 * s);
    let align = w.align.unwrap_or(layout::Align::Left);
    let cap_l = Rect::from_min_size(bar.min, Vec2::new(cap_w, bar_h));
    let cap_r = Rect::from_min_size(
        Pos2::new(bar.max.x - cap_w, bar.min.y),
        Vec2::new(cap_w, bar_h),
    );
    path_fill(
        p,
        rr_path(cap_l, bar_h / 2.0, 0.0, 0.0, bar_h / 2.0),
        secondary,
    );
    path_fill(
        p,
        rr_path(cap_r, 0.0, bar_h / 2.0, bar_h / 2.0, 0.0),
        secondary,
    );
    let label_x = match align {
        layout::Align::Right => bar.max.x - cap_w - label_w,
        layout::Align::Center => bar.center().x - label_w / 2.0,
        layout::Align::Left => bar.min.x + cap_w,
    };
    // Primary fill runs the full bar between the caps; the label zone
    // is cut out of it in the background colour.
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(bar.min.x + cap_w, bar.min.y),
            Pos2::new(bar.max.x - cap_w, bar.max.y),
        ),
        0.0,
        primary,
    );
    let label_zone = Rect::from_min_size(Pos2::new(label_x, bar.min.y), Vec2::new(label_w, bar_h));
    p.rect_filled(label_zone, 0.0, ctx.pal.background);
    text_bold(
        p,
        Pos2::new(label_x + 8.0 * s, bar.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, label_w.max(20.0 * s), label_size),
        label_size,
        primary,
    );
}

/// The 5-segment bar-panel runner (Studio `bar-panel`): 34% / 6% /
/// 15% / flex / 6% with a notched cutout in segment 4.
pub(crate) fn draw_bar_panel(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let seg1 = ctx.token(w.color);
    let seg2 = ctx.token(ColorToken::Highlight);
    let seg3 = ctx.token(w.secondary_color.unwrap_or(ColorToken::Secondary));
    let seg4 = ctx.token(ColorToken::Info);
    let seg5 = ctx.token(ColorToken::Alert);
    let bar_h = 24.0 * s;
    let bar = Rect::from_min_size(
        Pos2::new(rect.min.x, rect.center().y - bar_h / 2.0),
        Vec2::new(rect.width(), bar_h),
    );
    let gap = 5.0 * s;
    let x0 = bar.min.x;
    let total = bar.width();
    let widths = [0.34 * total, 0.06 * total, 0.15 * total];
    let seg5_w = 0.06 * total;
    let seg4_w = total - widths.iter().sum::<f32>() - seg5_w - 4.0 * gap;
    let mut x = x0;
    for (i, wd) in widths.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, bar.min.y), Vec2::new(*wd, bar_h));
        let c = [seg1, seg2, seg3][i];
        p.rect_filled(r, 0.0, c);
        x += wd + gap;
    }
    let seg4_rect = Rect::from_min_size(Pos2::new(x, bar.min.y), Vec2::new(seg4_w, bar_h));
    p.rect_filled(seg4_rect, 0.0, seg4);
    // Notched cutout: background-coloured 36% × 46% bite.
    let notch_bottom = w.notch_position != Some(layout::NotchPosition::Top);
    let cut = Rect::from_min_size(
        Pos2::new(
            seg4_rect.min.x,
            if notch_bottom {
                seg4_rect.max.y - bar_h * 0.46
            } else {
                seg4_rect.min.y
            },
        ),
        Vec2::new(seg4_rect.width() * 0.36, bar_h * 0.46),
    );
    p.rect_filled(cut, 0.0, ctx.pal.background);
    let seg5_rect = Rect::from_min_size(
        Pos2::new(seg4_rect.max.x + gap, bar.min.y),
        Vec2::new(seg5_w, bar_h),
    );
    p.rect_filled(seg5_rect, 0.0, seg5);
    if !w.label.is_empty() {
        let label_size = t.label * s;
        let lw = w.label.chars().count() as f32 * label_size * CHAR_W + 16.0 * s;
        let bg = Rect::from_center_size(bar.center(), Vec2::new(lw, label_size + 4.0 * s));
        p.rect_filled(bg, 0.0, ctx.pal.background);
        text_bold(
            p,
            bar.center(),
            Align2::CENTER_CENTER,
            &w.label,
            label_size,
            ctx.token(w.color),
        );
    }
}

pub(crate) fn cap_radius(style: layout::CapStyle, h: f32) -> (f32, f32, f32, f32) {
    match style {
        layout::CapStyle::Pill => (h / 2.0, h / 2.0, h / 2.0, h / 2.0),
        layout::CapStyle::Left => (h / 2.0, 0.0, 0.0, h / 2.0),
        layout::CapStyle::Right => (0.0, h / 2.0, h / 2.0, 0.0),
        layout::CapStyle::Square => (0.0, 0.0, 0.0, 0.0),
    }
}

/// A cap: filled block with the label bottom-right (Studio `cap`).
pub(crate) fn draw_cap(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let style = w.cap_style.unwrap_or(layout::CapStyle::Pill);
    let (nw, ne, se, sw) = cap_radius(style, rect.height());
    path_fill(p, rr_path(rect, nw, ne, se, sw), ctx.token(w.color));
    text_bold(
        p,
        Pos2::new(rect.max.x - 12.0 * s, rect.max.y - 6.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(&w.label, rect.width() - 20.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}
