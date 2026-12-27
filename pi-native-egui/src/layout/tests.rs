//! Tests split from `layout.rs` (Phase 2.2) — moved verbatim.

use super::*;
use egui::Color32;
use serde_json::Value;

fn power_flow_json() -> &'static str {
    SCREENS[0].1
}

/// A layout with widget-level readouts and bindings (Energy).
/// Power Flow no longer has any — its readouts live inside the
/// diagram nodes after the redesign, so tests that mutate a
/// readout/binding must use this one, not power_flow_json().
fn readout_json() -> &'static str {
    SCREENS[1].1
}

#[test]
fn all_embedded_layouts_parse() {
    for (stem, json) in SCREENS.iter().chain(SETTING_SUBPAGES.iter()) {
        parse_layout(json).unwrap_or_else(|e| panic!("{stem}: {e}"));
    }
}

/// The chrome in every screen (grid config, title bar, elbows,
/// nav, settings sections, SAVE, STATUS strip, footer bar) is
/// stamped from the single shared definition
/// `layouts/shared-chrome.json` by `layouts/generate-chrome.mjs`.
/// Hand-editing a stamped copy (or editing the definition
/// without regenerating) fails here and in the web suite;
/// regenerate instead of editing layout files.
#[test]
fn chrome_matches_shared_definition() {
    let def_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../layouts/shared-chrome.json");
    let def: Value = serde_json::from_str(
        &std::fs::read_to_string(&def_path)
            .unwrap_or_else(|e| panic!("{}: {e}", def_path.display())),
    )
    .unwrap();
    let regen = "run node layouts/generate-chrome.mjs";

    // The hand-coded section routing table must name the same
    // sections, in the same order, as the shared definition.
    let def_sections: Vec<&str> = def["sections"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let routed: Vec<&str> = SETTING_SECTIONS.iter().map(|(label, _)| *label).collect();
    assert_eq!(
        routed, def_sections,
        "SETTING_SECTIONS vs shared-chrome.json"
    );

    // Widget equality ignoring ids (per-screen, preserved by the
    // generator), recursively for item lists.
    fn sans_ids(v: &Value) -> Value {
        match v {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(k, _)| *k != "id")
                    .map(|(k, v)| (k.clone(), sans_ids(v)))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(sans_ids).collect()),
            other => other.clone(),
        }
    }
    fn merged(base: &Value, extra: Value) -> Value {
        let mut out = base.as_object().unwrap().clone();
        for (k, v) in extra.as_object().unwrap() {
            out.insert(k.clone(), v.clone());
        }
        Value::Object(out)
    }

    for (stem, json) in SCREENS.iter().chain(SETTING_SUBPAGES.iter()) {
        let doc: Value = serde_json::from_str(json).unwrap();
        let class = def["screenClass"][stem]
            .as_str()
            .unwrap_or_else(|| panic!("{stem}: not in shared-chrome.json screenClass — {regen}"));
        let title = &def["titleBar"]["titleByScreen"][stem];

        let mut want_config = def["config"].clone();
        want_config["title"] = title["configTitle"].clone();
        assert_eq!(doc["config"], want_config, "{stem}: config — {regen}");

        let widgets = doc["widgets"].as_array().unwrap();
        let find = |name: &str, pred: &dyn Fn(&Value) -> bool| -> &Value {
            let found: Vec<&Value> = widgets.iter().filter(|w| pred(w)).collect();
            assert_eq!(found.len(), 1, "{stem}: expected one {name}");
            found[0]
        };
        let check = |name: &str, got: &Value, want: Value| {
            assert_eq!(sans_ids(got), sans_ids(&want), "{stem}: {name} — {regen}");
        };

        check(
            "title bar",
            find("title bar", &|w| {
                w["row"] == 1 && w["col"] == 3 && w["type"] == "bar"
            }),
            merged(
                &def["titleBar"]["widget"],
                serde_json::json!({
                    "label": format!(
                        "{} // {}",
                        title["barTitle"].as_str().unwrap(),
                        def["titleBar"]["headline"].as_str().unwrap()
                    )
                }),
            ),
        );
        check(
            "top elbow",
            find("top elbow", &|w| {
                w["type"] == "elbow" && w["corner"] == "top-left"
            }),
            def["topElbow"].clone(),
        );
        check(
            "bottom elbow",
            find("bottom elbow", &|w| {
                w["type"] == "elbow" && w["corner"] == "bottom-left"
            }),
            def["bottomElbow"].clone(),
        );

        let nav_items: Vec<Value> = def["nav"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let mut item = item.clone();
                if item["label"] == def["nav"]["activeByScreen"][stem] {
                    item["active"] = Value::Bool(true);
                }
                item
            })
            .collect();
        check(
            "nav",
            find("nav", &|w| {
                w["type"] == "button-group" && w["label"] == def["nav"]["widget"]["label"]
            }),
            merged(
                &def["nav"]["widget"],
                serde_json::json!({ "items": nav_items }),
            ),
        );

        let mut footer = def["footerBar"]["widget"].clone();
        if class == "settings" {
            footer["binding"] = def["footerBar"]["settingsBinding"].clone();
        }
        check(
            "footer bar",
            find("footer bar", &|w| {
                w["label"] == def["footerBar"]["widget"]["label"]
            }),
            footer,
        );

        if class == "settings" {
            let open = &def["sections"]["openByScreen"][stem];
            let status_items: Vec<Value> = def["sections"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|label| {
                    let is_open = label == open;
                    serde_json::json!({
                        "label": label,
                        "value": if is_open { "OPEN ›" } else { "›" },
                        "status": "nominal",
                        "color": if is_open { "accent" } else { "ice" },
                    })
                })
                .collect();
            check(
                "settings sections",
                find("settings sections", &|w| {
                    w["label"] == def["sections"]["widget"]["label"]
                }),
                merged(
                    &def["sections"]["widget"],
                    serde_json::json!({ "statusItems": status_items }),
                ),
            );
            check(
                "SAVE button",
                find("SAVE button", &|w| {
                    w["label"] == def["save"]["label"] && w["action"] == def["save"]["action"]
                }),
                def["save"].clone(),
            );
        } else {
            check(
                "STATUS strip",
                find("STATUS strip", &|w| {
                    w["type"] == "status-strip" && w["label"] == def["statusStrip"]["label"]
                }),
                def["statusStrip"].clone(),
            );
        }
    }
}

