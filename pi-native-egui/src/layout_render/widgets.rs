//! Split out of `layout_render.rs` — moved verbatim.

use super::shapes::panel;
use super::shapes::path_fill;
use super::shapes::rr_path;
use super::static_number;
use super::text::alpha;
use super::text::fit_size;
use super::text::fit_to_width;
use super::text::measure_bold;
use super::text::measure_line;
use super::text::text_bold;
use super::text::text_mono;
use super::text::truncate;
use super::text::typo;
use super::text::CHAR_W;
use super::theme::status_color;
use super::theme::DIM_GRAY;
use super::theme::GAUGE_TRACK;
use super::theme::PANEL_BG2;
use super::theme::SUBLABEL_GRAY;
use super::theme::TRACK_BG;
use super::view_for_label;
use super::Ctx;
use super::DrawOutcome;
use super::LayoutNav;
use crate::layout;
use crate::layout::BindingStatus;
use crate::layout::ColorToken;
use crate::layout::Widget;
use crate::layout_controls::ControlAction;
use crate::lcars;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;
use serde_json::Value;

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

// ---------------------------------------------------------------------------
// Controls: button, flatside-button, button-group, slider, toggle
// ---------------------------------------------------------------------------

/// A pill button: active → secondary fill, else primary; code
/// bottom-left, label bottom-right (Studio `button`). Paint only —
/// interaction lives in `draw_wired_button` (Phase 4 #25).
pub(crate) fn draw_button(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    draw_button_label(p, ctx, w, rect, &w.label)
}

/// `draw_button` with a label override — callers used to deep-clone
/// the whole 90-field Widget just to change its label (Phase 1.4).
pub(crate) fn draw_button_label(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, label: &str) {
    let s = ctx.s;
    let t = typo(w);
    let style = w.cap_style.unwrap_or(layout::CapStyle::Pill);
    let (nw, ne, se, sw) = cap_radius(style, rect.height());
    let bg = if w.active.unwrap_or(false) {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    path_fill(p, rr_path(rect, nw, ne, se, sw), bg);
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(rect.min.x + 14.0 * s, rect.max.y - 8.0 * s),
            Align2::LEFT_BOTTOM,
            code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        Pos2::new(rect.max.x - 14.0 * s, rect.max.y - 8.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(label, rect.width() - 24.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}

/// Flatside button: secondary strip + black slit at the left, rounded
/// right end (Studio `flatside-button`).
pub(crate) fn draw_flatside_button(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    draw_flatside_button_label(p, ctx, w, rect, &w.label)
}

pub(crate) fn draw_flatside_button_label(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    label: &str,
) {
    let s = ctx.s;
    let t = typo(w);
    let active = if w.active.unwrap_or(false) {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    let (nw, ne, se, sw) = cap_radius(layout::CapStyle::Right, rect.height());
    path_fill(p, rr_path(rect, nw, ne, se, sw), active);
    let strip_w = 20.0 * s;
    let slit_w = 10.0 * s;
    p.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(strip_w, rect.height())),
        0.0,
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent)),
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.min.x + strip_w, rect.min.y),
            Vec2::new(slit_w, rect.height()),
        ),
        0.0,
        ctx.pal.background,
    );
    if let Some(code) = &w.code {
        text_mono(
            p,
            Pos2::new(
                rect.min.x + strip_w + slit_w + 12.0 * s,
                rect.max.y - 8.0 * s,
            ),
            Align2::LEFT_BOTTOM,
            code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
    }
    text_bold(
        p,
        Pos2::new(rect.max.x - 14.0 * s, rect.max.y - 8.0 * s),
        Align2::RIGHT_BOTTOM,
        &truncate(label, rect.width() - 24.0 * s, t.label * s),
        t.label * s,
        ctx.pal.text_on_block,
    );
}

