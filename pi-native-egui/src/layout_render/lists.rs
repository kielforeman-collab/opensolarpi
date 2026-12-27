//! Split out of `layout_render.rs` — moved verbatim.

use super::shapes::panel;
use super::shapes::path_fill;
use super::shapes::rr_path;
use super::text::alpha;
use super::text::text;
use super::text::text_bold;
use super::text::text_mono;
use super::text::truncate;
use super::text::typo;
use super::text::Typo;
use super::text::CHAR_W;
use super::theme::item_status_color;
use super::theme::status_color;
use super::theme::theme_id_for_label;
use super::theme::PANEL_BG;
use super::theme::ROW_LABEL;
use super::theme::SUBLABEL_GRAY;
use super::Ctx;
use super::DrawOutcome;
use super::LayoutNav;
use crate::layout;
use crate::layout::BindingStatus;
use crate::layout::ColorToken;
use crate::layout::ItemStatus;
use crate::layout::Widget;
use crate::lcars;
use egui::Align2;
use egui::Color32;
use egui::Painter;
use egui::Pos2;
use egui::Rect;
use egui::Vec2;
use serde_json::Value;

/// Status list: panel + header, rows of dot + label + value (Studio).
/// Bound rows follow their binding (`—` when stale); thresholds
/// recolour the row. The settings section list (label
/// "SETTINGS SECTIONS") is clickable — rows open their subpage.
/// Centre of status-list row `i` when `n` rows tile a body of
/// height `body_h` — rows are centred in their slot, never biased,
/// so the last row's text cannot poke past the panel's bottom edge.
pub(crate) fn status_row_center(body_min_y: f32, body_h: f32, n: usize, i: usize) -> f32 {
    body_min_y + (i as f32 + 0.5) * body_h / n.max(1) as f32
}

/// RFC3339 "2026-12-06T08:15:00+00:00" → "12-06 08:15" for log rows.
pub(crate) fn short_time(ts: &str) -> String {
    match (ts.get(5..10), ts.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => ts.to_string(),
    }
}

/// Alert log: a history of past alerts from GET
/// /api/v1/alerts/events (newest first, up to 50), not just the
/// currently active ones. No entries are ever invented: with no
/// daemon data the panel says the history is unavailable, and with
/// an empty history it says so.
pub(crate) fn draw_alert_log(p: &Painter, ctx: &Ctx, w: &Widget, body: Rect, s: f32, t: &Typo) {
    let label_size = t.label * s;
    let value_size = t.value * s;
    let Some(alerts) = ctx.data.alerts else {
        text(
            p,
            body.center(),
            Align2::CENTER_CENTER,
            "HISTORY UNAVAILABLE",
            label_size,
            ROW_LABEL,
        );
        return;
    };
    let events: Vec<&Value> = alerts
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if events.is_empty() {
        text(
            p,
            body.center(),
            Align2::CENTER_CENTER,
            "NO ALERTS RECORDED",
            label_size,
            ROW_LABEL,
        );
        return;
    }
    let row_h = 28.0 * s;
    let shown = ((body.height() / row_h) as usize).min(events.len()).max(1);
    for (i, ev) in events.iter().take(shown).enumerate() {
        let y = body.min.y + row_h * (i as f32 + 0.5);
        let severity = ev
            .get("severity")
            .and_then(|v| v.as_str())
            .unwrap_or("info");
        let title = ev.get("title").and_then(|v| v.as_str()).unwrap_or("ALERT");
        let resolved = ev
            .get("resolved")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let when = short_time(ev.get("timestamp").and_then(|v| v.as_str()).unwrap_or(""));
        let status = match severity {
            "critical" | "error" | "alert" | "fault" => ItemStatus::Alert,
            "warning" | "warn" | "caution" => ItemStatus::Caution,
            _ => ItemStatus::Nominal,
        };
        let row_color = if resolved {
            ctx.token(ColorToken::Muted)
        } else {
            item_status_color(&ctx.pal, ctx.token(w.color), status)
        };
        let dot = Rect::from_center_size(
            Pos2::new(body.min.x + 16.0 * s, y),
            Vec2::new(16.0 * s, 8.0 * s),
        );
        p.rect_filled(dot, 4.0 * s, row_color);
        // Same row rule as status-list: the time never truncates,
        // the title takes what remains.
        let time_w = when.chars().count() as f32 * value_size * CHAR_W;
        let label_max = (body.width() - 32.0 * s - 12.0 * s - time_w - 8.0 * s).max(20.0 * s);
        let label_text = truncate(title, label_max, label_size);
        let label_w = label_text.chars().count() as f32 * label_size * CHAR_W;
        text(
            p,
            Pos2::new(body.min.x + 32.0 * s, y),
            Align2::LEFT_CENTER,
            &label_text,
            label_size,
            ROW_LABEL,
        );
        text_mono(
            p,
            Pos2::new(body.min.x + 32.0 * s + label_w + 8.0 * s, y),
            Align2::LEFT_CENTER,
            &when,
            value_size,
            row_color,
        );
    }
}