#[test]
fn version_rejected() {
    let bad = power_flow_json().replacen("\"version\": 2", "\"version\": 3", 1);
    let err = parse_layout(&bad).unwrap_err();
    assert!(err.issues.iter().any(|i| i.contains("version")));
}

#[test]
fn unknown_widget_type_rejected() {
    // Energy is minified (Studio export): no space after the colon.
    let bad = readout_json().replacen("\"type\":\"readout\"", "\"type\":\"warp-drive\"", 1);
    assert!(parse_layout(&bad).is_err());
}

#[test]
fn unknown_color_token_rejected() {
    let bad = power_flow_json().replacen("\"color\": \"primary\"", "\"color\": \"ultraviolet\"", 1);
    assert!(parse_layout(&bad).is_err());
}

#[test]
fn duplicate_id_rejected() {
    let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
    let mut dup = doc.widgets[1].clone();
    dup.id = doc.widgets[0].id.clone();
    doc.widgets.push(dup);
    let issues = validate(&doc);
    assert!(issues.iter().any(|i| i.contains("duplicate")));
}

#[test]
fn grid_overflow_rejected() {
    let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
    doc.widgets[0].col = 12;
    doc.widgets[0].col_span = 2;
    let issues = validate(&doc);
    assert!(issues.iter().any(|i| i.contains("exceeds grid width")));
}

#[test]
fn dangling_flow_line_rejected() {
    let mut doc: LayoutDoc = serde_json::from_str(power_flow_json()).unwrap();
    doc.widgets[0].flow_line_from = Some("no-such-widget".to_string());
    doc.widgets[0].flow_line_to = Some("also-missing".to_string());
    let issues = validate(&doc);
    assert_eq!(
        issues
            .iter()
            .filter(|i| i.contains("no such widget"))
            .count(),
        2
    );
}

#[test]
fn bad_binding_decimals_rejected() {
    let mut doc: LayoutDoc = serde_json::from_str(readout_json()).unwrap();
    let w = doc
        .widgets
        .iter_mut()
        .find(|w| w.binding.is_some())
        .unwrap();
    w.binding.as_mut().unwrap().decimals = Some(9);
    let issues = validate(&doc);
    assert!(issues.iter().any(|i| i.contains("decimals")));
}

