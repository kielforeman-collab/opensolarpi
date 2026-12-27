//! Split from `widgets.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::path_fill;
use super::super::shapes::rr_path;
use super::super::static_number;
use super::super::text::alpha;
use super::super::text::text_bold;
use super::super::text::text_mono;
use super::super::text::truncate;
use super::super::text::typo;
use super::super::theme::status_color;
use super::super::theme::PANEL_BG2;
use super::super::theme::TRACK_BG;
use super::super::view_for_label;
use super::super::Ctx;
use super::super::DrawOutcome;
use super::super::LayoutNav;
#[allow(unused_imports)]
use super::*;
use crate::layout;
use crate::layout::ColorToken;
use crate::layout::Widget;
use crate::lcars;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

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