pub(crate) fn draw_status_list(
    ui: &mut egui::Ui,
    p: &Painter,
    ctx: &Ctx,
    w: &Widget,
    rect: Rect,
    outcome: &mut DrawOutcome,
) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    if w.alert_log.unwrap_or(false) {
        draw_alert_log(p, ctx, w, body, s, &t);
        return;
    }
    let items = w.status_items.as_deref().unwrap_or(&[]);
    if items.is_empty() {
        return;
    }
    let is_sections = w.label == "SETTINGS SECTIONS";
    let is_themes = w.label == "DISPLAY THEMES";
    // Rows tile the body exactly, centred in their row (Studio:
    // flex-1 rows, justify-center) — the old `+ 6` top bias pushed
    // the last row's text past the panel's bottom edge in short
    // boxes (e.g. DEVICE DETAIL: 3 rows in 2 grid rows).
    let row_h = body.height() / items.len() as f32;
    let label_size = t.label * s * (row_h * 0.85 / (t.label * s)).min(1.0);
    let value_size = t.value * s * (row_h * 0.85 / (t.value * s)).min(1.0);
    for (i, item) in items.iter().enumerate() {
        let y = status_row_center(body.min.y, body.height(), items.len(), i);
        let live = ctx.live(item.binding.as_ref());
        let mut value = if live.unavailable {
            "—".to_string()
        } else {
            live.text.clone().unwrap_or_else(|| item.value.clone())
        };
        let eff_status = if live.status != BindingStatus::Nominal {
            match live.status {
                BindingStatus::Alert => ItemStatus::Alert,
                BindingStatus::Warn => ItemStatus::Caution,
                BindingStatus::Nominal => item.status,
            }
        } else {
            item.status
        };
        let row_color = item_status_color(&ctx.pal, ctx.token(item.color), eff_status);
        // Theme picker (Settings → Appearance): tapping a theme
        // switches the device theme now and persists it (see
        // `LayoutNav::SetTheme`). Only the six themes the app ships
        // are tappable; anything else in the list stays inert.
        // The CURRENT marker follows the live theme, not the baked
        // JSON value, so it moves when the theme changes.
        let mut value_color = row_color;
        if is_themes {
            if let Some(tid) = theme_id_for_label(&item.label) {
                let row_rect = Rect::from_min_max(
                    Pos2::new(body.min.x + 4.0 * s, y - row_h / 2.0),
                    Pos2::new(body.max.x - 4.0 * s, y + row_h / 2.0),
                );
                let id = ui.id().with((w.id.as_str(), item.id.as_str()));
                let resp = ui.interact(row_rect, id, egui::Sense::click());
                if resp.clicked() {
                    crate::sound::play(lcars::SoundEvent::CardTap);
                    outcome.nav = LayoutNav::SetTheme(tid.to_string());
                }
                if resp.hovered() {
                    p.rect_filled(row_rect, 4.0 * s, alpha(ctx.pal.primary, 0.12));
                }
                if item.label == crate::lcars::theme().label() {
                    value = "CURRENT".to_string();
                    value_color = ctx.token(ColorToken::Accent);
                } else if value == "CURRENT" {
                    value = "›".to_string();
                }
            }
        }
        if is_sections {
            let row_rect = Rect::from_min_max(
                Pos2::new(body.min.x + 4.0 * s, y - row_h / 2.0),
                Pos2::new(body.max.x - 4.0 * s, y + row_h / 2.0),
            );
            let id = ui.id().with((w.id.as_str(), item.id.as_str()));
            let resp = ui.interact(row_rect, id, egui::Sense::click());
            if resp.clicked() {
                crate::sound::play(lcars::SoundEvent::CardTap);
                if let Some((_, stem)) = layout::SETTING_SECTIONS
                    .iter()
                    .find(|(label, _)| *label == item.label)
                {
                    outcome.nav = LayoutNav::SettingsSubpage(stem.to_string());
                }
            }
            if resp.hovered() {
                p.rect_filled(row_rect, 4.0 * s, alpha(ctx.pal.primary, 0.12));
            }
        }
        let dot = Rect::from_center_size(
            Pos2::new(body.min.x + 16.0 * s, y),
            Vec2::new(16.0 * s, 8.0 * s),
        );
        p.rect_filled(dot, 4.0 * s, row_color);
        // Row layout (Studio `status-list`): the value never truncates
        // (shrink-0) and the label takes what remains (flex-1 +
        // truncate). The value is capped only when it alone would
        // leave no room for any label at all. The value sits right
        // after its label — pinning it to the panel's far right edge
        // left a big empty gap in the middle of wide panels.
        // Exception: in the settings-sections list and the display
        // themes list the trailing "›" is a navigation arrow, not
        // part of the state word — it is pinned to the list's right
        // edge so every row's arrow lines up vertically. The state
        // word ("OPEN", "CURRENT") stays right after its label.
        let (value, pin_arrow) = if (is_sections || is_themes) && value.ends_with('›') {
            (value.trim_end_matches('›').trim_end().to_string(), true)
        } else {
            (value, false)
        };
        // Reserve the arrow's width so a long label can never run
        // underneath it.
        let arrow_reserve = if pin_arrow {
            value_size * CHAR_W + 16.0 * s
        } else {
            0.0
        };
        let value_natural_w = value.chars().count() as f32 * value_size * CHAR_W;
        let max_value_w =
            (body.width() - 32.0 * s - 12.0 * s - 40.0 * s - 8.0 * s - arrow_reserve).max(40.0 * s);
        let value_text = if value_natural_w > max_value_w {
            truncate(&value, max_value_w, value_size)
        } else {
            value.clone()
        };
        let value_w = value_text.chars().count() as f32 * value_size * CHAR_W;
        let label_max =
            (body.width() - 32.0 * s - 12.0 * s - value_w - 8.0 * s - arrow_reserve).max(20.0 * s);
        let label_text = truncate(&item.label, label_max, label_size);
        let label_w = label_text.chars().count() as f32 * label_size * CHAR_W;
        text(
            p,
            Pos2::new(body.min.x + 32.0 * s, y),
            Align2::LEFT_CENTER,
            &label_text,
            label_size,
            ROW_LABEL,
        );
        if !value_text.is_empty() {
            text_mono(
                p,
                Pos2::new(body.min.x + 32.0 * s + label_w + 8.0 * s, y),
                Align2::LEFT_CENTER,
                &value_text,
                value_size,
                value_color,
            );
        }
        if pin_arrow {
            text_mono(
                p,
                Pos2::new(body.max.x - 8.0 * s, y),
                Align2::RIGHT_CENTER,
                "›",
                value_size,
                value_color,
            );
        }
    }
}

