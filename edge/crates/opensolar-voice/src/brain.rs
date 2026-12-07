//! The brain: transcript → intent (plan §5, §8 Phase B2).
//!
//! B2's brain is Needle (Cactus Compute's 14 MB function-calling
//! model, Apache 2.0) — but the bench in this phase showed raw Needle
//! is not reliable enough on our exact tool set to be the sole brain:
//! over the §10 list + synonyms + out-of-list phrases it scored 24/40
//! (60%), including high-confidence wrong calls ("how's the system" →
//! alerts at 0.84; "what's string one doing" → status summary at 0.95)
//! and correct calls at very low confidence ("any alerts" at 0.09).
//! Confidence does not separate right from wrong on our tools, so no
//! threshold can fix the raw model. That is exactly the situation the
//! plan's §5 anticipates ("worth keeping as the fallback if every LLM
//! option proves flaky on tool choice"), so B2 ships a hybrid:
//!
//! 1. A write-verb guard (inside the B1 classifier) refuses
//!    write-like speech before any brain runs — Needle maps "turn the
//!    generator on" to the generator status tool at 0.96, so the guard
//!    must stay outside the model.
//! 2. The deterministic B1 classifier decides first: it is proven
//!    100% on the §10 list + synonyms, instant, and free.
//! 3. Only when the classifier says Unknown does Needle get the
//!    transcript — novel phrasings the keyword rules can't match.
//!    A Needle call below the confidence threshold is a refusal, not
//!    a guess (default 0.7; the bench's wrong guesses on ambiguous
//!    input sit below it, e.g. "how much did we make" → load_today
//!    at 0.62).
//!
//! Every outcome records which brain decided and (for Needle) its
//! confidence, so the audit log shows the split. `brain.engine` in
//! the config selects "hybrid" (default), "classifier", or "needle"
//! (pure Needle, for benching — not the shipped default).
//!
//! Needle runs as a short-lived subprocess per utterance (`needle
//! --tools tools.json --prompt ...`), like Whisper and Piper: the
//! model loads on wake and unloads after, per the plan's §1 resource
//! rule. The `needle` CLI binary (linux-arm64 on the Pi) is provided
//! by the image, not bundled in the repo; the tools file it reads is
//! generated from the embedded constant below, so the service can
//! always re-create it.

use anyhow::{anyhow, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::intent::{classify, is_write_like, Intent};

/// The eleven intent tools Needle may call, as a JSON array in the
/// shape the `needle` CLI reads (`--tools tools.json`).
///
/// These are *voice intents*, not system capabilities: Needle picks
/// one, the pipeline maps it to an `Intent`, and only the Phase A
/// read-only MCP tools ever touch the daemon. Descriptions were tuned
/// against the real model (see the bench in `tests/needle_bench.rs`);
/// tuning is fragile — "show energy" flipped between load_today and
/// show_view across description edits — which is why the hybrid keeps
/// the classifier in front.
pub const NEEDLE_TOOLS_JSON: &str = r#"[
  {"name": "solar_now", "description": "Report the current live solar power output in kilowatts right now. Only for a live reading, not for today's total and not for switching screens.", "parameters": {"type": "object", "properties": {}}},
  {"name": "charge_rate", "description": "Report the current solar charge rate: how fast the battery is charging or discharging.", "parameters": {"type": "object", "properties": {}}},
  {"name": "battery", "description": "Report the battery state of charge as a percent and remaining energy in kilowatt-hours.", "parameters": {"type": "object", "properties": {}}},
  {"name": "total_load", "description": "Report the total home load in kilowatts.", "parameters": {"type": "object", "properties": {}}},
  {"name": "generator", "description": "Report whether the generator is running or on standby, and its output if running.", "parameters": {"type": "object", "properties": {}}},
  {"name": "string_power", "description": "Report the power output of one solar string (MPPT tracker).", "parameters": {"type": "object", "properties": {"string": {"type": "integer", "minimum": 1, "maximum": 6, "description": "the 1-based solar string number"}}, "required": ["string"]}},
  {"name": "solar_today", "description": "Report today's total solar production in kilowatt-hours. Only when the user asks about today or production over the day.", "parameters": {"type": "object", "properties": {}}},
  {"name": "load_today", "description": "Report today's total home energy use in kilowatt-hours. Use this for 'how much did we use today', 'today's consumption', 'how much are we using today'. Only when the user asks about today or consumption over the day.", "parameters": {"type": "object", "properties": {}}},
  {"name": "alerts", "description": "Report any active system alerts, or that there are none.", "parameters": {"type": "object", "properties": {}}},
  {"name": "show_view", "description": "Switch the GUI screen to a named view. Use this whenever the user says 'show', 'show me', 'switch to' or 'go to' followed by a screen name. 'Power flow' is a screen name: 'show power flow' means show the overview screen, it is not a power reading.", "parameters": {"type": "object", "properties": {"view": {"type": "string", "enum": ["overview", "energy", "devices", "controls", "alerts", "settings"], "description": "the screen to show: overview is the Power Flow screen, energy is the Energy screen, devices is the Devices screen, controls is the Controls screen, alerts is the Alerts screen, settings is the Settings screen"}}, "required": ["view"]}},
  {"name": "status_summary", "description": "Report a one-line summary of the whole system: solar power, battery charge, total load, generator state.", "parameters": {"type": "object", "properties": {}}}
]"#;

