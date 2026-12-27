//! Split from `settings.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use serde_json::Value;

pub fn device_fields(transport_type: &str) -> Vec<FieldDef> {
    let mut f = vec![
        t("Device id (slug, no spaces/slashes)", "id", ""),
        t("Name", "name", ""),
        t("Profile id", "profile_id", "e.g. ruixu_rx12k_saj_h2"),
        b("Enabled", "enabled", ""),
        b("Allow writes to this device", "allow_writes", ""),
        t(
            "Transport type",
            "transport.type",
            "modbus_tcp | rtu_over_tcp | modbus_rtu | passive_rs485",
        ),
    ];
    match transport_type {
        "modbus_rtu" | "passive_rs485" => {
            f.push(t(
                "Serial port",
                "transport.port",
                "e.g. /dev/serial/by-id/…",
            ));
            f.push(nr("Baud rate", "transport.baud_rate", "", 300.0, 115200.0));
            f.push(nr(
                "Unit id",
                "transport.unit_id",
                "Range 1–247.",
                1.0,
                247.0,
            ));
        }
        _ => {
            f.push(t("Host", "transport.host", ""));
            f.push(nr("Port", "transport.port", "", 1.0, 65535.0));
            f.push(nr(
                "Unit id",
                "transport.unit_id",
                "Range 1–247.",
                1.0,
                247.0,
            ));
        }
    }
    f
}

pub fn channel_fields() -> Vec<FieldDef> {
    vec![
        t("Channel name", "name", ""),
        t(
            "Kind",
            "kind",
            "ntfy | gotify | telegram | discord | webhook",
        ),
        t(
            "Endpoint",
            "endpoint",
            "e.g. https://ntfy.sh/opensolarpi-alerts",
        ),
        FieldDef {
            label: "Token / secret",
            path: "token_or_secret",
            kind: "password",
            hint: "Blank keeps the stored token.",
            min: None,
            max: None,
            nullable: true,
        },
        b("Enabled", "enabled", ""),
    ]
}

pub fn tier_fields(is_dump: bool) -> Vec<FieldDef> {
    if is_dump {
        vec![
            t("Name", "name", ""),
            nr(
                "Enable above SoC %",
                "enable_above_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Disable below SoC %",
                "disable_below_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Min surplus (W)", "min_surplus_w", ""),
            n("Min dwell (s)", "min_dwell_seconds", ""),
            t("Relay kind", "relay_kind", "e.g. shelly_gen2"),
            t("Endpoint", "endpoint", "Relay URL, e.g. http://192.168.1.x"),
            n("Estimated watts", "estimated_watts", ""),
        ]
    } else {
        vec![
            t("Name", "name", ""),
            nr("Priority", "priority", "Min 1.", 1.0, 99.0),
            nr(
                "Shed below SoC %",
                "shed_below_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Restore above SoC %",
                "restore_above_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Min dwell (s)", "min_dwell_seconds", ""),
            t("Relay kind", "relay_kind", "e.g. shelly_gen2"),
            t("Endpoint", "endpoint", "Relay URL, e.g. http://192.168.1.x"),
            n("Estimated watts", "estimated_watts", ""),
        ]
    }
}

/// JSON path helpers ("a.b.c" segments).
pub fn json_get<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in path.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

pub fn json_set(v: &mut Value, path: &str, val: Value) {
    let mut segs: Vec<&str> = path.split('.').collect();
    if let Some(last) = segs.pop() {
        let mut cur = v;
        for seg in segs {
            if !cur.get(seg).map(|x| x.is_object()).unwrap_or(false) {
                if let Some(o) = cur.as_object_mut() {
                    o.insert(seg.to_string(), Value::Object(Default::default()));
                }
            }
            cur = cur.get_mut(seg).unwrap();
        }
        if let Some(o) = cur.as_object_mut() {
            o.insert(last.to_string(), val);
        }
    }
}

pub fn fmt_value(v: Option<&Value>, kind: &str) -> String {
    // Password/token fields never show the stored value.
    if kind == "password" {
        return String::new();
    }
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 {
                    format!("{}", f as i64)
                } else {
                    format!("{f}")
                }
            }
        }
        Some(Value::String(s)) => {
            if s == "***" {
                String::new()
            } else {
                s.clone()
            }
        }
        Some(other) => other.to_string(),
    }
}

/// Parse edited text back into JSON. Empty text is null for nullable
/// fields, "" for plain text fields, 0/false otherwise.
pub fn parse_value(def: &FieldDef, text: &str) -> Value {
    let text = text.trim();
    match def.kind {
        "bool" => Value::Bool(text.eq_ignore_ascii_case("true") || text == "1"),
        "num" => {
            let mut f: f64 = text.parse().unwrap_or(0.0);
            if let Some(min) = def.min {
                if f < min {
                    f = min;
                }
            }
            if let Some(max) = def.max {
                if f > max {
                    f = max;
                }
            }
            if f.fract() == 0.0 && f.abs() < 9e15 {
                Value::from(f as i64)
            } else {
                Value::from(f)
            }
        }
        "password" => {
            if text.is_empty() {
                // Sentinel: the server preserves the stored secret.
                Value::String("***".to_string())
            } else {
                Value::String(text.to_string())
            }
        }
        _ => {
            if text.is_empty() && def.nullable {
                Value::Null
            } else {
                Value::String(text.to_string())
            }
        }
    }
}

/// Validate an item the way web Settings.svelte does on commit.
pub fn validate_device(d: &Value, is_new: bool, siblings: &[Value]) -> Result<(), String> {
    let id = d.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let profile = d
        .get("profile_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if id.is_empty() || name.is_empty() || profile.is_empty() {
        return Err("Device needs an id, a name, and a profile.".into());
    }
    if id.contains(char::is_whitespace) || id.contains('/') || id.contains("..") {
        return Err("Device id must be a plain slug with no spaces, slashes, or \"..\".".into());
    }
    if is_new
        && siblings
            .iter()
            .any(|s| s.get("id").and_then(|v| v.as_str()) == Some(id))
    {
        return Err(format!("A device with id \"{id}\" already exists."));
    }
    Ok(())
}

pub fn validate_channel(c: &Value) -> Result<(), String> {
    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let ep = c
        .get("endpoint")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() || ep.is_empty() {
        return Err("Alert channel needs a name and an endpoint.".into());
    }
    Ok(())
}

pub fn validate_tier(t: &Value) -> Result<(), String> {
    let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let ep = t
        .get("endpoint")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() || ep.is_empty() {
        return Err("Load entry needs a name and a relay endpoint.".into());
    }
    Ok(())
}
