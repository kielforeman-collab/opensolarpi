//! Split out of `layout_render.rs` — moved verbatim.

use super::shapes::header_strip;
use super::shapes::path_fill;
use super::shapes::rr_path;
use super::text::alpha;
use super::text::text;
use super::text::text_bold;
use super::text::text_mono;
use super::text::truncate;
use super::text::typo;
use super::text::CHAR_W;
use super::theme::PANEL_BG;
use super::Ctx;
use crate::layout;
use crate::layout::BindingFormat;
use crate::layout::BindingStatus;
use crate::layout::ColorToken;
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

/// One fixed colour token per node kind, everywhere (powerFlow.ts).
pub(crate) fn kind_color(kind: PowerFlowNodeKind) -> ColorToken {
    match kind {
        PowerFlowNodeKind::Solar => ColorToken::Primary,
        PowerFlowNodeKind::Battery => ColorToken::Ice,
        PowerFlowNodeKind::Inverter => ColorToken::Info,
        PowerFlowNodeKind::Generator => ColorToken::Highlight,
        PowerFlowNodeKind::Load => ColorToken::Secondary,
        PowerFlowNodeKind::Grid => ColorToken::Muted,
    }
}

/// Second colour for the animated dashes (powerFlow.ts).
pub(crate) fn kind_alt_color(kind: PowerFlowNodeKind) -> ColorToken {
    match kind {
        PowerFlowNodeKind::Solar => ColorToken::Highlight,
        PowerFlowNodeKind::Battery => ColorToken::Info,
        PowerFlowNodeKind::Inverter => ColorToken::Ice,
        PowerFlowNodeKind::Generator => ColorToken::Primary,
        PowerFlowNodeKind::Load => ColorToken::Accent,
        PowerFlowNodeKind::Grid => ColorToken::Ice,
    }
}

pub(crate) const POWER_FLOW_IDLE_WATTS: f64 = 50.0;

pub(crate) const POWER_FLOW_REFERENCE_WATTS: f64 = 12000.0;

/// Edge pipe thickness: 3 px at rest, 9 px at reference power,
/// sub-linear (square root), plus the widget's flow-width extra.
pub(crate) fn flow_edge_width(watts: f64, extra: f64) -> f32 {
    (3.0 + extra.max(0.0)
        + 6.0
            * (watts.max(0.0) / POWER_FLOW_REFERENCE_WATTS)
                .sqrt()
                .min(1.0)) as f32
}

/// Dash-animation cycle in seconds (0.6 s at reference power, up to
/// 1.5 s slow); idle flows do not animate.
pub(crate) fn flow_edge_duration(watts: f64) -> Option<f32> {
    if watts < POWER_FLOW_IDLE_WATTS {
        return None;
    }
    let t = (watts / POWER_FLOW_REFERENCE_WATTS).sqrt().min(1.0);
    Some((1.5 - 0.9 * t) as f32)
}

/// Dash pattern for a flow line of `width` px (powerFlow.ts): below
/// 6 px it stays 6/6; at 6 px and above the dash tracks the width
/// and the gap is twice the dash, so the animation stays visible.
/// Animation phase for a flow edge (px along the path). The offset
/// must DECREASE as time advances: `draw_dashed_polyline` marches
/// its phase forward along the path, so an increasing offset makes
/// the dashes travel backwards — away from the node the power flows
/// to (the solar edges visibly ran away from the inverter). A
/// decreasing offset moves the pattern forward, from `from` to `to`.
pub(crate) fn flow_anim_offset(time: f32, duration: f32, period: f32) -> f32 {
    (-(time / duration) * period).rem_euclid(period)
}

pub(crate) fn flow_dash_pattern(width: f32) -> (f32, f32, f32) {
    let w = width.round().max(0.0);
    if w < 6.0 {
        (6.0, 6.0, 12.0)
    } else {
        (w, 2.0 * w, 3.0 * w)
    }
}

