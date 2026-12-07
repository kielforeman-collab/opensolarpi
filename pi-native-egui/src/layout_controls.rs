//! Layout control wiring (Phase 4 #25).
//!
//! Layout screens used to render every button / toggle / slider at its
//! authored value and write nothing. A control is now live when its
//! widget carries:
//!
//! - `configPath` — a dotted path into a config document, e.g.
//!   `offgrid.ags.enabled`. The first segment selects the document
//!   (and its existing daemon endpoint, fetch-modify-save — no new
//!   API paths are invented here):
//!   - `offgrid.*` → `GET`/`PUT /api/v1/offgrid/config`
//!   - `app.*` → `GET`/`PUT /api/v1/config`
//!   - `plugins.*` → `GET`/`PUT /api/v1/plugins/config`
//!   Toggles flip booleans; sliders write numbers (coerced to the
//!   field's current JSON type so an integer field never receives
//!   `2000.0`). Edits stage locally in the app and flush on the
//!   page's SAVE button — a slider drag never fires a PUT per tick.
//! - `action` — a button action: `ags:start` | `ags:stop` |
//!   `ags:exercise` (generator commands, always two-tap safety-gated
//!   by the app, never a bare tap — the daemon also evaluates its
//!   AGS interlocks on the command), `save` (flush staged edits),
//!   `ota:rollback` (restore the previous OTA image, also two-tap).
//!
//! A control with neither field stays static and the renderer notes
//! it (see `layout_render` docs) — it is never silently presented
//! as working. Controls whose target needs a dedicated flow (add a
//! device, add a shed tier, test a channel — which needs a channel
//! pick — rotate the OTA key, Profile Studio) have no path yet and
//! stay unwired on purpose.

use serde_json::Value;
use std::collections::HashMap;

/// Which config document a `configPath` addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfigSection {
    App,
    Offgrid,
    Plugins,
}

impl ConfigSection {
    /// The daemon endpoint that serves this document.
    pub fn endpoint(self) -> &'static str {
        match self {
            ConfigSection::App => "/api/v1/config",
            ConfigSection::Offgrid => "/api/v1/offgrid/config",
            ConfigSection::Plugins => "/api/v1/plugins/config",
        }
    }
}

/// First segment of a `configPath` → its section, or `None` when the
/// path names no known document.
pub fn section_for_path(path: &str) -> Option<ConfigSection> {
    match path.split('.').next()? {
        "app" => Some(ConfigSection::App),
        "offgrid" => Some(ConfigSection::Offgrid),
        "plugins" => Some(ConfigSection::Plugins),
        _ => None,
    }
}

/// The path inside its document (`offgrid.ags.enabled` → `ags.enabled`).
pub fn subpath(path: &str) -> Option<&str> {
    path.split_once('.').map(|(_, rest)| rest)
}

/// A `configPath` is valid when it names a known section and at least
/// one field below it.
pub fn config_path_is_valid(path: &str) -> bool {
    section_for_path(path).is_some() && subpath(path).is_some_and(|s| !s.is_empty())
}

/// Button actions the renderers understand.
pub const KNOWN_ACTIONS: &[&str] = &[
    "ags:start",
    "ags:stop",
    "ags:exercise",
    "save",
    "ota:rollback",
];

pub fn action_is_valid(action: &str) -> bool {
    KNOWN_ACTIONS.contains(&action)
}

/// What a frame of layout rendering asks the app to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlAction {
    /// Stage one edit locally (flushed by `Save`).
    Stage { path: String, value: Value },
    /// Flush all staged edits, grouped by config document.
    Save,
    /// A generator command — the app two-tap gates it before firing.
    Ags { command: String },
    /// Restore the previous OTA image — the app two-tap gates it.
    OtaRollback,
}

/// Resolve the value a control should display: staged edit wins,
/// then the live config document, then `None` (fall back to the
/// widget's authored value).
pub fn resolve_config_value(
    app: Option<&Value>,
    offgrid: Option<&Value>,
    plugins: Option<&Value>,
    pending: &HashMap<String, Value>,
    path: &str,
) -> Option<Value> {
    if let Some(v) = pending.get(path) {
        return Some(v.clone());
    }
    let section = section_for_path(path)?;
    let sub = subpath(path)?;
    let doc = match section {
        ConfigSection::App => app?,
        ConfigSection::Offgrid => offgrid?,
        ConfigSection::Plugins => plugins?,
    };
    crate::settings::json_get(doc, sub).cloned()
}

/// Coerce a staged number to the field's current JSON type, so an
/// integer config field never receives `2000.0` (which the daemon
/// would reject on deserialization). Booleans pass through
/// untouched; without a current value, integral floats become ints.
pub fn coerce_for_current(value: Value, current: Option<&Value>) -> Value {
    match (&value, current) {
        (Value::Number(n), Some(Value::Number(cur))) if cur.is_i64() || cur.is_u64() => {
            let f = n.as_f64().unwrap_or(0.0).round();
            if f >= 0.0 && f <= u64::MAX as f64 {
                Value::from(f as u64)
            } else {
                Value::from(f as i64)
            }
        }
        (Value::Number(n), None) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 9e15 {
                Value::from(f as i64)
            } else {
                value
            }
        }
        _ => value,
    }
}