/// The view names `show_view` may switch to.
pub const VIEW_NAMES: [&str; 6] = [
    "overview", "energy", "devices", "controls", "alerts", "settings",
];

/// Default confidence threshold for a Needle call (hybrid fallback and
/// pure-needle mode). Below this a Needle call is a refusal, not a
/// guess. Bench evidence: wrong guesses on ambiguous input sit below
/// it ("how much did we make" → load_today at 0.62; "string power" →
/// generator at 0.04), while the classifier catches the low-confidence
/// correct calls ("any alerts" at 0.09) before Needle ever sees them.
pub const DEFAULT_CONFIDENCE_THRESHOLD: f64 = 0.7;

/// Outcome of one brain decision.
#[derive(Debug, Clone)]
pub struct BrainOutcome {
    /// The intent, or `Refuse` for out-of-list / low-confidence input.
    pub decision: BrainDecision,
    /// Which brain decided: "classifier", "needle", or "needle-error".
    pub brain: &'static str,
    /// Needle's confidence when Needle ran, else `None`.
    pub confidence: Option<f64>,
    /// Needle's peak RAM in MB when Needle ran, else `None`.
    pub peak_ram_mb: Option<f64>,
    /// The intent Needle returned *before* the confidence gate, if
    /// Needle ran and called a tool. The bench reads this: it is the
    /// model's raw answer, while `decision` is what the service did
    /// with it (a low-confidence call becomes a refusal).
    pub needle_call: Option<Intent>,
    /// Wall time of the brain step, milliseconds.
    pub latency_ms: u128,
    /// `true` when a cloud model decided (Phase B3) — drives the
    /// LOCAL/CLOUD chip on the on-screen transcript. Local brains
    /// leave this `false`.
    pub cloud: bool,
}

/// What the brain decided to do with a transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrainDecision {
    /// Call for this intent (maps to read-only MCP tool(s) only).
    Call(Intent),
    /// Out of list, ambiguous, or below the confidence threshold:
    /// answer "I can't do that.", never guess.
    Refuse,
}

impl BrainOutcome {
    /// Build a "call this intent" outcome.
    pub fn call(intent: Intent, brain: &'static str, latency_ms: u128) -> Self {
        Self {
            decision: BrainDecision::Call(intent),
            brain,
            confidence: None,
            peak_ram_mb: None,
            needle_call: None,
            latency_ms,
            cloud: false,
        }
    }

