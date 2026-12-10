//! Split out of `layout_render.rs` — moved verbatim.

use super::shapes::path_fill;
use super::shapes::rr_path;
use super::text::alpha;
use super::text::text;
use super::text::text_bold;
use super::text::truncate;
use super::text::typo;
use super::text::Typo;
use super::text::CHAR_W;
use super::Ctx;
use crate::layout::AlertBandStyle;
use crate::layout::AlertCondition;
use crate::layout::AlertDisplay;
use crate::layout::Widget;
use crate::lcars::AlertMode;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

/// Condition preset colours: lead (flash) + trail (resting).
pub(crate) fn alert_preset(condition: AlertCondition) -> (Color32, Color32, &'static str) {
    match condition {
        AlertCondition::Red => (
            Color32::from_rgb(0xff, 0xb3, 0x99),
            Color32::from_rgb(0xcc, 0x00, 0x00),
            "CONDITION: RED",
        ),
        AlertCondition::Yellow => (
            Color32::from_rgb(0xf5, 0xf5, 0xdc),
            Color32::from_rgb(0xff, 0xcc, 0x00),
            "CONDITION: YELLOW",
        ),
        AlertCondition::Blue => (
            Color32::from_rgb(0x93, 0xe1, 0xff),
            Color32::from_rgb(0x00, 0x00, 0xff),
            "CONDITION: BLUE",
        ),
        AlertCondition::Green => (
            Color32::from_rgb(0xb8, 0xe0, 0xc1),
            Color32::from_rgb(0x33, 0xcc, 0x99),
            "CONDITION: GREEN",
        ),
        AlertCondition::Gray => (
            Color32::from_rgb(0xdf, 0xe1, 0xe8),
            Color32::from_rgb(0x6d, 0x74, 0x8c),
            "CONDITION: GRAY",
        ),
        AlertCondition::Black => (
            Color32::from_rgb(0x73, 0x73, 0x73),
            Color32::from_rgb(0x00, 0x00, 0x00),
            "CONDITION: BLACK",
        ),
    }
}

pub(crate) fn alert_condition_for_mode(mode: AlertMode) -> AlertCondition {
    match mode {
        AlertMode::Red => AlertCondition::Red,
        AlertMode::Yellow => AlertCondition::Yellow,
        AlertMode::Blue => AlertCondition::Blue,
        AlertMode::Green => AlertCondition::Green,
        AlertMode::Gray => AlertCondition::Gray,
        AlertMode::Black => AlertCondition::Black,
    }
}

pub(crate) fn draw_alert_symbol(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    // Live condition wins over the layout's static one: a fault never
    // shows a green band. With no live data yet, the layout condition
    // stands (it is the demo state).
    let live_condition = if ctx.data.snapshot.is_some() {
        Some(alert_condition_for_mode(ctx.data.alert_mode))
    } else {
        None
    };
    let condition =
        live_condition.unwrap_or_else(|| w.alert_condition.unwrap_or(AlertCondition::Red));
    let (lead, trail, preset_sub) = alert_preset(condition);
    let alert_text = w.alert_text.clone().unwrap_or_else(|| "ALERT".to_string());
    let sub_text = w.sub_text.clone().unwrap_or_else(|| preset_sub.to_string());
    let animated = w.animated.unwrap_or(true);
    let cycle_ms = 2000.0 / w.alert_speed.unwrap_or(1.0) as f32;
    let caption_h = if w.label.is_empty() {
        0.0
    } else {
        (t.sublabel * s * 1.6 + 4.0 * s).round()
    };
    if !w.label.is_empty() {
        text_bold(
            p,
            Pos2::new(rect.center().x, rect.max.y - caption_h / 2.0),
            Align2::CENTER_CENTER,
            &truncate(&w.label, rect.width() - 8.0 * s, t.sublabel * s),
            t.sublabel * s,
            ctx.token(w.color),
        );
    }
    let area = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.max.y - caption_h));
    if w.alert_display.unwrap_or(AlertDisplay::Symbol) == AlertDisplay::Band {
        draw_alert_band(
            p,
            ctx,
            w,
            area,
            lead,
            trail,
            &alert_text,
            &sub_text,
            animated,
            cycle_ms,
        );
    } else {
        draw_alert_emblem(
            p,
            ctx,
            area,
            lead,
            trail,
            &alert_text,
            &sub_text,
            animated,
            cycle_ms,
            t,
        );
    }
}

