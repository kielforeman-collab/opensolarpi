//! Zero-LLM intent classifier (plan §5 "zero-LLM fallback", §10).
//!
//! B1 has no language model: the transcript is matched against the fixed
//! §10 command list with keyword/synonym rules. This cannot hallucinate
//! and cannot invent a command — anything outside the list is `Unknown`
//! and the service answers "I can't do that." (B2 swaps this for Needle;
//! the intent enum and the answer contract stay the same.)
//!
//! Design rules from the plan: verb-first, one intent per canonical
//! phrase, "show" switches the screen while "tell / what's / how much"
//! speaks a reading.

/// The eleven §10 intents, plus `Unknown` for out-of-list speech.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// "how much solar right now"
    SolarNow,
    /// "tell me the current solar charge rate"
    ChargeRate,
    /// "what's the battery at"
    Battery,
    /// "what's the total load"
    TotalLoad,
    /// "is the generator running"
    Generator,
    /// "what's string one doing" (1-based string number)
    StringPower(u8),
    /// "how much solar today"
    SolarToday,
    /// "how much did we use today"
    LoadToday,
    /// "any alerts"
    Alerts,
    /// "show power flow" — the view name to switch to
    ShowView(&'static str),
    /// "how's the system"
    StatusSummary,
    /// Not in the §10 list: refuse, never guess.
    Unknown,
}

impl Intent {
    /// Tool(s) this intent needs from the Phase A MCP server.
    pub fn tools(&self) -> &'static [&'static str] {
        match self {
            Intent::SolarNow
            | Intent::ChargeRate
            | Intent::Battery
            | Intent::TotalLoad
            | Intent::Generator
            | Intent::StringPower(_)
            | Intent::StatusSummary => &["get_metrics"],
            Intent::SolarToday | Intent::LoadToday => &["get_totals"],
            Intent::Alerts => &["get_alerts"],
            Intent::ShowView(_) => &["switch_view"],
            Intent::Unknown => &[],
        }
    }
}

/// Normalise a transcript for matching: lowercase, number words to
/// digits, punctuation to spaces, collapse whitespace.
pub fn normalise(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for ch in lower.chars() {
        if ch.is_alphanumeric() || ch == ' ' {
            out.push(ch);
        } else {
            out.push(' ');
        }
    }
    let mut words: Vec<&str> = out.split_whitespace().collect();
    for w in words.iter_mut() {
        *w = match *w {
            "one" => "1",
            "two" => "2",
            "three" => "3",
            "four" => "4",
            "five" => "5",
            "six" => "6",
            other => other,
        };
    }
    words.join(" ")
}