    pub fn refuse(brain: &'static str, latency_ms: u128) -> Self {
        Self {
            decision: BrainDecision::Refuse,
            brain,
            confidence: None,
            peak_ram_mb: None,
            needle_call: None,
            latency_ms,
            cloud: false,
        }
    }
}

/// A brain: transcript in, intent (or refusal) out.
pub trait Brain: Send + Sync {
    /// Decide what a transcript means. `Err` is an infrastructure
    /// failure (binary missing, subprocess crashed) — the caller
    /// treats it as a refusal and logs it, never as an intent.
    fn decide(&self, transcript: &str) -> Result<BrainOutcome>;
    /// Human-readable engine description for logs / `--check`.
    fn describe(&self) -> String;
}

/// The B1 zero-LLM classifier, kept as the brain's deterministic
/// front (plan §5 fallback). Instant, free, proven 100% on the §10
/// list + synonyms — and it carries the write-verb guard, which must
/// run before any model sees the transcript.
pub struct ClassifierBrain;

impl Brain for ClassifierBrain {
    fn decide(&self, transcript: &str) -> Result<BrainOutcome> {
        let start = Instant::now();
        let outcome = match classify(transcript) {
            Intent::Unknown => BrainOutcome::refuse("classifier", start.elapsed().as_millis()),
            intent => BrainOutcome::call(intent, "classifier", start.elapsed().as_millis()),
        };
        Ok(outcome)
    }

    fn describe(&self) -> String {
        "zero-LLM classifier (B1, deterministic)".to_string()
    }
}

/// Map one Needle function call to an `Intent`. `None` when the tool
/// is unknown or its arguments are invalid — the caller refuses
/// rather than guessing. The grammar constrains the call, so this is
/// a safety net, not the main filter.
pub fn needle_call_to_intent(name: &str, args: &Value) -> Option<Intent> {
    match name {
        "solar_now" => Some(Intent::SolarNow),
        "charge_rate" => Some(Intent::ChargeRate),
        "battery" => Some(Intent::Battery),
        "total_load" => Some(Intent::TotalLoad),
        "generator" => Some(Intent::Generator),
        "string_power" => {
            let n = args.get("string")?.as_u64()?;
            if (1..=6).contains(&n) {
                Some(Intent::StringPower(n as u8))
            } else {
                None
            }
        }
        "solar_today" => Some(Intent::SolarToday),
        "load_today" => Some(Intent::LoadToday),
        "alerts" => Some(Intent::Alerts),
        "show_view" => {
            let view = args.get("view")?.as_str()?;
            if VIEW_NAMES.contains(&view) {
                // Leak the validated name: the set is fixed and tiny.
                let leaked: &'static str = VIEW_NAMES.iter().find(|v| **v == view).unwrap();
                Some(Intent::ShowView(leaked))
            } else {
                None
            }
        }
        "status_summary" => Some(Intent::StatusSummary),
        _ => None,
    }
}

/// Parse a Needle `--prompt` stdout blob into (intent, confidence,
/// peak RAM). The CLI prints exactly one JSON object; `json_of`-style
/// scanning tolerates leading chatter. `None` intent means the model
/// refused (empty `function_calls`) or the call is unusable.
pub fn parse_needle_output(stdout: &str) -> Result<(Option<Intent>, Option<f64>, Option<f64>)> {
    let start = stdout.find('{').ok_or_else(|| {
        anyhow!(
            "needle output has no JSON object: {}",
            stdout.chars().take(200).collect::<String>()
        )
    })?;
    let v: Value = serde_json::from_str(&stdout[start..])
        .map_err(|e| anyhow!("needle output is not JSON: {e}"))?;
    if v.get("type").and_then(Value::as_str) != Some("call") {
        return Err(anyhow!(
            "needle returned unexpected type: {}",
            v.get("type").cloned().unwrap_or(Value::Null)
        ));
    }
    let confidence = v.get("confidence").and_then(Value::as_f64);
    let peak_ram_mb = v.get("peak_ram_mb").and_then(Value::as_f64);
    let calls = v
        .get("function_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(first) = calls.into_iter().next() else {
        return Ok((None, confidence, peak_ram_mb)); // empty call = refusal
    };
    let name = first.get("name").and_then(Value::as_str).unwrap_or("");
    let args = first.get("arguments").cloned().unwrap_or(Value::Null);
    Ok((needle_call_to_intent(name, &args), confidence, peak_ram_mb))
}