pub(crate) fn flow_arrow_size(width: f32) -> f32 {
    (14.0 + 3.0 * (width - 9.0).max(0.0)).round()
}

/// Format a power value for a node: below 1 kW whole watts, at/above
/// 1 kW two decimals (powerFlow.ts `formatPower`).
pub(crate) fn format_power(watts: f64) -> String {
    let w = watts.max(0.0);
    if w < 1000.0 {
        format!("{} W", w.round() as i64)
    } else {
        format!("{:.2} kW", w / 1000.0)
    }
}

/// Format a secondary value (e.g. today's kWh) with its unit.
pub(crate) fn format_secondary(value: Option<f64>, unit: Option<&str>) -> String {
    let Some(v) = value else {
        return String::new();
    };
    let num = if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.1}")
    };
    match unit {
        Some(u) if !u.is_empty() => format!("{num} {u}"),
        _ => num,
    }
}

pub(crate) fn state_word(state: PowerFlowNodeState) -> &'static str {
    match state {
        PowerFlowNodeState::Active => "ACTIVE",
        PowerFlowNodeState::Idle => "IDLE",
        PowerFlowNodeState::Standby => "STANDBY",
        PowerFlowNodeState::Fault => "FAULT",
    }
}

/// Fit a "sublabel · STATE" line: the state word is never truncated.
pub(crate) fn fit_state_line(
    sublabel: Option<&str>,
    state: PowerFlowNodeState,
    max_w: f32,
    size: f32,
) -> String {
    let word = state_word(state);
    let Some(sub) = sublabel else {
        return word.to_string();
    };
    let full = format!("{sub} · {word}");
    if full.chars().count() as f32 * size * CHAR_W <= max_w {
        return full;
    }
    let budget =
        ((max_w - (word.chars().count() + 3) as f32 * size * CHAR_W) / (size * CHAR_W)) as usize;
    let budget = budget.saturating_sub(1);
    format!("{}… · {word}", sub.chars().take(budget).collect::<String>())
}