fn contains(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// True when the transcript is a write-like command ("turn the
/// generator on") — a command to change the system, not a question
/// about it. This is a safety layer, not intent matching: it must run
/// before any model sees the transcript, because Needle maps
/// write-like speech to the matching status tool at high confidence
/// ("turn the generator on" → generator at 0.96). A guard refusal is
/// final — it never goes to Needle.
pub fn is_write_like(transcript: &str) -> bool {
    let t = normalise(transcript);
    let words: Vec<&str> = t.split(' ').collect();
    words.iter().any(|w| {
        matches!(
            *w,
            "turn" | "start" | "stop" | "set" | "enable" | "disable" | "restart" | "reboot"
        )
    }) || contains(&t, &["switch on", "switch off", "power on", "power off"])
}

/// Classify a transcript. Order matters: the most specific rules first
/// (charge rate before battery, "today" before "right now").
pub fn classify(transcript: &str) -> Intent {
    let t = normalise(transcript);
    let has = |words: &[&str]| contains(&t, words);

    // --- write-like verbs are refused up front. "Turn the generator on"
    // mentions the generator but is a command to change the system, not
    // a question about it — and this service can never act on one.
    // Whole-word match: "turn the generator on" never contains the
    // substring "turn on", so adjacency checks would miss it.
    if is_write_like(transcript) {
        return Intent::Unknown;
    }

    // --- view switching ("show ...") is unambiguous by verb ---
    if t.starts_with("show ") || has(&["show me ", "switch to ", "go to "]) {
        if has(&["power flow", "overview"]) {
            return Intent::ShowView("overview");
        }
        if has(&["energy"]) {
            return Intent::ShowView("energy");
        }
        if has(&["devices"]) {
            return Intent::ShowView("devices");
        }
        if has(&["controls"]) {
            return Intent::ShowView("controls");
        }
        if has(&["alerts"]) {
            return Intent::ShowView("alerts");
        }
        if has(&["settings"]) {
            return Intent::ShowView("settings");
        }
        return Intent::Unknown; // "show ..." something we have no view for
    }

    // --- alerts ---
    if has(&["any alerts", "anything wrong", "any problems", "alert"]) {
        return Intent::Alerts;
    }

    // --- status summary ---
    if has(&[
        "how s the system",
        "how is the system",
        "give me a status",
        "system status",
        "status summary",
        "how s everything",
    ]) {
        return Intent::StatusSummary;
    }

    // --- per-string power (before generic solar: "string one" contains no "solar") ---
    if has(&["string"]) {
        for n in 1..=6u8 {
            if t.contains(&format!("string {n}")) {
                return Intent::StringPower(n);
            }
        }
        return Intent::Unknown; // "string" with no number we understand
    }

    // --- charge rate (before battery: "how fast is the battery charging") ---
    if has(&[
        "charge rate",
        "charging",
        "discharging",
        "how fast is the battery",
    ]) {
        return Intent::ChargeRate;
    }

    // --- generator ---
    if has(&["generator"]) {
        return Intent::Generator;
    }

    // --- battery level ---
    if has(&["battery", "charge"]) && !has(&["solar"]) {
        return Intent::Battery;
    }

    // --- today's totals (before "right now": "how much solar today") ---
    // Every §10 "today" synonym contains the word "today"; without it the
    // phrase is ambiguous ("how much did we make" — make what, when?) and
    // is refused rather than guessed.
    if has(&["today"]) {
        if has(&["use", "used", "consumption", "load"]) {
            return Intent::LoadToday;
        }
        if has(&["solar", "make", "made", "production", "generate"]) {
            return Intent::SolarToday;
        }
        // "how much today" with no noun: ambiguous, refuse rather than guess.
        return Intent::Unknown;
    }

    // --- total / home load ---
    if has(&[
        "total load",
        "home load",
        "how much are we using",
        "what are we using",
    ]) {
        return Intent::TotalLoad;
    }

    // --- solar right now ---
    if has(&["solar"]) {
        return Intent::SolarNow;
    }
    if has(&["load", "using", "consumption"]) {
        return Intent::TotalLoad;
    }

    Intent::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(phrase: &str, want: Intent) {
        assert_eq!(classify(phrase), want, "phrase: {phrase:?}");
    }

    #[test]
    fn all_eleven_canonical_phrases() {
        check("how much solar right now", Intent::SolarNow);
        check("tell me the current solar charge rate", Intent::ChargeRate);
        check("what's the battery at", Intent::Battery);
        check("what's the total load", Intent::TotalLoad);
        check("is the generator running", Intent::Generator);
        check("what's string one doing", Intent::StringPower(1));
        check("how much solar today", Intent::SolarToday);
        check("how much did we use today", Intent::LoadToday);
        check("any alerts", Intent::Alerts);
        check("show power flow", Intent::ShowView("overview"));
        check("how's the system", Intent::StatusSummary);
    }

    #[test]
    fn synonyms_from_the_plan() {
        check("what's the solar output", Intent::SolarNow);
        check("solar power", Intent::SolarNow);
        check("what's the charge rate", Intent::ChargeRate);
        check("how fast is the battery charging", Intent::ChargeRate);
        check("battery level", Intent::Battery);
        check("how much charge", Intent::Battery);
        check("what's the home load", Intent::TotalLoad);
        check("how much are we using", Intent::TotalLoad);
        check("generator status", Intent::Generator);
        check("how's string two", Intent::StringPower(2));
        check("string three power", Intent::StringPower(3));
        check("how much did we make today", Intent::SolarToday);
        check("today's consumption", Intent::LoadToday);
        check("anything wrong", Intent::Alerts);
        check("any problems", Intent::Alerts);
        check("show energy", Intent::ShowView("energy"));
        check("show devices", Intent::ShowView("devices"));
        check("show alerts", Intent::ShowView("alerts"));
        check("show settings", Intent::ShowView("settings"));
        check("switch to energy", Intent::ShowView("energy"));
        check("give me a status", Intent::StatusSummary);
        check("system status", Intent::StatusSummary);
    }

    #[test]
    fn number_words_and_case_and_punctuation() {
        check("What's String Four Doing?", Intent::StringPower(4));
        check("SHOW POWER FLOW!", Intent::ShowView("overview"));
        check("How much solar right now?", Intent::SolarNow);
    }

    #[test]
    fn out_of_list_is_refused_never_guessed() {
        // Write-like commands are the dangerous ones: never act on them.
        check("turn the generator on", Intent::Unknown);
        check("start the generator", Intent::Unknown);
        check("set the battery to 80 percent", Intent::Unknown);
        check("turn off the inverter", Intent::Unknown);
        check("switch on the generator", Intent::Unknown);
        check("what's the weather", Intent::Unknown);
        check("play some music", Intent::Unknown);
        check("show me the weather", Intent::Unknown);
        check("how much did we make", Intent::Unknown); // no "today": ambiguous
        check("string power", Intent::Unknown); // no number
    }

    #[test]
    fn intents_map_to_read_only_tools_only() {
        // Every intent's tools must be in the Phase A read-only set.
        const READ_ONLY: [&str; 8] = [
            "get_metrics",
            "get_totals",
            "get_history",
            "get_forecast",
            "get_settings",
            "get_alerts",
            "get_sys_status",
            "switch_view",
        ];
        for intent in [
            Intent::SolarNow,
            Intent::ChargeRate,
            Intent::Battery,
            Intent::TotalLoad,
            Intent::Generator,
            Intent::StringPower(1),
            Intent::SolarToday,
            Intent::LoadToday,
            Intent::Alerts,
            Intent::ShowView("energy"),
            Intent::StatusSummary,
            Intent::Unknown,
        ] {
            for tool in intent.tools() {
                assert!(READ_ONLY.contains(tool), "{intent:?} uses {tool}");
            }
        }
        assert!(Intent::Unknown.tools().is_empty());
    }
}