/// Needle via its CLI binary (`needle --tools tools.json --prompt ...`).
/// One subprocess per utterance; the model loads and unloads with it
/// (plan §1). The binary is provided by the image, not the repo.
pub struct NeedleBrain {
    /// `needle` binary: a bare name on PATH, or a path.
    pub binary: String,
    /// tools.json path (written from `NEEDLE_TOOLS_JSON` at startup).
    pub tools_path: PathBuf,
    /// Persisted tool-embedding index, if configured. Rebuilt when
    /// the tool set changes; makes repeat calls faster.
    pub tool_index: Option<PathBuf>,
    /// Below this confidence a Needle call is a refusal.
    pub confidence_threshold: f64,
}

impl NeedleBrain {
    pub fn new(
        binary: &str,
        tools_path: &Path,
        tool_index: Option<PathBuf>,
        confidence_threshold: f64,
    ) -> Self {
        Self {
            binary: binary.to_string(),
            tools_path: tools_path.to_path_buf(),
            tool_index,
            confidence_threshold,
        }
    }

    /// Is the binary runnable? A bare name is looked up on PATH; a
    /// path (contains '/') is checked as a file.
    pub fn binary_present(&self) -> bool {
        if self.binary.contains('/') {
            return Path::new(&self.binary).exists();
        }
        std::env::var("PATH")
            .unwrap_or_default()
            .split(':')
            .any(|d| Path::new(d).join(&self.binary).exists())
    }
}