/// Apply staged edits to clones of the three config documents.
/// Returns `(app, offgrid, plugins)` with `Some` only for documents
/// that actually had edits.
pub fn apply_pending(
    pending: &HashMap<String, Value>,
    app: Option<&Value>,
    offgrid: Option<&Value>,
    plugins: Option<&Value>,
) -> (Option<Value>, Option<Value>, Option<Value>) {
    let mut app_out: Option<Value> = None;
    let mut offgrid_out: Option<Value> = None;
    let mut plugins_out: Option<Value> = None;
    for (path, value) in pending {
        let Some(section) = section_for_path(path) else {
            continue;
        };
        let Some(sub) = subpath(path) else {
            continue;
        };
        let (slot, base) = match section {
            ConfigSection::App => (&mut app_out, app),
            ConfigSection::Offgrid => (&mut offgrid_out, offgrid),
            ConfigSection::Plugins => (&mut plugins_out, plugins),
        };
        let Some(base) = base else { continue };
        if slot.is_none() {
            *slot = Some(base.clone());
        }
        let doc = slot.as_mut().unwrap();
        let current = crate::settings::json_get(doc, sub).cloned();
        let coerced = coerce_for_current(value.clone(), current.as_ref());
        crate::settings::json_set(doc, sub, coerced);
    }
    (app_out, offgrid_out, plugins_out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn docs() -> (Value, Value, Value) {
        (
            json!({"poll_interval_ms": 2000, "control": {"allow_ui_writes": false}}),
            json!({"ags": {"enabled": true, "start_soc_pct": 20.0}, "autonomy_reserve_soc_pct": 20.0}),
            json!({"spot_tariff": {"enabled": false}}),
        )
    }

    #[test]
    fn sections_and_validation() {
        assert_eq!(
            section_for_path("offgrid.ags.enabled"),
            Some(ConfigSection::Offgrid)
        );
        assert_eq!(
            section_for_path("app.poll_interval_ms"),
            Some(ConfigSection::App)
        );
        assert_eq!(
            section_for_path("plugins.spot_tariff.enabled"),
            Some(ConfigSection::Plugins)
        );
        assert_eq!(section_for_path("bogus.x"), None);
        // A bare section still resolves (validity needs a field below it).
        assert_eq!(section_for_path("offgrid"), Some(ConfigSection::Offgrid));
        assert!(config_path_is_valid("offgrid.ags.enabled"));
        assert!(!config_path_is_valid("offgrid"));
        assert!(!config_path_is_valid("nope.x"));
        assert_eq!(subpath("offgrid.ags.enabled"), Some("ags.enabled"));
        assert!(action_is_valid("ags:start"));
        assert!(action_is_valid("save"));
        assert!(action_is_valid("ota:rollback"));
        assert!(!action_is_valid("ags:explode"));
        assert!(!action_is_valid("save-all"));
    }

    #[test]
    fn resolve_prefers_pending_then_config_then_none() {
        let (app, offgrid, plugins) = docs();
        let mut pending = HashMap::new();
        assert_eq!(
            resolve_config_value(
                Some(&app),
                Some(&offgrid),
                Some(&plugins),
                &pending,
                "app.poll_interval_ms"
            ),
            Some(json!(2000))
        );
        assert_eq!(
            resolve_config_value(
                Some(&app),
                Some(&offgrid),
                Some(&plugins),
                &pending,
                "offgrid.ags.enabled"
            ),
            Some(json!(true))
        );
        assert_eq!(
            resolve_config_value(
                Some(&app),
                Some(&offgrid),
                Some(&plugins),
                &pending,
                "app.missing"
            ),
            None
        );
        pending.insert("app.poll_interval_ms".into(), json!(5000));
        assert_eq!(
            resolve_config_value(
                Some(&app),
                Some(&offgrid),
                Some(&plugins),
                &pending,
                "app.poll_interval_ms"
            ),
            Some(json!(5000))
        );
    }

    #[test]
    fn apply_pending_groups_by_section_and_coerces_ints() {
        let (app, offgrid, plugins) = docs();
        let mut pending = HashMap::new();
        pending.insert("app.poll_interval_ms".into(), json!(5000.0));
        pending.insert("app.control.allow_ui_writes".into(), json!(true));
        pending.insert("offgrid.ags.start_soc_pct".into(), json!(25.5));
        pending.insert("bogus.x".into(), json!(1));
        let (a, o, p) = apply_pending(&pending, Some(&app), Some(&offgrid), Some(&plugins));
        let a = a.unwrap();
        assert_eq!(a["poll_interval_ms"], json!(5000));
        assert!(
            a["poll_interval_ms"].is_u64(),
            "integer field must stay an integer"
        );
        assert_eq!(a["control"]["allow_ui_writes"], json!(true));
        let o = o.unwrap();
        assert_eq!(o["ags"]["start_soc_pct"], json!(25.5));
        assert!(p.is_none(), "no plugin edits staged");
    }

    #[test]
    fn coerce_rounds_floats_for_integer_fields() {
        assert_eq!(
            coerce_for_current(json!(2000.0), Some(&json!(2000))),
            json!(2000)
        );
        assert_eq!(
            coerce_for_current(json!(20.6), Some(&json!(20.0))),
            json!(20.6)
        );
        assert_eq!(coerce_for_current(json!(7.0), None), json!(7));
        assert_eq!(
            coerce_for_current(json!(true), Some(&json!(false))),
            json!(true)
        );
    }
}