#[test]
fn resolve_path_indexes() {
    let snap = serde_json::json!({
        "totals": { "pv_power_w": 4820.0 },
        "inverters": [{ "mppts": [{ "power_w": 1200.0 }, { "power_w": 1300.0 }] }],
        "site_name": "Home Solar"
    });
    assert_eq!(
        resolve_path(&snap, "inverters[0].mppts[1].power_w").and_then(|v| v.as_f64()),
        Some(1300.0)
    );
    assert_eq!(
        resolve_path(&snap, "totals.pv_power_w").and_then(|v| v.as_f64()),
        Some(4820.0)
    );
    assert_eq!(
        resolve_path(&snap, "site_name").and_then(|v| v.as_str()),
        Some("Home Solar")
    );
    assert!(resolve_path(&snap, "inverters[3].mppts[0].power_w").is_none());
    assert!(resolve_path(&snap, "totals.nope").is_none());
    assert!(resolve_path(&snap, "totals.").is_none());
}

#[test]
fn binding_formats_and_thresholds() {
    let snap = serde_json::json!({ "totals": { "pv_power_w": 10400.0 } });
    let b = Binding {
        source: BindingSource::Opensolarpi,
        path: "totals.pv_power_w".to_string(),
        format: Some(BindingFormat::Number),
        unit: Some("kW".to_string()),
        decimals: Some(2),
        scale: Some(0.001),
        thresholds: Some(Thresholds {
            warn: Some(8.0),
            alert: Some(12.0),
        }),
    };
    let r = resolve_binding(&snap, &b).unwrap();
    assert_eq!(r.text, "10.40 kW");
    assert_eq!(r.status, BindingStatus::Warn);
    // Missing path -> None (caller renders "—").
    let missing = Binding {
        path: "totals.nope".to_string(),
        ..b.clone()
    };
    assert!(resolve_binding(&snap, &missing).is_none());
}

#[test]
fn picard_tokens_match_studio() {
    let doc = parse_layout(power_flow_json()).unwrap();
    let pal = theme_palette(&doc.config);
    assert_eq!(pal.primary, Color32::from_rgb(0x6d, 0x74, 0x8c));
    assert_eq!(pal.accent, Color32::from_rgb(0xff, 0x97, 0x7b));
    assert_eq!(pal.alert, Color32::from_rgb(0xe7, 0x44, 0x2a));
    assert_eq!(pal.ice, Color32::from_rgb(0x41, 0xc4, 0xf7));
}

#[test]
fn grid_geometry_matches_design() {
    let doc = parse_layout(power_flow_json()).unwrap();
    let g = GridGeom::for_doc(&doc);
    // 12 cols, gap 6, width 1024 -> cell 79.833..; 12 rows x 44 + 11 gaps = 594.
    assert!((g.cell_w - (1024.0 - 11.0 * 6.0) / 12.0).abs() < 0.01);
    let nav = doc.widget("pf-nav").unwrap();
    let r = g.widget_rect(nav);
    assert!((r.min.x - 0.0).abs() < 0.01);
    assert!((r.min.y - (2.0 * 44.0 + 2.0 * 6.0)).abs() < 0.01);
    assert!((r.width() - (2.0 * g.cell_w + 6.0)).abs() < 0.01);
}

#[test]
fn compiled_path_matches_resolve_path() {
    let snap = serde_json::json!({
        "totals": {"pv_power_w": 1234.0},
        "inverters": [{"mppts": [{"power_w": 500.0}, {"power_w": 700.0}]}],
        "site_name": "osp"
    });
    for path in [
        "totals.pv_power_w",
        "inverters[0].mppts[1].power_w",
        "site_name",
        "totals.missing",
        "inverters[9].mppts",
        "",
        "totals..pv_power_w",
        "inverters[x]",
        "inverters[0]junk",
    ] {
        let compiled = CompiledPath::compile(path).and_then(|c| c.resolve(&snap).cloned());
        assert_eq!(compiled, resolve_path(&snap, path).cloned(), "path {path}");
    }
}

#[test]
fn parse_layout_precompiles_binding_paths() {
    let doc = parse_layout(readout_json()).unwrap();
    assert!(
        !doc.compiled_paths.is_empty(),
        "readout layout bindings must be precompiled at parse"
    );
    for w in &doc.widgets {
        if let Some(b) = &w.binding {
            if CompiledPath::compile(&b.path).is_some() {
                assert!(doc.compiled_paths.contains_key(&b.path), "{}", b.path);
            }
        }
    }
}

#[test]
fn widget_kind_alias_and_json_unchanged() {
    // Phase 2.2 renamed WidgetType -> WidgetKind; the alias and the
    // kebab-case JSON values must keep working.
    let kind: WidgetType = WidgetKind::PowerFlow;
    assert_eq!(kind, WidgetKind::PowerFlow);
    let doc = parse_layout(power_flow_json()).unwrap();
    assert!(doc
        .widgets
        .iter()
        .any(|w| w.widget_type == WidgetKind::PowerFlow));
}