/// Wrap spec lines onto as many lines as they need to fit `max_w` at
/// `size` (mono, `CHAR_W` per char): split at " · " first, then by
/// character if a single segment still does not fit. Never truncates —
/// the inverter box grows taller for the extra lines instead (Kiel).
pub(crate) fn wrap_spec_lines(lines: &[String], max_w: f32, size: f32) -> Vec<String> {
    let char_w = size * CHAR_W;
    let fits = |s: &str| s.chars().count() as f32 * char_w <= max_w;
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if fits(line) {
            out.push(line.clone());
            continue;
        }
        let mut cur = String::new();
        for seg in line.split(" · ") {
            let cand = if cur.is_empty() {
                seg.to_string()
            } else {
                format!("{cur} · {seg}")
            };
            if fits(&cand) {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            // A single segment that still does not fit: hard-split it.
            let mut rest = seg.to_string();
            while !rest.is_empty() && !fits(&rest) {
                let n = ((max_w / char_w).floor() as usize).max(1);
                let take: String = rest.chars().take(n).collect();
                out.push(take);
                rest = rest.chars().skip(n).collect();
            }
            cur = rest;
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

/// The RX-12K nameplate spec lines (powerFlow.ts — the only model
/// with specs; unknown models get none, never invented ones).
pub(crate) fn inverter_spec_lines(model: Option<&str>, sublabel: Option<&str>) -> Vec<String> {
    let key = model
        .or(sublabel)
        .unwrap_or("")
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    if key.contains("rx12k") {
        vec![
            "OUT 11.4 kW · PV MAX 17.1 kW".to_string(),
            "BATT 228 A · 4 MPPT".to_string(),
        ]
    } else {
        Vec::new()
    }
}

/// Extra node height beyond the base box: inverter pictogram + spec
/// lines, solar string bars (powerFlow.ts).
/// Per-pack SoC from the live snapshot (`battery_bank.packs[*].soc_pct`;
/// count = pack count, else none — no packs in the snapshot means no
/// strip, never invented values). Stale/unavailable → Nones, so the
/// sub-gauges show `—` instead of freezing.
pub(crate) fn pack_soc(ctx: &Ctx) -> Vec<Option<f64>> {
    let count = ctx
        .data
        .snapshot
        .and_then(|s| layout::resolve_path(s, "battery_bank.packs"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    (0..count)
        .map(|i| {
            if !ctx.data.fresh {
                return None;
            }
            ctx.data
                .snapshot
                .and_then(|s| layout::resolve_path(s, &format!("battery_bank.packs[{i}].soc_pct")))
                .and_then(|v| v.as_f64())
        })
        .collect()
}

/// Height of the per-pack SoC strip inside a battery node (label +
/// bar + % + gaps, at s = 1); the draw code uses `PACK_STRIP_H * s`.
pub(crate) const PACK_STRIP_H: f32 = 51.0;

pub(crate) fn node_extra_height(
    kind: PowerFlowNodeKind,
    spec_lines: usize,
    sublabel_size: f32,
    string_bars: usize,
    pack_gauges: usize,
    s: f32,
) -> f32 {
    // Every term here is a design px and must be scaled by `s`: the
    // caller passes already-scaled font sizes, but the header, the
    // inverter pictogram, the string rows and the pack strip were
    // added unscaled, so at s > 1 the box was reserved too short and
    // the contents spilled (solar string bars out the bottom of the
    // box, the generator's value into its state line, the pack strip
    // clipped) while the draw code laid them out scaled.
    let mut extra = 0.0;
    if kind == PowerFlowNodeKind::Inverter {
        extra += (30.0 + 6.0) * s;
        if spec_lines > 0 {
            extra += sublabel_size * 1.5 * spec_lines as f32 + 4.0 * s;
        }
    }
    if kind == PowerFlowNodeKind::Solar && string_bars > 0 {
        extra += (string_bars as f32 * 13.0 + 6.0) * s;
    }
    if kind == PowerFlowNodeKind::Battery && pack_gauges > 0 {
        extra += PACK_STRIP_H * s;
    }
    extra
}

pub(crate) fn node_box_height(
    kind: PowerFlowNodeKind,
    spec_lines: usize,
    value_size: f32,
    sublabel_size: f32,
    string_bars: usize,
    pack_gauges: usize,
    s: f32,
) -> f32 {
    let base = (24.0 * s + value_size * 1.15 + sublabel_size * 2.8 + 16.0 * s).round();
    base + node_extra_height(kind, spec_lines, sublabel_size, string_bars, pack_gauges, s)
}

pub(crate) struct PlacedNode {
    node: PowerFlowNode,
    value_w: f64,
    secondary: String,
    state: PowerFlowNodeState,
    unavailable: bool,
    /// Explicit spec lines (power-node widgets); empty = derive from
    /// the model, exactly like the Studio.
    spec_lines: Vec<String>,
    rect: Rect,
}

/// Resolve the per-string solar graphs from the live snapshot
/// (`inverters[0].mppts[*].power_w`; count = MPPT count, else 4).
/// Stale/unavailable → Nones, so the bars show `—`.
pub(crate) fn solar_strings(ctx: &Ctx, w: &Widget) -> Vec<Option<f64>> {
    let enabled = w.string_graphs.unwrap_or(true);
    let hidden: Vec<u32> = w.hidden_strings.clone().unwrap_or_default();
    let count = ctx
        .data
        .snapshot
        .and_then(|s| layout::resolve_path(s, "inverters[0].mppts"))
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .filter(|n| *n > 0)
        .unwrap_or(4);
    (0..count)
        .map(|i| {
            if !enabled || hidden.contains(&(i as u32)) || !ctx.data.fresh {
                return None;
            }
            ctx.data
                .snapshot
                .and_then(|s| layout::resolve_path(s, &format!("inverters[0].mppts[{i}].power_w")))
                .and_then(|v| v.as_f64())
        })
        .collect()
}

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