/// A button group: vertical (default) stack; the active item renders
/// white (Studio `button-group`). Clicking an item whose label names
/// an app view navigates there; other items are static.
pub(crate) fn draw_button_group(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let s = ctx.s;
    let t = typo(w);
    let items = w.items.as_deref().unwrap_or(&[]);
    if items.is_empty() {
        return;
    }
    let vertical = w.orientation != Some(layout::Orientation::Horizontal);
    let gap = 6.0 * s;
    let n = items.len() as f32;
    let (iw, ih) = if vertical {
        (rect.width(), (rect.height() - gap * (n - 1.0)) / n)
    } else {
        ((rect.width() - gap * (n - 1.0)) / n, rect.height())
    };
    let style = w.cap_style.unwrap_or(layout::CapStyle::Square);
    let (nw, ne, se, sw) = cap_radius(style, ih.min(iw));
    for (i, item) in items.iter().enumerate() {
        let r = if vertical {
            Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y + i as f32 * (ih + gap)),
                Vec2::new(iw, ih),
            )
        } else {
            Rect::from_min_size(
                Pos2::new(rect.min.x + i as f32 * (iw + gap), rect.min.y),
                Vec2::new(iw, ih),
            )
        };
        let bg = if item.active.unwrap_or(false) {
            Color32::WHITE
        } else {
            ctx.token(item.color)
        };
        let id = ui.id().with((w.id.as_str(), item.id.as_str()));
        let resp = ui.interact(r, id, egui::Sense::click());
        if resp.clicked() {
            crate::sound::play(lcars::SoundEvent::CardTap);
            if let Some(v) = view_for_label(&item.label) {
                outcome.nav = LayoutNav::View(v);
            }
        }
        let draw_r = if resp.is_pointer_button_down_on() {
            r.shrink(1.0 * s)
        } else {
            r
        };
        path_fill(p, rr_path(draw_r, nw, ne, se, sw), bg);
        if resp.hovered() {
            p.rect_stroke(
                r,
                (nw + ne + se + sw) / 4.0,
                egui::Stroke::new(1.0 * s, alpha(Color32::WHITE, 0.35)),
                egui::StrokeKind::Middle,
            );
        }
        text_mono(
            p,
            Pos2::new(r.min.x + 12.0 * s, r.max.y - 6.0 * s),
            Align2::LEFT_BOTTOM,
            &item.code,
            t.sublabel * s,
            alpha(ctx.pal.text_on_block, 0.75),
        );
        text_bold(
            p,
            Pos2::new(r.max.x - 12.0 * s, r.max.y - 6.0 * s),
            Align2::RIGHT_BOTTOM,
            &truncate(&item.label, r.width() - 24.0 * s, t.label * s),
            t.label * s,
            ctx.pal.text_on_block,
        );
    }
}

/// A slider: 20 segments, filled in primary (top fifth in secondary),
/// value at the right (Studio `slider`). Paint only — interaction
/// lives in `draw_wired_slider` (Phase 4 #25). A slider with a live
/// binding shows the bound value; a wired slider shows the staged /
/// config value via `w.value` (see `draw_wired_slider`).
pub(crate) fn draw_slider(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    draw_slider_value(p, ctx, w, rect, None)
}

/// `draw_slider` with a staged-value override (no Widget clone).
pub(crate) fn draw_slider_value(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    value_override: Option<f64>,
) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let secondary = ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent));
    path_fill(
        p,
        rr_path(
            rect,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
        ),
        PANEL_BG2,
    );
    p.rect_stroke(
        rect,
        rect.height() / 2.0,
        egui::Stroke::new((2.0 * s).max(1.0), primary),
        egui::StrokeKind::Middle,
    );
    let live = ctx.live(w.binding.as_ref());
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let authored = value_override.or(w.value).unwrap_or(50.0);
    let value = if live.unavailable {
        min
    } else {
        live.numeric.unwrap_or(authored)
    };
    let (value_text, unit) = if live.unavailable {
        ("—".to_string(), String::new())
    } else if let Some(t) = &live.text {
        (t.clone(), String::new())
    } else {
        (
            static_number(authored, w.binding.as_ref()),
            w.binding
                .as_ref()
                .and_then(|b| b.unit.clone())
                .or_else(|| w.unit.clone())
                .unwrap_or_default(),
        )
    };
    let pct = ((value - min) / (max - min).max(1e-9)).clamp(0.0, 1.0);
    let label_size = t.label * s;
    let value_size = t.value * s;
    text_bold(
        p,
        Pos2::new(rect.min.x + 12.0 * s, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, rect.width() * 0.3, label_size),
        label_size,
        primary,
    );
    let track = slider_track(rect, &value_text, &unit, value_size, s);
    let segments = 20;
    let filled = (pct * segments as f64).round() as usize;
    let seg_gap = 4.0 * s;
    let seg_w = (track.width() - seg_gap * (segments as f32 - 1.0)) / segments as f32;
    for i in 0..segments {
        let r = Rect::from_min_size(
            Pos2::new(track.min.x + i as f32 * (seg_w + seg_gap), track.min.y),
            Vec2::new(seg_w, track.height()),
        );
        let c = if i < filled {
            if i > segments * 4 / 5 {
                secondary
            } else {
                primary
            }
        } else {
            TRACK_BG
        };
        p.rect_filled(r, 2.0 * s, c);
    }
    text_mono(
        p,
        Pos2::new(rect.max.x - 12.0 * s, rect.center().y),
        Align2::RIGHT_CENTER,
        &if unit.is_empty() {
            value_text.clone()
        } else {
            format!("{value_text} {unit}")
        },
        value_size,
        status_color(&ctx.pal, secondary, live.status),
    );
}

