//! Split from `power_flow.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::header_strip;
use super::super::shapes::path_fill;
use super::super::shapes::rr_path;
use super::super::text::alpha;
use super::super::text::text;
use super::super::text::text_bold;
use super::super::text::text_mono;
use super::super::text::truncate;
use super::super::text::typo;
use super::super::theme::PANEL_BG;
use super::super::Ctx;
#[allow(unused_imports)]
use super::*;
use crate::layout;
use crate::layout::BindingStatus;
use crate::layout::PowerFlowNode;
use crate::layout::PowerFlowNodeKind;
use crate::layout::PowerFlowNodeState;
use crate::layout::Widget;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

pub(crate) fn draw_power_node(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    pn: &PlacedNode,
    strings: &[Option<f64>],
    packs: &[Option<f64>],
    value_size: f32,
    sublabel_size: f32,
    label_size: f32,
) {
    let s = ctx.s;
    let node = &pn.node;
    let rect = pn.rect;
    let kind_c = ctx.token(kind_color(node.kind));
    let fault = pn.state == PowerFlowNodeState::Fault;
    let border = if fault { ctx.pal.alert } else { kind_c };
    let header_h = 24.0 * s;
    let dim = if node.state == PowerFlowNodeState::Idle {
        0.7
    } else {
        1.0
    };
    let fill = alpha(PANEL_BG, dim);
    let border_c = alpha(border, dim);
    path_fill(
        p,
        rr_path(rect, 10.0 * s, 10.0 * s, 10.0 * s, 10.0 * s),
        fill,
    );
    p.rect_stroke(
        rect,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), border_c),
        egui::StrokeKind::Middle,
    );
    // Header strip in the kind colour, label in text-on-block.
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header_h));
    header_strip(p, header, 10.0 * s, alpha(border, dim));
    text_bold(
        p,
        Pos2::new(rect.min.x + 8.0 * s, header.center().y),
        Align2::LEFT_CENTER,
        &truncate(&node.label, rect.width() - 16.0 * s, label_size),
        label_size,
        alpha(ctx.pal.text_on_block, dim),
    );
    let mut y = rect.min.y + header_h;
    // Inverter pictogram (wall-mount box + display + LEDs).
    if node.kind == PowerFlowNodeKind::Inverter {
        let icon_w = 44.0 * s;
        let icon_h = 26.0 * s;
        let icon = Rect::from_min_size(
            Pos2::new(rect.center().x - icon_w / 2.0, y + 3.0 * s),
            Vec2::new(icon_w, icon_h),
        );
        p.rect_stroke(
            icon,
            3.0 * s,
            egui::Stroke::new((1.5 * s).max(1.0), alpha(kind_c, dim)),
            egui::StrokeKind::Middle,
        );
        p.rect_filled(
            Rect::from_center_size(
                Pos2::new(icon.center().x, icon.min.y + 7.5 * s),
                Vec2::new(16.0 * s, 7.0 * s),
            ),
            1.0 * s,
            alpha(kind_c, dim * 0.3),
        );
        y += 30.0 * s + 6.0 * s;
    }
    // Big value. The Studio's `valueY` is an SVG *baseline*
    // (`contentY + value*0.95`); egui anchors CENTER_TOP, so the
    // value's top sits at the cursor and its line occupies
    // `value_size * 1.15` — the old code added the 0.95 offset on top
    // of a TOP anchor, pushing the value into the secondary line.
    let value_text = if pn.unavailable {
        "—".to_string()
    } else {
        format_power(pn.value_w)
    };
    text_bold(
        p,
        Pos2::new(rect.center().x, y),
        Align2::CENTER_TOP,
        &value_text,
        value_size,
        alpha(if fault { ctx.pal.alert } else { kind_c }, dim),
    );
    let mut after = y + value_size * 1.15;
    if !pn.secondary.is_empty() {
        text_mono(
            p,
            Pos2::new(rect.center().x, after),
            Align2::CENTER_TOP,
            &pn.secondary,
            sublabel_size,
            alpha(ctx.pal.text_on_dark, dim),
        );
        after += sublabel_size * 1.5;
    }
    // Spec lines wrap to the box width: the diagram path already
    // wrapped them when it sized the box, and wrapping again here is
    // a no-op for those; the standalone power-node path wraps them
    // here so they never run past the box edges.
    let spec_lines = wrap_spec_lines(
        &if pn.spec_lines.is_empty() {
            inverter_spec_lines(node.model.as_deref(), node.sublabel.as_deref())
        } else {
            pn.spec_lines.clone()
        },
        rect.width() - 16.0 * s,
        sublabel_size,
    );
    for line in spec_lines {
        text_mono(
            p,
            Pos2::new(rect.center().x, after),
            Align2::CENTER_TOP,
            &line,
            sublabel_size,
            alpha(ctx.pal.text_on_dark, dim),
        );
        after += sublabel_size * 1.5;
    }
    // Solar string bars.
    if node.kind == PowerFlowNodeKind::Solar {
        let visible: Vec<(usize, Option<f64>)> = strings
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                !(w.hidden_strings
                    .as_deref()
                    .unwrap_or(&[])
                    .contains(&(*i as u32)))
                    && w.string_graphs.unwrap_or(true)
            })
            .map(|(i, v)| (i, *v))
            .collect();
        let string_max = visible
            .iter()
            .filter_map(|(_, v)| *v)
            .fold(0.0f64, f64::max);
        let mut row_y = after + 4.0 * s;
        for (i, v) in &visible {
            let track_x = rect.min.x + 34.0 * s;
            let track_w = (rect.width() - 34.0 * s - 62.0 * s).max(0.0);
            text_mono(
                p,
                Pos2::new(rect.min.x + 8.0 * s, row_y + 10.0 * s),
                Align2::LEFT_CENTER,
                &format!("S{}", i + 1),
                10.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            let track = Rect::from_min_size(
                Pos2::new(track_x, row_y + 3.0 * s),
                Vec2::new(track_w, 5.0 * s),
            );
            p.rect_filled(track, 2.5 * s, alpha(Color32::WHITE, 0.08 * dim));
            if let Some(v) = v {
                if string_max > 0.0 {
                    let fill_w = track_w * (*v as f32 / string_max as f32);
                    p.rect_filled(
                        Rect::from_min_size(track.min, Vec2::new(fill_w, 5.0 * s)),
                        2.5 * s,
                        alpha(kind_c, dim),
                    );
                }
            }
            text_mono(
                p,
                Pos2::new(rect.max.x - 8.0 * s, row_y + 10.0 * s),
                Align2::RIGHT_CENTER,
                &match v {
                    Some(v) => format_power(*v),
                    None => "—".to_string(),
                },
                10.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            row_y += 13.0 * s;
        }
    }
    // Per-pack SoC sub-gauges inside the battery bank: one little
    // vertical gauge per pack — pack number above, fill bar, % below.
    // Same 10 px annotation size as the solar string bars; stale
    // packs render an empty bar with `—`. No packs → no strip.
    if node.kind == PowerFlowNodeKind::Battery && !packs.is_empty() {
        let n = packs.len() as f32;
        let strip_x = rect.min.x + 8.0 * s;
        let strip_w = rect.width() - 16.0 * s;
        let cell_w = strip_w / n;
        let gy = after + 4.0 * s;
        for (i, v) in packs.iter().enumerate() {
            let cx = strip_x + cell_w * (i as f32 + 0.5);
            text_mono(
                p,
                Pos2::new(cx, gy),
                Align2::CENTER_TOP,
                &format!("{:02}", i + 1),
                9.0 * s,
                alpha(ctx.pal.text_on_dark, dim),
            );
            let bar_w = (10.0 * s).min(cell_w - 4.0 * s);
            let bar = Rect::from_min_size(
                Pos2::new(cx - bar_w / 2.0, gy + 13.0 * s),
                Vec2::new(bar_w, 16.0 * s),
            );
            p.rect_filled(bar, 2.0 * s, alpha(Color32::WHITE, 0.08 * dim));
            if let Some(v) = v {
                let fill_h = bar.height() * (*v as f32 / 100.0).clamp(0.0, 1.0);
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(bar.min.x, bar.max.y - fill_h),
                        Vec2::new(bar.width(), fill_h),
                    ),
                    2.0 * s,
                    alpha(kind_c, dim),
                );
            }
            text_bold(
                p,
                Pos2::new(cx, gy + 31.0 * s),
                Align2::CENTER_TOP,
                // Bare number, no "%": at ~21 px per cell the sign
                // leaves no gap and the row reads as one long string.
                // The node already shows "% SoC" as its secondary.
                &match v {
                    Some(v) => format!("{v:.0}"),
                    None => "—".to_string(),
                },
                10.0 * s,
                alpha(kind_c, dim),
            );
        }
    }
    // State line pinned to the bottom.
    text(
        p,
        Pos2::new(rect.center().x, rect.max.y - 8.0 * s),
        Align2::CENTER_BOTTOM,
        &fit_state_line(
            node.sublabel.as_deref(),
            pn.state,
            rect.width() - 16.0 * s,
            (sublabel_size - 2.0 * s).max(9.0 * s),
        ),
        (sublabel_size - 2.0 * s).max(9.0 * s),
        alpha(
            if fault {
                ctx.pal.alert
            } else {
                ctx.pal.text_on_dark
            },
            dim,
        ),
    );
}

