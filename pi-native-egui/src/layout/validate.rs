//! Split from `layout.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Parsing + semantic validation
// ---------------------------------------------------------------------------

/// Parse + validate a layout JSON string. Returns every issue found,
/// so a broken file can be fixed in one pass. The parsed document is
/// stamped to v2 (a v1 input loads unchanged, per the schema).
pub fn parse_layout(json: &str) -> LayoutResult<LayoutDoc> {
    let mut doc: LayoutDoc = serde_json::from_str(json)
        .map_err(|e| LayoutError::single(format!("JSON parse error: {e}")))?;
    let issues = validate(&doc);
    if issues.is_empty() {
        doc.compiled_paths = compile_doc_paths(&doc);
        Ok(doc)
    } else {
        Err(LayoutError { issues })
    }
}

/// Precompile every binding path in the document once (Phase 2.2):
/// widget, status/strip item, chart-series, and power-flow node
/// bindings. Invalid paths are simply absent from the cache — the
/// renderer falls back and renders `—`, exactly as before.
fn compile_doc_paths(doc: &LayoutDoc) -> std::collections::HashMap<String, CompiledPath> {
    fn add(map: &mut std::collections::HashMap<String, CompiledPath>, b: Option<&Binding>) {
        if let Some(b) = b {
            if let Some(c) = CompiledPath::compile(&b.path) {
                map.entry(b.path.clone()).or_insert(c);
            }
        }
    }
    let mut map = std::collections::HashMap::new();
    for w in &doc.widgets {
        add(&mut map, w.binding.as_ref());
        for it in w.status_items.iter().flatten() {
            add(&mut map, it.binding.as_ref());
        }
        for it in w.strip_items.iter().flatten() {
            add(&mut map, it.binding.as_ref());
        }
        for sr in w.chart_series.iter().flatten() {
            add(&mut map, sr.binding.as_ref());
        }
        for n in w.nodes.iter().flatten() {
            if let Some(nb) = &n.binding {
                add(&mut map, Some(&nb.as_binding()));
            }
        }
    }
    map
}

pub(crate) fn check(issues: &mut Vec<String>, ok: bool, msg: String) {
    if !ok {
        issues.push(msg);
    }
}

pub(crate) fn check_range(issues: &mut Vec<String>, what: &str, v: f64, lo: f64, hi: f64) {
    if !(lo..=hi).contains(&v) || v.is_nan() {
        issues.push(format!("{what}: {v} out of range {lo}–{hi}"));
    }
}