/// Band display (Studio alertBand.ts): dashes 8 px wide on a 20 px
/// pitch running outward from a centred emblem; the flash travels
/// outward on the 2000 ms cycle, swelling the dash as it passes
/// (`sweep`), or only the colour travels (`crawl`). The emblem is a
/// simplified rounded panel with the alert texts — the Studio's
/// starfleet-emblem SVG is not reproduced here.
pub(crate) fn draw_alert_band(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    area: Rect,
    lead: Color32,
    trail: Color32,
    alert_text: &str,
    sub_text: &str,
    animated: bool,
    cycle_ms: f32,
) {
    let s = ctx.s;
    let t = typo(w);
    let row_h = area.height();
    let single_row_h = 44.0 * s; // one grid row, like a 1-row pill button
    let dash_h = single_row_h.min(row_h);
    let dash_y = area.min.y + (row_h - dash_h) / 2.0;
    let is_crawl = w.alert_band_style == Some(AlertBandStyle::Crawl);
    let grow = if is_crawl {
        1.0
    } else {
        // Capped so the swollen dash still fits the band (in a 1-row
        // band the dash already fills it, so the effective grow is 1).
        let g = w.alert_band_grow.unwrap_or(2.0) as f32;
        (row_h / dash_h).min(g).max(1.0)
    };
    // Emblem: centred, ~3× the dash height wide.
    let emblem_w = (dash_h * 3.0).min(area.width() * 0.4);
    let emblem_h = dash_h * 1.6;
    let emblem_x = area.center().x - emblem_w / 2.0;
    let emblem_y = area.center().y - emblem_h / 2.0;
    let dash_w = 8.0 * s;
    let pitch = 20.0 * s;
    let pad = 8.0 * s;
    // Dashes per side.
    let mut dashes: Vec<(f32, usize)> = Vec::new(); // (x, index from emblem)
    let mut i = 0;
    loop {
        let x = emblem_x - pad - dash_w - i as f32 * pitch;
        if x < area.min.x {
            break;
        }
        dashes.push((x, i));
        i += 1;
    }
    let per_side = i;
    for j in 0..per_side {
        let x = emblem_x + emblem_w + pad + j as f32 * pitch;
        if x + dash_w > area.max.x {
            break;
        }
        dashes.push((x, j));
    }
    let cycle_s = cycle_ms / 1000.0;
    for (x, idx) in dashes {
        // The flash crosses the whole side in one cycle: the dash
        // nearest the emblem flashes first.
        let delay = if per_side > 0 {
            idx as f32 / per_side as f32 * cycle_s
        } else {
            0.0
        };
        let phase = if animated {
            ((ctx.data.time - delay).rem_euclid(cycle_s)) / cycle_s
        } else {
            1.0
        };
        // Flash is a short pulse at the start of the dash's phase.
        let flash = if phase < 0.25 {
            1.0 - phase / 0.25
        } else {
            0.0
        };
        let h = dash_h * (1.0 + (grow - 1.0) * flash);
        let y = dash_y + (dash_h - h) / 2.0;
        let c = if flash > 0.0 {
            Color32::from_rgb(
                (trail.r() as f32 + (lead.r() as f32 - trail.r() as f32) * flash) as u8,
                (trail.g() as f32 + (lead.g() as f32 - trail.g() as f32) * flash) as u8,
                (trail.b() as f32 + (lead.b() as f32 - trail.b() as f32) * flash) as u8,
            )
        } else {
            trail
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(x, y), Vec2::new(dash_w, h)),
            2.0 * s,
            c,
        );
    }
    // Emblem panel with the alert texts.
    let emblem = Rect::from_min_size(Pos2::new(emblem_x, emblem_y), Vec2::new(emblem_w, emblem_h));
    path_fill(
        p,
        rr_path(emblem, 8.0 * s, 8.0 * s, 8.0 * s, 8.0 * s),
        alpha(trail, 0.25),
    );
    p.rect_stroke(
        emblem,
        8.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), trail),
        egui::StrokeKind::Middle,
    );
    let alert_size =
        (t.label * s).min(emblem_w / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
    text_bold(
        p,
        Pos2::new(emblem.center().x, emblem.center().y - 2.0 * s),
        Align2::CENTER_BOTTOM,
        alert_text,
        alert_size.max(8.0 * s),
        lead,
    );
    text(
        p,
        Pos2::new(emblem.center().x, emblem.center().y + 2.0 * s),
        Align2::CENTER_TOP,
        sub_text,
        (t.sublabel * s * 0.8).max(7.0 * s),
        ctx.pal.text_on_dark,
    );
}

/// Symbol display: a shield-ish rounded panel with the alert texts
/// and a travelling sweep highlight (simplified from the Studio's
/// emblem SVG — same colours, same cycle).
pub(crate) fn draw_alert_emblem(
    p: &Painter,
    ctx: &Ctx,
    area: Rect,
    lead: Color32,
    trail: Color32,
    alert_text: &str,
    sub_text: &str,
    animated: bool,
    cycle_ms: f32,
    t: Typo,
) {
    let s = ctx.s;
    let w = area.width().min(area.height() * 1.6);
    let emblem = Rect::from_center_size(area.center(), Vec2::new(w, area.height().min(w * 0.75)));
    path_fill(
        p,
        rr_path(emblem, 14.0 * s, 14.0 * s, 14.0 * s, 14.0 * s),
        alpha(trail, 0.2),
    );
    p.rect_stroke(
        emblem,
        14.0 * s,
        egui::Stroke::new((3.0 * s).max(1.0), trail),
        egui::StrokeKind::Middle,
    );
    if animated {
        // Sweep highlight travelling across the emblem on the cycle.
        let phase = (ctx.data.time / (cycle_ms / 1000.0)).rem_euclid(1.0);
        let x = emblem.min.x + phase * emblem.width();
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(x - 6.0 * s, emblem.min.y),
                Vec2::new(12.0 * s, emblem.height()),
            ),
            0.0,
            alpha(lead, 0.35),
        );
    }
    let alert_size = (t.label * s * 1.4)
        .min(emblem.width() / (alert_text.chars().count() as f32 * CHAR_W + 0.5));
    text_bold(
        p,
        Pos2::new(emblem.center().x, emblem.center().y - 2.0 * s),
        Align2::CENTER_BOTTOM,
        alert_text,
        alert_size.max(10.0 * s),
        lead,
    );
    text(
        p,
        Pos2::new(emblem.center().x, emblem.center().y + 2.0 * s),
        Align2::CENTER_TOP,
        sub_text,
        t.sublabel * s,
        ctx.pal.text_on_dark,
    );
}

// ---------------------------------------------------------------------------
// Group, text blocks, clock, bullet list, flow-line overlay
// ---------------------------------------------------------------------------