impl Brain for NeedleBrain {
    fn decide(&self, transcript: &str) -> Result<BrainOutcome> {
        let start = Instant::now();
        if !self.tools_path.exists() {
            return Err(anyhow!(
                "needle tools file not found: {} (the service writes it at startup)",
                self.tools_path.display()
            ));
        }
        let mut cmd = Command::new(&self.binary);
        cmd.arg("--tools").arg(&self.tools_path);
        if let Some(idx) = &self.tool_index {
            cmd.arg("--tool-index").arg(idx);
        }
        cmd.arg("--prompt").arg(transcript);
        let out = cmd.output().map_err(|e| {
            anyhow!(
                "run needle `{}`: {e} (is Needle installed? see README)",
                self.binary
            )
        })?;
        let ms = start.elapsed().as_millis();
        if !out.status.success() {
            return Err(anyhow!(
                "needle failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            ));
        }
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let (intent, confidence, peak_ram_mb) = parse_needle_output(&stdout)?;
        let mut outcome = match intent.clone() {
            Some(i) => BrainOutcome::call(i, "needle", ms),
            None => BrainOutcome::refuse("needle", ms),
        };
        outcome.confidence = confidence;
        outcome.peak_ram_mb = peak_ram_mb;
        outcome.needle_call = intent;
        // Confidence gate: a low-confidence call is a refusal, not a
        // guess. The bench shows confidence is uncalibrated on our
        // tools, so this only trims the worst guesses — the hybrid's
        // classifier front is what keeps the §10 list exact.
        if let (BrainDecision::Call(_), Some(c)) = (&outcome.decision, confidence) {
            if c < self.confidence_threshold {
                outcome.decision = BrainDecision::Refuse;
            }
        }
        Ok(outcome)
    }

    fn describe(&self) -> String {
        format!(
            "needle {} (tools {}, threshold {})",
            self.binary,
            self.tools_path.display(),
            self.confidence_threshold
        )
    }
}

/// The B2 brain: classifier first, Needle only for what the
/// classifier can't match. `needle` is `None` when the binary is
/// absent — the service still works, classifier-only, and says so
/// at startup (and in `--check`). Boxed as a trait so tests can
/// inject a stub Needle.
///
/// Phase B3: `cloud` slots in where Needle sits — the LLM step.
/// When the cloud brain is present *and* the monitor says the
/// provider is reachable, novel phrasing goes to the cloud model;
/// when offline, or when the cloud call fails, it falls back to
/// local Needle (plan §11, per-request, no restart). The classifier
/// still answers the §10 list itself in both modes — instant, exact,
/// free — so the cloud only ever sees what the deterministic rules
/// can't match.
pub struct HybridBrain {
    pub needle: Option<Box<dyn Brain>>,
    pub cloud: Option<Box<dyn Brain>>,
    pub monitor: Option<crate::cloud::ConnectivityMonitor>,
}

impl HybridBrain {
    pub fn new(needle: Option<Box<dyn Brain>>) -> Self {
        Self {
            needle,
            cloud: None,
            monitor: None,
        }
    }

    pub fn with_cloud(
        needle: Option<Box<dyn Brain>>,
        cloud: Box<dyn Brain>,
        monitor: crate::cloud::ConnectivityMonitor,
    ) -> Self {
        Self {
            needle,
            cloud: Some(cloud),
            monitor: Some(monitor),
        }
    }
}

impl Brain for HybridBrain {
    fn decide(&self, transcript: &str) -> Result<BrainOutcome> {
        // The write-verb guard is final: write-like speech never
        // reaches Needle, which would map it to a status tool — and
        // never reaches a cloud model either, which could be talked
        // into more than the tool list allows.
        if is_write_like(transcript) {
            return Ok(BrainOutcome::refuse("classifier", 0));
        }
        // Classifier first: instant, deterministic, proven on §10.
        let via_classifier = ClassifierBrain.decide(transcript)?;
        if matches!(via_classifier.decision, BrainDecision::Call(_)) {
            return Ok(via_classifier);
        }
        // Classifier can't match it — novel phrasing, or out of list.
        // The LLM step: cloud when online, local Needle when not.
        if let Some(cloud) = &self.cloud {
            let online = self.monitor.as_ref().map(|m| m.is_online()).unwrap_or(true);
            if online {
                match cloud.decide(transcript) {
                    Ok(outcome) => return Ok(outcome),
                    Err(e) => {
                        eprintln!("voice: cloud brain failed ({e}); falling back to local");
                    }
                }
            }
        }
        // Local Needle, or the classifier's refusal when it is absent.
        // A missing/broken Needle is a refusal, not a crash: the
        // classifier already said "I can't do that."
        let Some(needle) = &self.needle else {
            return Ok(via_classifier);
        };
        match needle.decide(transcript) {
            Ok(outcome) => Ok(outcome),
            Err(e) => {
                eprintln!("voice: needle failed ({e}); refusing");
                Ok(BrainOutcome::refuse(
                    "needle-error",
                    via_classifier.latency_ms,
                ))
            }
        }
    }

    fn describe(&self) -> String {
        let local = match &self.needle {
            Some(n) => format!("hybrid (classifier + {})", n.describe()),
            None => "hybrid (classifier only — needle not installed)".to_string(),
        };
        match &self.cloud {
            Some(c) => format!("{local} + cloud {}", c.describe()),
            None => local,
        }
    }
}

/// Test / proof brain: always returns a fixed decision.
pub struct StubBrain {
    pub decision: BrainDecision,
}

impl Brain for StubBrain {
    fn decide(&self, _transcript: &str) -> Result<BrainOutcome> {
        Ok(match &self.decision {
            BrainDecision::Call(intent) => BrainOutcome::call(intent.clone(), "stub", 0),
            BrainDecision::Refuse => BrainOutcome::refuse("stub", 0),
        })
    }

    fn describe(&self) -> String {
        "stub brain (fixed decision)".to_string()
    }
}

/// Write the embedded tools file to `path` when it is missing or
/// stale. The service calls this at startup; `--check` then verifies
/// the file exists. Returns `true` when the file was (re)written.
pub fn ensure_needle_tools(path: &Path) -> Result<bool> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == NEEDLE_TOOLS_JSON {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write temp + rename (F5 race fix): a direct write lets a second
    // voice process starting at the same moment hand Needle a partial
    // `needle-tools.json`. The rename is atomic on the same filesystem.
    // The tmp name is unique per call (pid + nanos) so concurrent
    // writers in one process cannot share it either.
    let tmp = path.with_extension(format!(
        "json.tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if let Err(e) =
        std::fs::write(&tmp, NEEDLE_TOOLS_JSON).and_then(|_| std::fs::rename(&tmp, path))
    {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tools_json_parses_and_lists_eleven() {
        let v: Value = serde_json::from_str(NEEDLE_TOOLS_JSON).unwrap();
        let tools = v.as_array().unwrap();
        assert_eq!(tools.len(), 11);
        for t in tools {
            assert!(t.get("name").is_some(), "{t}");
            assert!(t.get("description").is_some(), "{t}");
        }
    }

    #[test]
    fn needle_calls_map_to_intents() {
        assert_eq!(
            needle_call_to_intent("solar_now", &json!({})),
            Some(Intent::SolarNow)
        );
        assert_eq!(
            needle_call_to_intent("string_power", &json!({"string": 3})),
            Some(Intent::StringPower(3))
        );
        assert_eq!(
            needle_call_to_intent("show_view", &json!({"view": "energy"})),
            Some(Intent::ShowView("energy"))
        );
        // Invalid arguments are refused, never guessed.
        assert_eq!(needle_call_to_intent("string_power", &json!({})), None);
        assert_eq!(
            needle_call_to_intent("string_power", &json!({"string": 9})),
            None
        );
        assert_eq!(
            needle_call_to_intent("string_power", &json!({"string": 0})),
            None
        );
        assert_eq!(
            needle_call_to_intent("show_view", &json!({"view": "weather"})),
            None
        );
        assert_eq!(needle_call_to_intent("show_view", &json!({})), None);
        assert_eq!(needle_call_to_intent("set_generator", &json!({})), None);
        assert_eq!(needle_call_to_intent("get_metrics", &json!({})), None);
    }

    fn needle_json(calls: Value, confidence: f64) -> String {
        json!({
            "type": "call", "success": true, "error": null, "error_code": null,
            "function_calls": calls,
            "reasoning": null, "confidence": confidence,
            "prefill_tps": 120.0, "decode_tps": 50.0, "peak_ram_mb": 25.0,
        })
        .to_string()
    }

    #[test]
    fn parse_valid_call_and_empty_call() {
        let (intent, conf, ram) = parse_needle_output(&needle_json(
            json!([{"name": "battery", "arguments": {}}]),
            0.9,
        ))
        .unwrap();
        assert_eq!(intent, Some(Intent::Battery));
        assert_eq!(conf, Some(0.9));
        assert_eq!(ram, Some(25.0));
        // Empty call = refusal (Needle's off-topic contract).
        let (intent, _, _) = parse_needle_output(&needle_json(json!([]), 0.99)).unwrap();
        assert_eq!(intent, None);
    }

    #[test]
    fn parse_rejects_non_json_and_wrong_type() {
        assert!(parse_needle_output("no json here").is_err());
        let bad = json!({"type": "respond", "function_calls": []}).to_string();
        assert!(parse_needle_output(&bad).is_err());
        // Unknown tool in the call parses to None (refuse), not a crash.
        let (intent, _, _) = parse_needle_output(&needle_json(
            json!([{"name": "set_generator", "arguments": {}}]),
            0.99,
        ))
        .unwrap();
        assert_eq!(intent, None);
    }

    #[test]
    fn classifier_brain_matches_and_refuses() {
        let b = ClassifierBrain;
        assert_eq!(
            b.decide("what's the battery at").unwrap().decision,
            BrainDecision::Call(Intent::Battery)
        );
        assert_eq!(
            b.decide("turn the generator on").unwrap().decision,
            BrainDecision::Refuse
        );
    }

    #[test]
    fn hybrid_uses_classifier_when_it_matches() {
        // Needle is absent here: the hybrid must still answer §10
        // commands from the classifier alone.
        let b = HybridBrain::new(None);
        let out = b.decide("how's the system").unwrap();
        assert_eq!(out.decision, BrainDecision::Call(Intent::StatusSummary));
        assert_eq!(out.brain, "classifier");
        let out = b.decide("what's the weather").unwrap();
        assert_eq!(out.decision, BrainDecision::Refuse);
    }

    #[test]
    fn hybrid_falls_back_to_needle_for_novel_phrasing() {
        // A stub Needle that answers what the classifier can't: the
        // hybrid must take the stub's call for a novel phrase and
        // keep the classifier's call for a §10 phrase.
        struct FixedNeedle;
        impl Brain for FixedNeedle {
            fn decide(&self, _t: &str) -> Result<BrainOutcome> {
                Ok(BrainOutcome::call(Intent::Battery, "needle", 5))
            }
            fn describe(&self) -> String {
                "fixed needle stub".to_string()
            }
        }
        let b = HybridBrain::new(Some(Box::new(FixedNeedle)));
        // §10 phrase: classifier wins, Needle never consulted.
        let out = b.decide("show devices").unwrap();
        assert_eq!(
            out.decision,
            BrainDecision::Call(Intent::ShowView("devices"))
        );
        assert_eq!(out.brain, "classifier");
        // Novel phrasing (classifier Unknown): the stub's call wins.
        let out = b.decide("how full is the power wall").unwrap();
        assert_eq!(out.decision, BrainDecision::Call(Intent::Battery));
        assert_eq!(out.brain, "needle");
    }

    #[test]
    fn hybrid_refuses_when_needle_fails() {
        struct BrokenNeedle;
        impl Brain for BrokenNeedle {
            fn decide(&self, _t: &str) -> Result<BrainOutcome> {
                Err(anyhow!("needle crashed"))
            }
            fn describe(&self) -> String {
                "broken needle stub".to_string()
            }
        }
        let b = HybridBrain::new(Some(Box::new(BrokenNeedle)));
        // A broken Needle is a refusal, not a crash of the service.
        let out = b.decide("how full is the power wall").unwrap();
        assert_eq!(out.decision, BrainDecision::Refuse);
        assert_eq!(out.brain, "needle-error");
    }

    #[test]
    fn write_like_never_reaches_needle() {
        // Needle maps "turn the generator on" to the generator status
        // tool at 0.96 — so the guard must be final. A stub Needle
        // that answers everything must never see write-like speech.
        struct AnswerEverything;
        impl Brain for AnswerEverything {
            fn decide(&self, _t: &str) -> Result<BrainOutcome> {
                Ok(BrainOutcome::call(Intent::Generator, "needle", 1))
            }
            fn describe(&self) -> String {
                "answer-everything stub".to_string()
            }
        }
        let b = HybridBrain::new(Some(Box::new(AnswerEverything)));
        for phrase in [
            "turn the generator on",
            "start the generator",
            "set the battery to 80 percent",
            "switch on the generator",
        ] {
            let out = b.decide(phrase).unwrap();
            assert_eq!(out.decision, BrainDecision::Refuse, "phrase: {phrase:?}");
            assert_eq!(out.brain, "classifier");
        }
    }

    #[test]
    fn hybrid_cloud_answers_novel_phrasing_and_falls_back() {
        use crate::cloud::ConnectivityMonitor;
        struct CloudStub {
            fail: bool,
        }
        impl Brain for CloudStub {
            fn decide(&self, _t: &str) -> Result<BrainOutcome> {
                if self.fail {
                    return Err(anyhow!("cloud down"));
                }
                let mut out = BrainOutcome::call(Intent::Battery, "cloud-test", 3);
                out.cloud = true;
                Ok(out)
            }
            fn describe(&self) -> String {
                "cloud stub".to_string()
            }
        }
        struct LocalStub;
        impl Brain for LocalStub {
            fn decide(&self, _t: &str) -> Result<BrainOutcome> {
                Ok(BrainOutcome::call(Intent::Battery, "needle", 4))
            }
            fn describe(&self) -> String {
                "local stub".to_string()
            }
        }
        // Online: cloud answers the novel phrase.
        let monitor = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
        monitor.set_for_test(true);
        let b = HybridBrain::with_cloud(
            Some(Box::new(LocalStub)),
            Box::new(CloudStub { fail: false }),
            monitor.clone(),
        );
        let out = b.decide("how full is the power wall").unwrap();
        assert_eq!(out.decision, BrainDecision::Call(Intent::Battery));
        assert!(out.cloud);
        assert_eq!(out.brain, "cloud-test");
        // Cloud failing falls back to local Needle, same phrase.
        let b = HybridBrain::with_cloud(
            Some(Box::new(LocalStub)),
            Box::new(CloudStub { fail: true }),
            monitor.clone(),
        );
        let out = b.decide("how full is the power wall").unwrap();
        assert_eq!(out.decision, BrainDecision::Call(Intent::Battery));
        assert!(!out.cloud);
        assert_eq!(out.brain, "needle");
        // Offline: cloud is never consulted, local answers.
        monitor.set_for_test(false);
        let b = HybridBrain::with_cloud(
            Some(Box::new(LocalStub)),
            Box::new(CloudStub { fail: false }),
            monitor,
        );
        let out = b.decide("how full is the power wall").unwrap();
        assert_eq!(out.brain, "needle");
        assert!(!out.cloud);
        // Write-like speech never reaches the cloud either.
        let monitor = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
        monitor.set_for_test(true);
        let b = HybridBrain::with_cloud(
            Some(Box::new(LocalStub)),
            Box::new(CloudStub { fail: false }),
            monitor,
        );
        let out = b.decide("turn the generator on").unwrap();
        assert_eq!(out.decision, BrainDecision::Refuse);
        assert!(!out.cloud);
    }

    #[test]
    fn ensure_tools_writes_once_and_is_stable() {
        let dir = std::env::temp_dir().join(format!("needle-tools-test-{}", std::process::id()));
        let path = dir.join("needle-tools.json");
        assert!(ensure_needle_tools(&path).unwrap());
        assert!(!ensure_needle_tools(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), NEEDLE_TOOLS_JSON);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_tools_concurrent_writers_never_leave_partial_file() {
        // F5: two voice processes starting together used to hand Needle
        // a partial `needle-tools.json` via a direct write. Concurrent
        // writers must always leave either the old or the new complete
        // file — never a torn one.
        let dir = std::env::temp_dir().join(format!(
            "needle-tools-concurrent-test-{}",
            std::process::id()
        ));
        let path = dir.join("needle-tools.json");
        let path = std::sync::Arc::new(path);
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let p = std::sync::Arc::clone(&path);
                std::thread::spawn(move || ensure_needle_tools(&p))
            })
            .collect();
        for h in handles {
            assert!(h.join().unwrap().is_ok());
        }
        assert_eq!(
            std::fs::read_to_string(path.as_ref()).unwrap(),
            NEEDLE_TOOLS_JSON
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
