//! Split from `widgets.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::panel;
use super::super::shapes::path_fill;
use super::super::shapes::rr_path;
use super::super::static_number;
use super::super::text::text_bold;
use super::super::text::truncate;
use super::super::text::typo;
use super::super::text::CHAR_W;
use super::super::theme::PANEL_BG2;
use super::super::Ctx;
use super::super::DrawOutcome;
#[allow(unused_imports)]
use super::*;
use crate::layout::ColorToken;
use crate::layout::Widget;
use crate::layout_controls::ControlAction;
use crate::lcars;
use egui::Align2;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;
use serde_json::Value;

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