/// A toggle: pill panel, label left, ON/OFF pill right (Studio
/// `toggle`). Paint only — interaction lives in `draw_wired_toggle`
/// (Phase 4 #25).
pub(crate) fn draw_toggle(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    draw_toggle_active(p, ctx, w, rect, w.active.unwrap_or(false))
}

/// `draw_toggle` with a staged-state override (no Widget clone).
pub(crate) fn draw_toggle_active(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect, active: bool) {
    let s = ctx.s;
    let t = typo(w);
    let active_color = if active {
        ctx.token(w.secondary_color.unwrap_or(ColorToken::Accent))
    } else {
        ctx.token(w.color)
    };
    path_fill(
        p,
        rr_path(
            rect,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
            rect.height() / 2.0,
        ),
        PANEL_BG2,
    );
    p.rect_stroke(
        rect,
        rect.height() / 2.0,
        egui::Stroke::new((2.0 * s).max(1.0), active_color),
        egui::StrokeKind::Middle,
    );
    text_bold(
        p,
        Pos2::new(rect.min.x + 16.0 * s, rect.center().y),
        Align2::LEFT_CENTER,
        &truncate(&w.label, rect.width() * 0.55, t.label * s),
        t.label * s,
        active_color,
    );
    let pill_label = if active {
        w.on_label.clone().unwrap_or_else(|| "ONLINE".to_string())
    } else {
        w.off_label.clone().unwrap_or_else(|| "STANDBY".to_string())
    };
    let pill_w = pill_label.chars().count() as f32 * t.sublabel * s * CHAR_W + 24.0 * s;
    let pill = Rect::from_min_size(
        Pos2::new(rect.max.x - pill_w - 6.0 * s, rect.center().y - 11.0 * s),
        Vec2::new(pill_w, 22.0 * s),
    );
    path_fill(
        p,
        rr_path(
            pill,
            pill.height() / 2.0,
            pill.height() / 2.0,
            pill.height() / 2.0,
            pill.height() / 2.0,
        ),
        active_color,
    );
    text_bold(
        p,
        pill.center(),
        Align2::CENTER_CENTER,
        &pill_label,
        t.sublabel * s,
        ctx.pal.text_on_block,
    );
}

/// The segment track rect a slider paints into, given its value
/// text. Shared by `draw_slider` and the drag math in
/// `draw_wired_slider` so a drag maps pointer-x to a value over
/// exactly the painted track.
pub(crate) fn slider_track(
    rect: Rect,
    value_text: &str,
    unit: &str,
    value_size: f32,
    s: f32,
) -> Rect {
    let value_w = (value_text.len() + unit.len()) as f32 * value_size * CHAR_W + 42.0 * s;
    Rect::from_min_max(
        Pos2::new(rect.min.x + rect.width() * 0.32, rect.center().y - 10.0 * s),
        Pos2::new(rect.max.x - value_w, rect.center().y + 10.0 * s),
    )
}