/// Status strip: slim panel, items with dot + label + value, optional
/// live clock (Studio `status-strip`). The border takes the alert
/// token when any item is in alert status.
pub(crate) fn draw_status_strip(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let items = w.strip_items.as_deref().unwrap_or(&[]);
    let mut worst = ItemStatus::Nominal;
    let mut resolved: Vec<(Color32, String, ItemStatus)> = Vec::new();
    for item in items.iter().take(4) {
        let live = ctx.live(item.binding.as_ref());
        let value = if live.unavailable {
            "—".to_string()
        } else {
            live.text.clone().unwrap_or_else(|| item.value.clone())
        };
        let eff = if live.status != BindingStatus::Nominal {
            match live.status {
                BindingStatus::Alert => ItemStatus::Alert,
                BindingStatus::Warn => ItemStatus::Caution,
                BindingStatus::Nominal => item.status,
            }
        } else {
            item.status
        };
        if eff == ItemStatus::Alert {
            worst = ItemStatus::Alert;
        } else if eff == ItemStatus::Caution && worst != ItemStatus::Alert {
            worst = ItemStatus::Caution;
        }
        resolved.push((
            item_status_color(&ctx.pal, ctx.token(item.color), eff),
            value,
            eff,
        ));
    }
    let border = if worst == ItemStatus::Alert {
        ctx.pal.alert
    } else {
        primary
    };
    path_fill(
        p,
        rr_path(rect, 10.0 * s, 10.0 * s, 10.0 * s, 10.0 * s),
        PANEL_BG,
    );
    p.rect_stroke(
        rect,
        10.0 * s,
        egui::Stroke::new((2.0 * s).max(1.0), border),
        egui::StrokeKind::Middle,
    );
    let n_cells = resolved.len() + if w.show_clock.unwrap_or(false) { 1 } else { 0 };
    if n_cells == 0 {
        text_mono(
            p,
            rect.center(),
            Align2::CENTER_CENTER,
            "No strip items",
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        return;
    }
    let cell_w = rect.width() / n_cells as f32;
    for (i, (color, value, _)) in resolved.iter().enumerate() {
        let item = &items[i];
        let x = rect.min.x + i as f32 * cell_w;
        let cy = rect.center().y;
        p.circle_filled(Pos2::new(x + 12.0 * s, cy), 5.0 * s, *color);
        text_bold(
            p,
            Pos2::new(x + 24.0 * s, cy),
            Align2::LEFT_CENTER,
            &item.label,
            t.sublabel * s,
            ctx.pal.text_on_dark,
        );
        let label_w = item.label.chars().count() as f32 * t.sublabel * s * CHAR_W;
        text_bold(
            p,
            Pos2::new(x + 24.0 * s + label_w + 8.0 * s, cy),
            Align2::LEFT_CENTER,
            &truncate(value, cell_w - label_w - 44.0 * s, t.value * s),
            t.value * s,
            *color,
        );
        if i + 1 < n_cells {
            let dx = rect.min.x + (i as f32 + 1.0) * cell_w;
            p.line_segment(
                [
                    Pos2::new(dx, rect.min.y + 4.0 * s),
                    Pos2::new(dx, rect.max.y - 4.0 * s),
                ],
                egui::Stroke::new((2.0 * s).max(1.0), border),
            );
        }
    }
    if w.show_clock.unwrap_or(false) {
        let x = rect.min.x + resolved.len() as f32 * cell_w;
        text_mono(
            p,
            Pos2::new(x + cell_w / 2.0, rect.center().y),
            Align2::CENTER_CENTER,
            &ctx.data.clock,
            t.value * s,
            primary,
        );
    }
}

/// Line / area chart (Studio `line-chart`): thin coloured lines,
/// area fill at low opacity, min/max labels, legend values. A bound
/// series plots the app's rolling live history (seeded from its demo
/// values); a stale snapshot dims the series and shows `—` in the
/// legend, never a frozen number.
/// Area-fill geometry for a line chart: one vertical trapezoid
/// strip per segment, from the segment down to `base_y`. Pure so
/// the non-convex case is unit-testable (Phase 1.4).
pub(crate) fn trapezoid_strips(pts: &[Pos2], base_y: f32) -> Vec<[Pos2; 4]> {
    pts.windows(2)
        .map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            [a, b, Pos2::new(b.x, base_y), Pos2::new(a.x, base_y)]
        })
        .collect()
}