/// Semantic validation beyond what serde's types enforce. Mirrors the
/// zod ranges in `layoutSchema.ts` and adds the cross-references zod
/// does not check (duplicate ids, grid bounds, dangling references).
pub fn validate(doc: &LayoutDoc) -> Vec<String> {
    let mut issues = Vec::new();
    if let Some(v) = doc.version {
        check(
            &mut issues,
            v == 1 || v == 2,
            format!("version: unsupported layout version {v} (expected 1 or 2)"),
        );
    }
    let c = &doc.config;
    check_range(&mut issues, "config.columns", c.columns as f64, 1.0, 64.0);
    check_range(&mut issues, "config.rows", c.rows as f64, 1.0, 64.0);
    check_range(
        &mut issues,
        "config.rowHeight",
        c.row_height as f64,
        8.0,
        256.0,
    );
    check_range(&mut issues, "config.gap", c.gap as f64, 0.0, 64.0);
    if let Some(w) = c.target_width {
        check_range(&mut issues, "config.targetWidth", w as f64, 320.0, 3840.0);
    }
    if let Some(h) = c.target_height {
        check_range(&mut issues, "config.targetHeight", h as f64, 240.0, 2160.0);
    }
    if let Some(ts) = &c.type_scale {
        check_range(&mut issues, "config.typeScale.base", ts.base, 8.0, 32.0);
        check(
            &mut issues,
            ts.ratio == 1.2 || ts.ratio == 1.25,
            format!(
                "config.typeScale.ratio: {} (expected 1.2 or 1.25)",
                ts.ratio
            ),
        );
    }
    match (c.theme_id, &c.custom_theme) {
        (ThemeId::Custom, None) => {
            issues.push("config: themeId is 'custom' but no customTheme is present".to_string())
        }
        (_, Some(t)) => {
            for (name, hex) in [
                ("customTheme.background", &t.background),
                ("customTheme.textOnDark", &t.text_on_dark),
                ("customTheme.textOnBlock", &t.text_on_block),
                ("customTheme.colors.primary", &t.colors.primary),
                ("customTheme.colors.secondary", &t.colors.secondary),
                ("customTheme.colors.accent", &t.colors.accent),
                ("customTheme.colors.info", &t.colors.info),
                ("customTheme.colors.highlight", &t.colors.highlight),
                ("customTheme.colors.muted", &t.colors.muted),
                ("customTheme.colors.ice", &t.colors.ice),
                ("customTheme.colors.alert", &t.colors.alert),
            ] {
                check(
                    &mut issues,
                    is_hex_color(hex),
                    format!("{name}: {hex:?} is not a #rrggbb hex colour"),
                );
            }
            check(
                &mut issues,
                !t.id.is_empty(),
                "customTheme.id: must not be empty".to_string(),
            );
            check(
                &mut issues,
                !t.name.is_empty(),
                "customTheme.name: must not be empty".to_string(),
            );
        }
        _ => {}
    }

    let mut ids: HashSet<&str> = HashSet::new();
    for w in &doc.widgets {
        let here = format!("widget '{}'", w.id);
        if !ids.insert(w.id.as_str()) {
            issues.push(format!("{here}: duplicate widget id"));
        }
        if w.id.is_empty() {
            issues.push("widget '(empty id)': id must not be empty".to_string());
        }
        check(&mut issues, w.col >= 1, format!("{here}: col must be >= 1"));
        check(&mut issues, w.row >= 1, format!("{here}: row must be >= 1"));
        check(
            &mut issues,
            w.col_span >= 1,
            format!("{here}: colSpan must be >= 1"),
        );
        check(
            &mut issues,
            w.row_span >= 1,
            format!("{here}: rowSpan must be >= 1"),
        );
        check(
            &mut issues,
            w.col + w.col_span - 1 <= c.columns,
            format!(
                "{here}: col {} + colSpan {} exceeds grid width {}",
                w.col, w.col_span, c.columns
            ),
        );
        check(
            &mut issues,
            w.row + w.row_span - 1 <= c.rows,
            format!(
                "{here}: row {} + rowSpan {} exceeds grid height {}",
                w.row, w.row_span, c.rows
            ),
        );
        for (name, off) in [
            ("colOff", w.col_off),
            ("rowOff", w.row_off),
            ("colSpanOff", w.col_span_off),
            ("rowSpanOff", w.row_span_off),
        ] {
            if let Some(o) = off {
                check(
                    &mut issues,
                    o <= 7,
                    format!("{here}: {name} {o} out of range 0–7"),
                );
            }
        }
        if let Some(p) = w.padding {
            check(
                &mut issues,
                p <= 64,
                format!("{here}: padding {p} out of range 0–64"),
            );
        }
        if let Some(o) = w.opacity {
            check_range(&mut issues, &format!("{here}.opacity"), o, 0.05, 1.0);
        }
        if let Some(b) = &w.binding {
            validate_binding(&mut issues, &here, b);
        }
        // Phase 4 #25: a control's wiring must name a real config
        // path / action — a typo must fail validation, never render
        // a button that looks live and writes nowhere.
        if let Some(p) = &w.config_path {
            check(
                &mut issues,
                crate::layout_controls::config_path_is_valid(p),
                format!("{here}: configPath `{p}` is unknown (want offgrid.* | app.* | plugins.*)"),
            );
            check(
                &mut issues,
                matches!(w.widget_type, WidgetKind::Toggle | WidgetKind::Slider),
                format!(
                    "{here}: configPath is only meaningful on toggle/slider, not {:?}",
                    w.widget_type
                ),
            );
        }
        if let Some(a) = &w.action {
            check(
                &mut issues,
                crate::layout_controls::action_is_valid(a),
                format!("{here}: action `{a}` is unknown"),
            );
            check(
                &mut issues,
                matches!(
                    w.widget_type,
                    WidgetKind::Button | WidgetKind::FlatsideButton
                ),
                format!(
                    "{here}: action is only meaningful on button/flatside-button, not {:?}",
                    w.widget_type
                ),
            );
        }
        if let Some(f) = w.font_size {
            check_range(&mut issues, &format!("{here}.fontSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: fontSize must be positive"),
            );
        }
        if let Some(f) = w.label_size {
            check_range(&mut issues, &format!("{here}.labelSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: labelSize must be positive"),
            );
        }
        if let Some(f) = w.sublabel_size {
            check_range(&mut issues, &format!("{here}.sublabelSize"), f, 0.0, 500.0);
            check(
                &mut issues,
                f > 0.0,
                format!("{here}: sublabelSize must be positive"),
            );
        }
        if let Some(v) = w.font_size_percent {
            check_range(
                &mut issues,
                &format!("{here}.fontSizePercent"),
                v,
                1.0,
                100.0,
            );
        }
        if let Some(v) = w.stretch {
            check_range(&mut issues, &format!("{here}.stretch"), v, 1.0, 100.0);
        }
        if let Some(v) = w.line_height {
            check_range(&mut issues, &format!("{here}.lineHeight"), v, 0.5, 3.0);
        }
        if let Some(v) = w.letter_spacing {
            check_range(&mut issues, &format!("{here}.letterSpacing"), v, -5.0, 50.0);
        }
        if let Some(v) = w.font_weight {
            check(
                &mut issues,
                v == 400 || v == 600 || v == 700,
                format!("{here}: fontWeight {v} (expected 400, 600 or 700)"),
            );
        }
        if let Some(v) = w.elbow_outer_curve {
            check_range(
                &mut issues,
                &format!("{here}.elbowOuterCurve"),
                v,
                0.0,
                500.0,
            );
        }
        if let Some(v) = w.elbow_inner_curve {
            check_range(
                &mut issues,
                &format!("{here}.elbowInnerCurve"),
                v,
                0.0,
                500.0,
            );
        }
        if let Some(v) = w.elbow_gap {
            check(
                &mut issues,
                v <= 50,
                format!("{here}: elbowGap {v} out of range 0–50"),
            );
        }
        if let Some(v) = w.elbow_diagonal_angle {
            check_range(
                &mut issues,
                &format!("{here}.elbowDiagonalAngle"),
                v,
                0.0,
                90.0,
            );
        }
        if let Some(v) = w.flow_width_extra {
            check_range(&mut issues, &format!("{here}.flowWidthExtra"), v, 0.0, 32.0);
        }
        if let Some(v) = w.flow_line_width_extra {
            check_range(
                &mut issues,
                &format!("{here}.flowLineWidthExtra"),
                v,
                0.0,
                32.0,
            );
        }
        if let Some(v) = w.flow_line_duration {
            check_range(
                &mut issues,
                &format!("{here}.flowLineDuration"),
                v,
                0.2,
                10.0,
            );
        }
        if let Some(v) = w.flow_line_speed {
            check_range(&mut issues, &format!("{here}.flowLineSpeed"), v, 0.25, 4.0);
        }
        if let Some(v) = w.alert_speed {
            check_range(&mut issues, &format!("{here}.alertSpeed"), v, 0.25, 4.0);
        }
        if let Some(v) = w.alert_band_grow {
            check_range(&mut issues, &format!("{here}.alertBandGrow"), v, 1.0, 4.0);
        }
        if let Some(v) = w.cascade_cols {
            check(
                &mut issues,
                v >= 1,
                format!("{here}: cascadeCols must be >= 1"),
            );
        }
        if let Some(v) = &w.hidden_strings {
            for s in v {
                check(
                    &mut issues,
                    *s <= 15,
                    format!("{here}: hiddenStrings entry {s} out of range 0–15"),
                );
            }
        }
        if let Some(items) = &w.strip_items {
            check(
                &mut issues,
                items.len() <= 4,
                format!("{here}: stripItems has {} items (max 4)", items.len()),
            );
            for it in items {
                validate_status_item(&mut issues, &format!("{here}.stripItems"), it);
            }
        }
        if let Some(items) = &w.status_items {
            for it in items {
                validate_status_item(&mut issues, &format!("{here}.statusItems"), it);
            }
        }
        if let Some(series) = &w.chart_series {
            check(
                &mut issues,
                series.len() <= 4,
                format!("{here}: chartSeries has {} series (max 4)", series.len()),
            );
            for s in series {
                if let Some(vals) = &s.values {
                    check(
                        &mut issues,
                        vals.len() <= 288,
                        format!(
                            "{here}: chart series '{}' has {} values (max 288)",
                            s.id,
                            vals.len()
                        ),
                    );
                }
                if let Some(b) = &s.binding {
                    validate_binding(&mut issues, &format!("{here}.chartSeries '{}'", s.id), b);
                }
            }
        }
        if let Some(segs) = &w.dpad_segments {
            check(
                &mut issues,
                segs.len() <= 9,
                format!("{here}: dpadSegments has {} segments (max 9)", segs.len()),
            );
        }
        // Power-flow references.
        if let Some(nodes) = &w.nodes {
            let node_ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
            for n in nodes {
                check_range(
                    &mut issues,
                    &format!("{here}.node '{}' x", n.id),
                    n.x,
                    0.0,
                    1.0,
                );
                check_range(
                    &mut issues,
                    &format!("{here}.node '{}' y", n.id),
                    n.y,
                    0.0,
                    1.0,
                );
                if let Some(b) = &n.binding {
                    validate_binding(
                        &mut issues,
                        &format!("{here}.node '{}'", n.id),
                        &b.as_binding(),
                    );
                }
            }
            if let Some(edges) = &w.edges {
                for e in edges {
                    check(
                        &mut issues,
                        node_ids.contains(e.from.as_str()),
                        format!("{here}: edge from '{}' — no such node", e.from),
                    );
                    check(
                        &mut issues,
                        node_ids.contains(e.to.as_str()),
                        format!("{here}: edge to '{}' — no such node", e.to),
                    );
                }
            }
        }
        // Flow-line endpoints must name widgets in this document.
        if w.flow_line_from.is_some() || w.flow_line_to.is_some() {
            for (name, end) in [
                ("flowLineFrom", &w.flow_line_from),
                ("flowLineTo", &w.flow_line_to),
            ] {
                match end {
                    Some(id) => check(
                        &mut issues,
                        doc.widgets.iter().any(|x| &x.id == id),
                        format!("{here}: {name} '{id}' — no such widget"),
                    ),
                    None => issues.push(format!(
                        "{here}: {name} is missing (a flow-line needs both ends)"
                    )),
                }
            }
        }
        // Group children must exist and must not themselves be groups.
        if let Some(children) = &w.group_children {
            for child in children {
                match doc.widget(child) {
                    Some(cw) => check(
                        &mut issues,
                        cw.widget_type != WidgetKind::Group,
                        format!("{here}: group child '{child}' is itself a group (no nesting)"),
                    ),
                    None => issues.push(format!("{here}: group child '{child}' — no such widget")),
                }
            }
        }
    }
    issues
}

pub(crate) fn validate_binding(issues: &mut Vec<String>, where_: &str, b: &Binding) {
    if b.path.is_empty() {
        issues.push(format!("{where_}: binding path must not be empty"));
    }
    if let Some(d) = b.decimals {
        if d > 6 {
            issues.push(format!("{where_}: binding decimals {d} out of range 0–6"));
        }
    }
    if let Some(s) = b.scale {
        if !(s > 0.0) || s.is_nan() {
            issues.push(format!("{where_}: binding scale {s} must be positive"));
        }
    }
}

pub(crate) fn validate_status_item(issues: &mut Vec<String>, where_: &str, it: &StatusListItem) {
    if it.id.is_empty() {
        issues.push(format!("{where_}: status item id must not be empty"));
    }
    if let Some(b) = &it.binding {
        validate_binding(issues, &format!("{where_} item '{}'", it.id), b);
    }
}

pub(crate) fn is_hex_color(s: &str) -> bool {
    let h = s.strip_prefix('#').unwrap_or("");
    (h.len() == 3 || h.len() == 6) && h.chars().all(|c| c.is_ascii_hexdigit())
}