/// A button with an `action`: tap fires the action (the app applies
/// its safety gate — GEN commands and OTA rollback ask twice, never
/// a bare tap). An armed GEN button relabels itself `CONFIRM …?`.
/// A button with no action stays static and is noted.
pub(crate) fn draw_wired_button(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
    flatside: bool,
) {
    let Some(action) = w.action.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): button has no action — static",
            w.id, w.label
        ));
        if flatside {
            draw_flatside_button(p, ctx, w, rect);
        } else {
            draw_button(p, ctx, w, rect);
        }
        return;
    };
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::click());
    if resp.clicked() {
        crate::sound::play(lcars::SoundEvent::CardTap);
        match action {
            "save" => outcome.controls.push(ControlAction::Save),
            "ota:rollback" => outcome.controls.push(ControlAction::OtaRollback),
            a if a.starts_with("ags:") => outcome.controls.push(ControlAction::Ags {
                command: a["ags:".len()..].to_string(),
            }),
            _ => {}
        }
    }
    let confirm;
    let label: &str = match ctx.data.armed_ags {
        Some(armed) if action.strip_prefix("ags:") == Some(armed) => {
            confirm = format!("CONFIRM {}?", w.label);
            &confirm
        }
        _ => &w.label,
    };
    if flatside {
        draw_flatside_button_label(p, ctx, w, rect, label);
    } else {
        draw_button_label(p, ctx, w, rect, label);
    }
}

/// A toggle with a `configPath`: tap flips the staged value (the
/// page SAVE button writes it to the daemon). It paints the staged
/// value when one exists, else the live config value, else the
/// authored value. A toggle with no path stays static and is noted.
pub(crate) fn draw_wired_toggle(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let Some(path) = w.config_path.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): toggle has no configPath — static",
            w.id, w.label
        ));
        draw_toggle(p, ctx, w, rect);
        return;
    };
    let current = ctx.control_bool(w).unwrap_or(w.active.unwrap_or(false));
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::click());
    if resp.clicked() {
        crate::sound::play(lcars::SoundEvent::CardTap);
        outcome.controls.push(ControlAction::Stage {
            path: path.to_string(),
            value: Value::Bool(!current),
        });
    }
    draw_toggle_active(p, ctx, w, rect, current);
}

/// A slider with a `configPath`: drag stages a number (the page
/// SAVE button writes it). The drag maps pointer-x over exactly
/// the painted track. Integer-typed config fields step in whole
/// units; others step in tenths. A slider with no path stays
/// static and is noted.
pub(crate) fn draw_wired_slider(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let Some(path) = w.config_path.as_deref() else {
        outcome.notes.push(format!(
            "widget '{}' ({}): slider has no configPath — static",
            w.id, w.label
        ));
        draw_slider(p, ctx, w, rect);
        return;
    };
    let min = w.min.unwrap_or(0.0);
    let max = w.max.unwrap_or(100.0);
    let current = ctx
        .control_num(w)
        .unwrap_or(w.value.unwrap_or(50.0))
        .clamp(min, max);
    // Paint with the resolved value (draw_slider_value falls back
    // to w.value when the widget has no live binding).
    draw_slider_value(p, ctx, w, rect, Some(current));
    let value_size = typo(w).value * ctx.s;
    let unit = w
        .binding
        .as_ref()
        .and_then(|b| b.unit.clone())
        .or_else(|| w.unit.clone())
        .unwrap_or_default();
    let value_text = static_number(current, w.binding.as_ref());
    let track = slider_track(rect, &value_text, &unit, value_size, ctx.s);
    let resp = ui.interact(rect, ui.id().with(w.id.as_str()), egui::Sense::drag());
    if resp.dragged() {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let frac = ((pos.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0);
            let mut v = min + frac as f64 * (max - min);
            if ctx
                .config_value(w)
                .is_some_and(|c| c.is_i64() || c.is_u64())
            {
                v = v.round();
            } else {
                v = (v * 10.0).round() / 10.0;
            }
            if (v - current).abs() > f64::EPSILON {
                outcome.controls.push(ControlAction::Stage {
                    path: path.to_string(),
                    value: Value::from(v),
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Telemetry: readout / hero-readout, bar-graph, gauge, status-list,
// status-strip, line-chart
// ---------------------------------------------------------------------------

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