pub(crate) fn draw_line_chart(p: &Painter, ctx: &Ctx, w: &Widget, rect: Rect) {
    let s = ctx.s;
    let t = typo(w);
    let primary = ctx.token(w.color);
    let body = panel(p, rect, &ctx.pal, primary, &w.label, t.label * s, s);
    let series = w.chart_series.as_deref().unwrap_or(&[]);
    if series.is_empty() {
        return;
    }
    let show_area = w.chart_show_area.unwrap_or(true);
    let show_min_max = w.chart_show_min_max.unwrap_or(true);
    // Plot area: legend row on top, axis labels at the edges.
    let legend_h = 24.0 * s;
    let plot = Rect::from_min_max(
        Pos2::new(body.min.x + 34.0 * s, body.min.y + legend_h),
        Pos2::new(body.max.x - 8.0 * s, body.max.y - 16.0 * s),
    );
    // Legend: series label + last value.
    let mut lx = body.min.x + 8.0 * s;
    for sr in series.iter().take(4) {
        let live = ctx.live(sr.binding.as_ref());
        let key = format!("{}:{}", w.id, sr.id);
        let values: Vec<f64> = ctx
            .data
            .chart_rolling
            .get(&key)
            .cloned()
            .or_else(|| sr.values.clone())
            .unwrap_or_default();
        let last = values.last().copied();
        let value_text = if live.unavailable && sr.binding.is_some() {
            "—".to_string()
        } else if let Some(txt) = live.text {
            txt
        } else if let Some(v) = last {
            match &sr.binding {
                Some(b) => layout::format_demo_value(v, Some(b), b.unit.as_deref()),
                None => format!("{v:.1}"),
            }
        } else {
            "—".to_string()
        };
        let color = status_color(&ctx.pal, ctx.token(sr.color), live.status);
        let label = format!("{} {}", sr.label, value_text);
        text_bold(
            p,
            Pos2::new(lx, body.min.y + legend_h / 2.0),
            Align2::LEFT_CENTER,
            &label,
            t.sublabel * s,
            color,
        );
        lx += label.chars().count() as f32 * t.sublabel * s * CHAR_W + 16.0 * s;
    }
    // Y range across all plotted series.
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    let mut plotted: Vec<(Color32, Vec<f64>, bool)> = Vec::new();
    for sr in series.iter().take(4) {
        let live = ctx.live(sr.binding.as_ref());
        let key = format!("{}:{}", w.id, sr.id);
        let values: Vec<f64> = ctx
            .data
            .chart_rolling
            .get(&key)
            .cloned()
            .or_else(|| sr.values.clone())
            .unwrap_or_default();
        for v in &values {
            if v.is_finite() {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
        }
        let dimmed = live.unavailable && sr.binding.is_some();
        plotted.push((ctx.token(sr.color), values, dimmed));
    }
    if lo == f64::MAX {
        text_mono(
            p,
            plot.center(),
            Align2::CENTER_CENTER,
            "No chart data",
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        return;
    }
    if (hi - lo).abs() < 1e-9 {
        hi = lo + 1.0;
    }
    let map = |i: usize, n: usize, v: f64| -> Pos2 {
        let x = plot.min.x
            + if n > 1 {
                (i as f32 / (n - 1) as f32) * plot.width()
            } else {
                0.0
            };
        let y = plot.max.y - ((v - lo) / (hi - lo)) as f32 * plot.height();
        Pos2::new(x, y)
    };
    if show_min_max {
        text_mono(
            p,
            Pos2::new(body.min.x + 4.0 * s, plot.min.y),
            Align2::LEFT_TOP,
            &format!("{hi:.1}"),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
        text_mono(
            p,
            Pos2::new(body.min.x + 4.0 * s, plot.max.y),
            Align2::LEFT_BOTTOM,
            &format!("{lo:.1}"),
            t.sublabel * s,
            SUBLABEL_GRAY,
        );
    }
    // X labels from the time range.
    let range_label = match w.chart_time_range {
        Some(layout::ChartTimeRange::H1) => "-1h",
        Some(layout::ChartTimeRange::H6) => "-6h",
        Some(layout::ChartTimeRange::D7) => "-7d",
        _ => "-24h",
    };
    text_mono(
        p,
        Pos2::new(plot.min.x, body.max.y - 2.0 * s),
        Align2::LEFT_BOTTOM,
        range_label,
        t.sublabel * s,
        SUBLABEL_GRAY,
    );
    text_mono(
        p,
        Pos2::new(plot.max.x, body.max.y - 2.0 * s),
        Align2::RIGHT_BOTTOM,
        "NOW",
        t.sublabel * s,
        SUBLABEL_GRAY,
    );
    for (color, values, dimmed) in plotted {
        if values.len() < 2 {
            continue;
        }
        let pts: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| map(i, values.len(), *v))
            .collect();
        if show_area {
            // Vertical trapezoid strips (Phase 1.4): one quad per
            // segment. The old single-polygon fill triangulated as
            // a convex fan, corrupting non-convex series (a dip
            // below the fan diagonal filled wrongly).
            let fill = alpha(color, if dimmed { 0.05 } else { 0.15 });
            for strip in trapezoid_strips(&pts, plot.max.y) {
                path_fill(p, strip.to_vec(), fill);
            }
        }
        let line_color = if dimmed { alpha(color, 0.35) } else { color };
        p.add(egui::Shape::line(
            pts,
            egui::Stroke::new((1.5 * s).max(1.0), line_color),
        ));
    }
}

// ---------------------------------------------------------------------------
// Power flow (Studio powerFlow.ts + PowerFlowWidget)
// ---------------------------------------------------------------------------
