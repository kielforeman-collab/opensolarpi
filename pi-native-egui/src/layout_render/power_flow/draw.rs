//! Split from `power_flow.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::shapes::path_fill;
use super::super::text::alpha;
use super::super::text::text_mono;
use super::super::text::typo;
use super::super::text::CHAR_W;
use super::super::Ctx;
#[allow(unused_imports)]
use super::*;
use crate::layout;
use crate::layout::BindingFormat;
use crate::layout::BindingStatus;
use crate::layout::PowerFlowNodeKind;
use crate::layout::PowerFlowNodeState;
use crate::layout::Widget;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;

pub(crate) fn draw_power_flow(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let value_size = t.value * s;
    let sublabel_size = t.sublabel * s;
    let label_size = t.label * s;
    let nodes = w.nodes.as_deref().unwrap_or(&[]);
    let edges = w.edges.as_deref().unwrap_or(&[]);
    let strings = solar_strings(ctx, w);
    let packs = pack_soc(ctx);
    // Box height counts every visible string row (Studio:
    // `solarStringBars` = visible, non-hidden strings). Stale rows
    // render `—` inside the box; counting only live values would
    // shrink the solar box when the snapshot goes stale.
    let visible_strings = if w.string_graphs.unwrap_or(true) {
        strings
            .len()
            .saturating_sub(w.hidden_strings.as_deref().unwrap_or(&[]).len())
    } else {
        0
    };

    // Effective nodes: live bindings replace values; a percent-bound
    // battery node resolves into its SoC secondary; a threshold
    // breach renders the node as a fault; unavailable → `—` and 0 W
    // into the flow math so edges dim instead of freezing.
    let mut placed: Vec<PlacedNode> = Vec::new();
    let box_w =
        ((rect.width() * 0.27).round().clamp(140.0 * s, 230.0 * s)).min(rect.width() - 4.0 * s);
    for node in nodes {
        let live = node
            .binding
            .as_ref()
            .map(|b| ctx.live(Some(&b.as_binding())));
        let (mut value_w, mut secondary, mut state, mut unavailable) = (
            node.value,
            format_secondary(node.secondary_value, node.secondary_unit.as_deref()),
            node.state,
            false,
        );
        if let Some(lv) = &live {
            if lv.unavailable {
                value_w = 0.0;
                unavailable = true;
            } else {
                let is_percent = node
                    .binding
                    .as_ref()
                    .map(|b| {
                        let bb = b.as_binding();
                        bb.format == Some(BindingFormat::Percent)
                    })
                    .unwrap_or(false);
                if lv.status == BindingStatus::Alert {
                    state = PowerFlowNodeState::Fault;
                }
                if node.kind == PowerFlowNodeKind::Battery && is_percent {
                    if let Some(d) = lv.numeric {
                        secondary = format_secondary(Some(d), Some("%"));
                    }
                } else if let Some(raw) = lv.raw_numeric {
                    value_w = raw;
                }
            }
        }
        let string_bars = if node.kind == PowerFlowNodeKind::Solar {
            visible_strings
        } else {
            0
        };
        // Per-pack sub-gauges live inside the battery node only; the
        // strip is drawn when the snapshot carries a packs array.
        let pack_gauges = if node.kind == PowerFlowNodeKind::Battery {
            packs.len()
        } else {
            0
        };
        // Inverter spec lines wrap to fit the box width and the box
        // grows taller for them; the wrapped lines are stored so the
        // draw step renders exactly the lines the height counted.
        let spec_lines = if node.kind == PowerFlowNodeKind::Inverter {
            wrap_spec_lines(
                &inverter_spec_lines(node.model.as_deref(), node.sublabel.as_deref()),
                box_w - 16.0 * s,
                sublabel_size,
            )
        } else {
            Vec::new()
        };
        let box_h = node_box_height(
            node.kind,
            spec_lines.len(),
            value_size,
            sublabel_size,
            string_bars,
            pack_gauges,
            s,
        );
        let cx = (node.x as f32 * rect.width())
            .clamp(box_w / 2.0 + 2.0 * s, rect.width() - box_w / 2.0 - 2.0 * s)
            + rect.min.x;
        let cy = (node.y as f32 * rect.height())
            .clamp(box_h / 2.0 + 2.0 * s, rect.height() - box_h / 2.0 - 2.0 * s)
            + rect.min.y;
        placed.push(PlacedNode {
            node: node.clone(),
            value_w,
            secondary,
            state,
            unavailable,
            spec_lines,
            rect: Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(box_w, box_h)),
        });
    }

    // Breathing room between stacked nodes (grid gap, 6 px): the
    // solar box is tall (string bars) and its anchor y=0.22 clamps
    // it down to the top of the diagram, leaving ~3 px to the
    // generator below — the two boxes butt up against each other.
    // Nudge x-overlapping boxes apart to one grid gap, the same
    // spacing every widget on the screens already uses.
    {
        let mut rects: Vec<Rect> = placed.iter().map(|n| n.rect).collect();
        enforce_vertical_gaps(&mut rects, rect, 6.0 * s, 2.0 * s);
        for (n, r) in placed.iter_mut().zip(rects) {
            n.rect = r;
        }
    }

    // Edges under the nodes: orthogonal L-shaped routes between the
    // facing sides, animated dashes in the kind colour + alt colour.
    for edge in edges {
        let Some(a) = placed.iter().find(|n| n.node.id == edge.from) else {
            continue;
        };
        let Some(b) = placed.iter().find(|n| n.node.id == edge.to) else {
            continue;
        };
        draw_power_edge(p, ctx, w, edge, a, b);
    }
    for pn in &placed {
        draw_power_node(
            p,
            ctx,
            w,
            pn,
            &strings,
            &packs,
            value_size,
            sublabel_size,
            label_size,
        );
    }
    // Edge labels on top.
    for edge in edges {
        let Some(a) = placed.iter().find(|n| n.node.id == edge.from) else {
            continue;
        };
        let Some(b) = placed.iter().find(|n| n.node.id == edge.to) else {
            continue;
        };
        if let Some(label) = &edge.label {
            let mid = route_midpoint(a, b);
            let bg = Rect::from_center_size(
                Pos2::new(mid.x, mid.y - 8.0 * s),
                Vec2::new(
                    label.chars().count() as f32 * sublabel_size * CHAR_W + 10.0 * s,
                    sublabel_size + 4.0 * s,
                ),
            );
            p.rect_filled(bg, 2.0 * s, alpha(ctx.pal.background, 0.85));
            text_mono(
                p,
                bg.center(),
                Align2::CENTER_CENTER,
                label,
                sublabel_size,
                ctx.pal.text_on_dark,
            );
        }
    }
}

