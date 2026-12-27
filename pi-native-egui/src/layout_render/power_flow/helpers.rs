//! Split from `power_flow.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::super::text::text;
use super::super::text::CHAR_W;
use super::super::Ctx;
#[allow(unused_imports)]
use super::*;
use crate::layout;
use crate::layout::ColorToken;
use crate::layout::PowerFlowNode;
use crate::layout::PowerFlowNodeKind;
use crate::layout::PowerFlowNodeState;
use crate::layout::Widget;
use egui::Rect;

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
    pub(crate) node: PowerFlowNode,
    pub(crate) value_w: f64,
    pub(crate) secondary: String,
    pub(crate) state: PowerFlowNodeState,
    pub(crate) unavailable: bool,
    /// Explicit spec lines (power-node widgets); empty = derive from
    /// the model, exactly like the Studio.
    pub(crate) spec_lines: Vec<String>,
    pub(crate) rect: Rect,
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