/// A standalone power node: the same box as a diagram node, centred
/// in its own cell (power-node widget; none in the shipped layouts).
pub(crate) fn draw_power_node_widget(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let kind = w.power_node_kind.unwrap_or(PowerFlowNodeKind::Load);
    let state = w.power_node_state.unwrap_or(PowerFlowNodeState::Active);
    let live = ctx.live(w.binding.as_ref());
    let value_w = if live.unavailable {
        0.0
    } else {
        live.raw_numeric.unwrap_or(w.value.unwrap_or(0.0))
    };
    let secondary = format_secondary(
        w.power_node_secondary_value
            .or_else(|| if live.unavailable { None } else { None }),
        w.power_node_secondary_unit.as_deref(),
    );
    let spec = w.power_node_spec_lines.clone().unwrap_or_else(|| {
        inverter_spec_lines(w.power_node_model.as_deref(), w.sublabel.as_deref())
    });
    let node = PowerFlowNode {
        id: w.id.clone(),
        label: w.label.clone(),
        sublabel: w.sublabel.clone(),
        kind,
        value: w.value.unwrap_or(0.0),
        unit: w.unit.clone(),
        secondary_value: w.power_node_secondary_value,
        secondary_unit: w.power_node_secondary_unit.clone(),
        state,
        binding: w.binding.clone().map(layout::NodeBinding::Structured),
        model: w.power_node_model.clone(),
        x: 0.5,
        y: 0.5,
    };
    let pn = PlacedNode {
        node,
        value_w,
        secondary,
        state: if live.status == BindingStatus::Alert {
            PowerFlowNodeState::Fault
        } else {
            state
        },
        unavailable: live.unavailable,
        spec_lines: spec,
        rect,
    };
    let strings: Vec<Option<f64>> = if w
        .power_node_show_strings
        .unwrap_or(kind == PowerFlowNodeKind::Solar)
    {
        solar_strings(ctx, w)
    } else {
        Vec::new()
    };
    draw_power_node(
        p,
        ctx,
        w,
        &pn,
        &strings,
        &[],
        t.value * s,
        t.sublabel * s,
        t.label * s,
    );
}

// ---------------------------------------------------------------------------
// Alert symbol (Studio alertSymbol.ts + alertBand.ts)
// ---------------------------------------------------------------------------