/// Enforce a minimum vertical gap between boxes that overlap in x
/// (power-flow nodes stacked in one column): nudge the lower box
/// down and, if it cannot move far enough inside `bounds`, the
/// upper box up. Boxes in different columns never collide.
pub(crate) fn enforce_vertical_gaps(rects: &mut [Rect], bounds: Rect, min_gap: f32, inset: f32) {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|&a, &b| {
        rects[a]
            .center()
            .y
            .partial_cmp(&rects[b].center().y)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    // Every pair, not just adjacent ones in y order: a box stacked
    // under another in the same column is not necessarily adjacent
    // in that order — a box from another column can sit between
    // them in y (solar/generator on Power Flow, with the inverter
    // between them). An adjacent-only pass silently did nothing
    // there. Repeat until stable; n is tiny (<= 6 nodes).
    for _ in 0..rects.len() {
        let mut moved = false;
        for ii in 0..order.len() {
            for jj in ii + 1..order.len() {
                let (a, b) = (order[ii], order[jj]);
                let (ra, rb) = (rects[a], rects[b]);
                if ra.max.x <= rb.min.x || rb.max.x <= ra.min.x {
                    continue;
                }
                let gap = rb.min.y - ra.max.y;
                if gap >= min_gap {
                    continue;
                }
                let mut need = min_gap - gap;
                let down_room = (bounds.max.y - inset - rb.max.y).max(0.0);
                let down = need.min(down_room);
                if down > 0.0 {
                    rects[b] = rb.translate(Vec2::new(0.0, down));
                    moved = true;
                }
                need -= down;
                if need > 0.0 {
                    let up_room = (ra.min.y - bounds.min.y - inset).max(0.0);
                    let up = need.min(up_room);
                    if up > 0.0 {
                        rects[a] = ra.translate(Vec2::new(0.0, -up));
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
}

pub(crate) fn route_midpoint(a: &PlacedNode, b: &PlacedNode) -> Pos2 {
    Pos2::new(
        (a.rect.center().x + b.rect.center().x) / 2.0,
        (a.rect.center().y + b.rect.center().y) / 2.0,
    )
}

/// Orthogonal route between two node boxes: the dominant axis picks
/// the facing sides (Studio `layoutPowerFlow`); straight when the
/// anchors line up, else an L/Z route through the midpoint.
pub(crate) fn route_points(a: &PlacedNode, b: &PlacedNode) -> (Vec<Pos2>, Pos2, Pos2) {
    let dx = b.rect.center().x - a.rect.center().x;
    let dy = b.rect.center().y - a.rect.center().y;
    let horizontal_first = dx.abs() >= dy.abs();
    let (start, end) = if horizontal_first {
        if dx >= 0.0 {
            (
                Pos2::new(a.rect.max.x, a.rect.center().y),
                Pos2::new(b.rect.min.x, b.rect.center().y),
            )
        } else {
            (
                Pos2::new(a.rect.min.x, a.rect.center().y),
                Pos2::new(b.rect.max.x, b.rect.center().y),
            )
        }
    } else if dy >= 0.0 {
        (
            Pos2::new(a.rect.center().x, a.rect.max.y),
            Pos2::new(b.rect.center().x, b.rect.min.y),
        )
    } else {
        (
            Pos2::new(a.rect.center().x, a.rect.min.y),
            Pos2::new(b.rect.center().x, b.rect.max.y),
        )
    };
    let mut pts = vec![start];
    if horizontal_first {
        if (start.y - end.y).abs() > 1.0 {
            let mid_x = (start.x + end.x) / 2.0;
            pts.push(Pos2::new(mid_x, start.y));
            pts.push(Pos2::new(mid_x, end.y));
        }
    } else if (start.x - end.x).abs() > 1.0 {
        let mid_y = (start.y + end.y) / 2.0;
        pts.push(Pos2::new(start.x, mid_y));
        pts.push(Pos2::new(end.x, mid_y));
    }
    pts.push(end);
    (pts, start, end)
}

/// Draw a dashed polyline: sample the path in small steps and emit
/// dash runs as short line segments, marching by `offset` (the
/// animation phase, in px along the path).
pub(crate) fn draw_dashed_polyline(
    p: &Painter,
    pts: &[Pos2],
    width: f32,
    color: Color32,
    dash: f32,
    gap: f32,
    offset: f32,
) {
    if pts.len() < 2 || width <= 0.0 {
        return;
    }
    let period = dash + gap;
    let step = 2.0f32.max(width / 2.0);
    let flush = |p: &Painter, run: &mut Vec<Pos2>| {
        if run.len() >= 2 {
            p.add(egui::Shape::line(
                std::mem::take(run),
                egui::Stroke::new(width, color),
            ));
        } else {
            run.clear();
        }
    };
    let mut phase = offset.rem_euclid(period);
    let mut run: Vec<Pos2> = Vec::new();
    let mut prev = pts[0];
    run.push(prev);
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        if len <= 0.0 {
            continue;
        }
        let dir = (b - a) / len;
        let mut t = 0.0f32;
        while t < len {
            let adv = step.min(len - t);
            let next = a + dir * (t + adv);
            if phase < dash {
                if run.is_empty() {
                    run.push(prev);
                }
                run.push(next);
            } else if !run.is_empty() {
                flush(p, &mut run);
            }
            phase += adv;
            if phase >= period {
                phase -= period;
            }
            prev = next;
            t += adv;
        }
    }
    flush(p, &mut run);
}

pub(crate) fn draw_power_edge(
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    edge: &layout::PowerFlowEdge,
    a: &PlacedNode,
    b: &PlacedNode,
) {
    let s = ctx.s;
    let watts = a.value_w.max(0.0);
    let idle = watts < POWER_FLOW_IDLE_WATTS;
    let width = flow_edge_width(watts, w.flow_width_extra.unwrap_or(0.0) as f64) * s;
    let kind = a.node.kind;
    let color = ctx.token(kind_color(kind));
    let alt = ctx.token(kind_alt_color(kind));
    let (pts, _start, end) = route_points(a, b);
    let animated = w.animated.unwrap_or(true)
        && edge.animated.unwrap_or(true)
        && !idle
        && flow_edge_duration(watts).is_some();
    let alternate = w.flow_alternate_colors.unwrap_or(true);
    let opacity = if idle { 0.35 } else { 1.0 };
    // Solid base line in the kind colour.
    if pts.len() >= 2 {
        p.add(egui::Shape::line(
            pts.clone(),
            egui::Stroke::new(width, alpha(color, opacity)),
        ));
    }
    if animated {
        let duration = flow_edge_duration(watts).unwrap();
        let (dash, gap, period) = flow_dash_pattern(width);
        let offset = flow_anim_offset(ctx.data.time, duration, period);
        if alternate {
            draw_dashed_polyline(p, &pts, width, alpha(alt, opacity), dash, gap, offset);
        } else {
            draw_dashed_polyline(p, &pts, width, alpha(color, opacity), dash, gap, offset);
        }
    }
    // Arrowhead at the end (default on).
    if w.flow_show_arrow.unwrap_or(true) && pts.len() >= 2 {
        let size = flow_arrow_size(width);
        let n = pts.len();
        let dir = (pts[n - 1] - pts[n - 2]).normalized();
        let tip = end;
        let base = tip - dir * size;
        let perp = Vec2::new(-dir.y, dir.x) * (size * 0.5);
        path_fill(
            p,
            vec![tip, base + perp, base - perp],
            alpha(color, opacity),
        );
    }
}
