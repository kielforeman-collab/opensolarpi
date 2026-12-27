#[allow(unused_imports)]
use super::*;

/// Plausible physical range for a decoded metric value, keyed off the
/// canonical field name. `None` means "no opinion" (status flags, energy
/// totals, enum modes without a map) — the metric neither helps nor hurts.
pub(super) fn plausible_range(field: &str) -> Option<(f64, f64)> {
    // Order matters: specific names first (`cell_voltage_*` also contains
    // `voltage`; `battery_soc` also contains... nothing else, but be safe).
    if field.contains("cell_voltage") {
        Some((2.0, 4.5))
    } else if field.contains("soc")
        || field.contains("soh")
        || field.contains("percentage")
        || field.contains("percent")
    {
        Some((0.0, 100.0))
    } else if field.contains("frequency") {
        Some((45.0, 65.0))
    } else if field.contains("temp") {
        Some((-40.0, 120.0))
    } else if field.contains("voltage") {
        Some((0.0, 700.0))
    } else if field.contains("current") {
        Some((-400.0, 400.0))
    } else if field.contains("power") {
        Some((-60_000.0, 60_000.0))
    } else if field.contains("cycles") {
        Some((0.0, 200_000.0))
    } else if field.contains("capacity") || field.ends_with("_ah") {
        Some((0.0, 5000.0))
    } else {
        None
    }
}
pub(super) fn fmt_value(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1_000_000_000.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.2}")
    }
}
pub(super) fn space_label(space: RegisterSpace) -> &'static str {
    match space {
        RegisterSpace::Holding => "holding",
        RegisterSpace::Input => "input",
    }
}
/// Score one probe response against a profile.
///
/// `regs` are the raw register values read from `space` starting at
/// `start` (the profile's first read block, capped at
/// [`PROBE_REGISTER_COUNT`]). Returns `(confidence 0.0..=1.0, evidence)`.
///
/// Scoring:
/// - any valid Modbus response: base 0.40
/// - each metric decoding to a plausible physical value: +0.05 (max +0.35)
/// - a metric matching a known `enum_map` value: +0.10 (once)
/// - each metric decoding to an implausible value: -0.04 (max -0.12)
/// - all-zero / all-`0xFFFF` window: degenerate, fixed 0.10 — a real device
///   never reports 0 V / 0 % SOC across its whole realtime block, and
///   zero-filled reads are what a non-responding map looks like.
pub fn score_profile_match(
    profile: &DeviceProfile,
    space: RegisterSpace,
    start: u16,
    regs: &[u16],
    latency_ms: u64,
) -> (f64, Vec<String>) {
    let mut evidence = vec![format!(
        "{}@{}: {} registers responded in {}ms",
        space_label(space),
        start,
        regs.len(),
        latency_ms
    )];

    // Degenerate window: every register identical-zero or identical-0xFFFF.
    if !regs.is_empty() && (regs.iter().all(|&v| v == 0) || regs.iter().all(|&v| v == 0xFFFF)) {
        let what = if regs[0] == 0 { "0" } else { "0xFFFF" };
        evidence.push(format!(
            "all {} registers read {what} — device may be off or register map mismatch",
            regs.len()
        ));
        return (0.10, evidence);
    }

    let mut raw: HashMap<(RegisterSpace, u16), u16> = HashMap::new();
    for (idx, val) in regs.iter().enumerate() {
        raw.insert((space, start.wrapping_add(idx as u16)), *val);
    }

    let mut sane = 0usize;
    let mut insane = 0usize;
    let mut enum_matched = false;
    // (is_zero, text): zero-valued readings are real evidence (PV at night)
    // but non-zero readings are more informative, so they sort first.
    let mut sane_evidence: Vec<(bool, String)> = Vec::new();
    let mut insane_evidence: Vec<String> = Vec::new();

    for metric in &profile.metrics {
        let Some((value, raw0)) = crate::yaml_driver::decode_metric(metric, &raw) else {
            continue; // metric outside the probed window — no data, no opinion
        };
        if !metric.enum_map.is_empty() {
            if let Some(label) = metric.enum_map.get(&raw0) {
                if !enum_matched {
                    enum_matched = true;
                    evidence.push(format!(
                        "{}={} ({}) — known value",
                        metric.field, raw0, label
                    ));
                }
                sane += 1;
                continue;
            }
            // Unknown enum value: not insane (firmware may add modes), just neutral.
            continue;
        }
        match plausible_range(&metric.field) {
            Some((lo, hi)) if value >= lo && value <= hi => {
                sane += 1;
                sane_evidence.push((
                    value == 0.0,
                    format!(
                        "{}={} (plausible {}..{})",
                        metric.field,
                        fmt_value(value),
                        fmt_value(lo),
                        fmt_value(hi)
                    ),
                ));
            }
            Some((lo, hi)) => {
                insane += 1;
                if insane_evidence.len() < 3 {
                    insane_evidence.push(format!(
                        "{}={} out of plausible range {}..{}",
                        metric.field,
                        fmt_value(value),
                        fmt_value(lo),
                        fmt_value(hi)
                    ));
                }
            }
            None => {}
        }
    }

    let mut confidence = 0.40;
    confidence += (sane as f64 * 0.05).min(0.35);
    if enum_matched {
        confidence += 0.10;
    }
    confidence -= (insane as f64 * 0.04).min(0.12);
    confidence = confidence.clamp(0.05, 0.95);

    sane_evidence.sort_by_key(|(is_zero, _)| *is_zero);
    evidence.extend(sane_evidence.into_iter().take(8).map(|(_, e)| e));
    evidence.extend(insane_evidence);
    evidence.truncate(MAX_EVIDENCE_ENTRIES);
    (confidence, evidence)
}
