//! Cloud brain + cloud TTS with local fallback (plan §8 Phase B3,
//! §11, §12).
//!
//! Shape (plan §11): when the Pi has internet, the LLM step may go to
//! a cloud provider's model — any provider, via the OpenAI-compatible
//! chat API, bring-your-own key — while wake word and STT stay local.
//! When the internet drops, the same commands are answered by local
//! Needle automatically. The fallback is per-request: each question
//! checks connectivity first; a failed cloud call retries once, then
//! goes local. No restart, no settings change. Off by default
//! (`cloud.enabled = false`); nothing here runs until Kiel enables it.
//!
//! What leaves the Pi in cloud mode: the transcribed text of the
//! question only. The cloud model sees the same 11 read-only intent
//! tools the local model sees, and its answer is mapped through the
//! same `needle_call_to_intent` gate — a model that returns free text
//! instead of a tool call is a refusal, never a spoken answer. Audio
//! stays on the Pi unless cloud STT is explicitly enabled (default:
//! never — and this phase does not implement cloud STT at all).
//!
//! Transport is `curl` as a subprocess (no new crates — the registry
//! is not reachable from the build VM, and `curl` ships on Raspberry
//! Pi OS). API keys never appear on a command line or in a log: they
//! travel in a `curl -K` config file written with mode 0600 and
//! deleted right after the call. `SecretString` (config.rs) keeps them
//! out of `--print-config` too.
//!
//! Cloud TTS (§12) follows the same pattern: when online, spoken
//! replies may use a cloud voice; when offline, Piper speaks instead.
//! Only the reply *text* leaves the Pi — never audio of Kiel.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::brain::{needle_call_to_intent, Brain, BrainOutcome, NEEDLE_TOOLS_JSON};
use crate::config::SecretString;
use crate::intent::Intent;

/// One cloud LLM provider preset (plan §11). Every preset speaks the
/// OpenAI-compatible chat completions API at `{base_url}/chat/completions`.
pub struct CloudProvider {
    /// Preset name, as used in `cloud.provider`.
    pub name: &'static str,
    /// Base URL for the OpenAI-compatible API.
    pub base_url: &'static str,
    /// Default model when `cloud.model` is unset.
    pub default_model: &'static str,
    /// Environment variable holding the provider's API key ("" = none
    /// needed — Ollama on the LAN).
    pub key_env: &'static str,
}

/// The presets. Claude is deliberately absent as a native preset: its
/// API is not OpenAI-compatible, so Claude runs through the
/// `openrouter` preset (documented in the README). Grok runs natively
/// through xAI's OpenAI-compatible endpoint.
pub const CLOUD_PROVIDERS: &[CloudProvider] = &[
    CloudProvider {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
        key_env: "OPENAI_API_KEY",
    },
    CloudProvider {
        name: "grok",
        base_url: "https://api.x.ai/v1",
        default_model: "grok-4",
        key_env: "XAI_API_KEY",
    },
    CloudProvider {
        name: "gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
        key_env: "GEMINI_API_KEY",
    },
    CloudProvider {
        name: "mistral",
        base_url: "https://api.mistral.ai/v1",
        default_model: "mistral-small-latest",
        key_env: "MISTRAL_API_KEY",
    },
    CloudProvider {
        name: "deepseek",
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
        key_env: "DEEPSEEK_API_KEY",
    },
    CloudProvider {
        name: "openrouter",
        base_url: "https://openrouter.ai/api/v1",
        default_model: "anthropic/claude-sonnet-4",
        key_env: "OPENROUTER_API_KEY",
    },
    CloudProvider {
        name: "ollama",
        base_url: "http://127.0.0.1:11434/v1",
        default_model: "llama3.2",
        key_env: "",
    },
];

/// Look up a preset by name. `None` for an unknown provider — the
/// caller fails loudly instead of guessing an endpoint.
pub fn cloud_provider(name: &str) -> Option<&'static CloudProvider> {
    CLOUD_PROVIDERS.iter().find(|p| p.name == name)
}

/// System prompt for the cloud brain: the model maps speech to one of
/// the 11 read-only intent tools, or calls nothing. It cannot do more
/// than the local model — same tools, same scope guard.
pub const CLOUD_SYSTEM_PROMPT: &str = "You are the voice brain of OpenSolarPi, a solar power monitoring system. Map the user's spoken request to exactly one of the provided tools. Call a tool only when the request matches it. If the request matches no tool, call no tool. You cannot change anything: every tool is a read-only status query or a screen switch. Never answer in free text.";

fn tools_as_openai_functions() -> Result<Vec<Value>> {
    let tools: Vec<Value> = serde_json::from_str(NEEDLE_TOOLS_JSON)?;
    Ok(tools
        .into_iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["parameters"],
                }
            })
        })
        .collect())
}

/// Build the chat-completions request body for one transcript.
pub fn chat_request_json(model: &str, transcript: &str) -> Result<Value> {
    Ok(json!({
        "model": model,
        "messages": [
            {"role": "system", "content": CLOUD_SYSTEM_PROMPT},
            {"role": "user", "content": transcript},
        ],
        "tools": tools_as_openai_functions()?,
        "tool_choice": "auto",
        "temperature": 0,
    }))
}

/// Parse a chat-completions response into an intent. `Ok(None)` means
/// the model called no tool — a refusal, never a free-text answer.
/// A model that returns free text instead of a tool call is refused
/// the same way: the brain only ever returns intents, and the reply
/// text always comes from the local answer formatter.
pub fn parse_chat_response(body: &str) -> Result<Option<Intent>> {
    let v: Value =
        serde_json::from_str(body).map_err(|e| anyhow!("cloud brain response is not JSON: {e}"))?;
    if let Some(err) = v.get("error") {
        return Err(anyhow!(
            "cloud brain API error: {}",
            err.get("message").cloned().unwrap_or(err.clone())
        ));
    }
    let msg = &v["choices"][0]["message"];
    let calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(first) = calls.into_iter().next() else {
        return Ok(None);
    };
    let name = first
        .get("function")
        .and_then(|f| f.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let args_raw = first
        .get("function")
        .and_then(|f| f.get("arguments"))
        .and_then(Value::as_str)
        .unwrap_or("{}");
    let args: Value = serde_json::from_str(args_raw).unwrap_or(Value::Null);
    Ok(needle_call_to_intent(name, &args))
}

/// Decode standard base64 (Google's TTS answer wraps the audio in it).
/// No new dependency — this is the whole decoder.
pub fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut nbits = 0;
    for &b in &clean {
        if b == b'=' {
            break;
        }
        let v = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(anyhow!("base64: invalid character {b}")),
        };
        acc = (acc << 6) | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
        }
    }
    Ok(out)
}

/// Unique temp dir per curl call. The old code shared one dir per
/// process (`opensolar-cloud-{pid}`) with fixed `curlrc`/`audio.bin`
/// names, and deleted the whole dir when each call finished — parallel
/// callers (the cloud_fallback tests run three in one process; a
/// concurrent brain + TTS call would do the same) overwrote each
/// other's config and deleted the dir mid-flight, so curl failed with
/// HTTP 0 and the cloud path fell back to local. No new crates: the
/// registry is unreachable from the build VM (see module docs).
static CLOUD_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn cloud_tmp_dir() -> std::path::PathBuf {
    let n = CLOUD_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "opensolar-cloud-{}-{}",
        std::process::id(),
        n
    ))
}

/// Run `curl` with a body on stdin and the response on stdout, with
/// the HTTP status appended as a trailer line. The API key (if any)
/// travels in a `-K` config file written with mode 0600 and deleted
/// immediately after — it never appears in argv, so it never shows in
/// `ps` or a shell history. `extra_headers` are literal header lines
/// (no key material — keys go through `api_key` only).
///
/// Returns `(http_status, body)`. A non-2xx status is an error whose
/// message carries the first 300 chars of the body (the provider's
/// error text), never the key.
pub fn curl_post_json(
    url: &str,
    api_key: Option<&str>,
    auth_scheme: &str,
    extra_headers: &[&str],
    body: &str,
    timeout_secs: u64,
) -> Result<(u16, String)> {
    let dir = cloud_tmp_dir();
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("curlrc");
    {
        let mut f = std::fs::File::create(&cfg_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&cfg_path, std::fs::Permissions::from_mode(0o600))?;
        }
        writeln!(f, "header = \"Content-Type: application/json\"")?;
        if let Some(key) = api_key.filter(|k| !k.is_empty()) {
            writeln!(f, "header = \"{auth_scheme} {key}\"")?;
        }
        for h in extra_headers {
            writeln!(f, "header = \"{h}\"")?;
        }
    }
    let mut cmd = Command::new("curl");
    cmd.arg("-s")
        .arg("-S")
        .arg("--max-time")
        .arg(timeout_secs.to_string())
        .arg("-K")
        .arg(&cfg_path)
        .arg("-d")
        .arg("@-")
        .arg("-w")
        .arg("\n__HTTP_CODE__:%{http_code}")
        .arg(url)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("run curl: {e} (is curl installed?)"))?;
    child.stdin.as_mut().unwrap().write_all(body.as_bytes())?;
    // Close stdin so curl sees end-of-body; otherwise it waits forever.
    drop(child.stdin.take());
    let out = child.wait_with_output()?;
    let _ = std::fs::remove_dir_all(&dir);
    if !out.status.success() {
        return Err(anyhow!(
            "curl failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let (body_out, status) = match stdout.rfind("\n__HTTP_CODE__:") {
        Some(idx) => {
            let code: u16 = stdout[idx + 15..].trim().parse().unwrap_or(0);
            (stdout[..idx].to_string(), code)
        }
        None => (stdout, 0),
    };
    if !(200..300).contains(&status) {
        return Err(anyhow!(
            "cloud API HTTP {status}: {}",
            body_out.chars().take(300).collect::<String>()
        ));
    }
    Ok((status, body_out))
}

/// POST JSON and expect raw bytes back (cloud TTS audio). Same key
/// handling as `curl_post_json`; the response is written to a temp
/// file by curl and read back, so binary audio never passes through a
/// lossy UTF-8 conversion.
pub fn curl_post_bytes(
    url: &str,
    api_key: Option<&str>,
    auth_scheme: &str,
    extra_headers: &[&str],
    body: &str,
    timeout_secs: u64,
) -> Result<Vec<u8>> {
    let dir = cloud_tmp_dir();
    std::fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("curlrc");
    let out_path = dir.join("audio.bin");
    {
        let mut f = std::fs::File::create(&cfg_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&cfg_path, std::fs::Permissions::from_mode(0o600))?;
        }
        writeln!(f, "header = \"Content-Type: application/json\"")?;
        if let Some(key) = api_key.filter(|k| !k.is_empty()) {
            writeln!(f, "header = \"{auth_scheme} {key}\"")?;
        }
        for h in extra_headers {
            writeln!(f, "header = \"{h}\"")?;
        }
    }
    let mut cmd = Command::new("curl");
    cmd.arg("-s")
        .arg("-S")
        .arg("--max-time")
        .arg(timeout_secs.to_string())
        .arg("-K")
        .arg(&cfg_path)
        .arg("-d")
        .arg("@-")
        .arg("-o")
        .arg(&out_path)
        .arg("-w")
        .arg("%{http_code}")
        .arg(url)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("run curl: {e} (is curl installed?)"))?;
    child.stdin.as_mut().unwrap().write_all(body.as_bytes())?;
    // Close stdin so curl sees end-of-body; otherwise it waits forever.
    drop(child.stdin.take());
    let out = child.wait_with_output()?;
    let code: u16 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if !out.status.success() || !(200..300).contains(&code) {
        let detail = std::fs::read(&out_path)
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .chars()
                    .take(200)
                    .collect::<String>()
            })
            .unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        return Err(anyhow!("cloud TTS HTTP {code}: {detail}"));
    }
    let bytes = std::fs::read(&out_path)?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(bytes)
}

/// Lightweight connectivity check (plan §11): DNS + HTTPS HEAD to the
/// provider. Any HTTP response — even a 404 or 401 — means the network
/// path works; only a curl failure (no DNS, no route, timeout) means
/// offline. Returns `true` when online.
pub fn check_online(url: &str) -> bool {
    let out = Command::new("curl")
        .arg("-s")
        .arg("-o")
        .arg("/dev/null")
        .arg("-I")
        .arg("--max-time")
        .arg("5")
        .arg(url)
        .output();
    matches!(out, Ok(o) if o.status.success())
}

/// Cached connectivity state, shared between the brain and TTS so one
/// check serves both. First call checks immediately; later calls reuse
/// the cached answer for `interval` seconds. Two consecutive failures
/// = offline (plan §11); the first success after a failure = online.
#[derive(Clone)]
pub struct ConnectivityMonitor {
    state: Arc<Mutex<MonitorState>>,
    check_url: String,
    interval: Duration,
}

struct MonitorState {
    online: bool,
    failures: u32,
    last_check: Option<Instant>,
}

impl ConnectivityMonitor {
    pub fn new(check_url: String, interval_secs: u64) -> Self {
        Self {
            state: Arc::new(Mutex::new(MonitorState {
                online: true, // optimistic: try cloud first, fall back on failure
                failures: 0,
                last_check: None,
            })),
            check_url,
            interval: Duration::from_secs(interval_secs.max(1)),
        }
    }

    /// Is the provider reachable? Re-checks when the cached answer is
    /// older than the interval; otherwise returns the cached value.
    pub fn is_online(&self) -> bool {
        let stale = {
            let st = self.state.lock().unwrap();
            match st.last_check {
                None => true,
                Some(t) => t.elapsed() >= self.interval,
            }
        };
        if !stale {
            return self.state.lock().unwrap().online;
        }
        let ok = check_online(&self.check_url);
        let mut st = self.state.lock().unwrap();
        if ok {
            st.online = true;
            st.failures = 0;
        } else {
            st.failures += 1;
            if st.failures >= 2 {
                st.online = false;
            }
        }
        st.last_check = Some(Instant::now());
        st.online
    }

    /// Force the next `is_online` to re-check (used by tests and by
    /// `--check` so the preflight reports a fresh answer).
    pub fn invalidate(&self) {
        self.state.lock().unwrap().last_check = None;
    }

    /// Pretend the last check said this, fresh. Used by tests — and
    /// by `--check` flows that want to force a re-check without
    /// waiting out the interval.
    pub fn set_for_test(&self, online: bool) {
        let mut st = self.state.lock().unwrap();
        st.online = online;
        st.failures = if online { 0 } else { 2 };
        st.last_check = Some(Instant::now());
    }
}

/// The cloud brain: one OpenAI-compatible chat completion per
/// utterance, with the 11 intent tools. Implements `Brain`, so the
/// hybrid can slot it in where Needle sits. A failed call (network,
/// auth, timeout, malformed reply) is an `Err` — the caller falls
/// back to local, never to a guess.
pub struct CloudBrain {
    /// Preset name, e.g. "openai" — used in the brain label.
    pub provider_name: String,
    /// Base URL (preset default or `cloud.base_url` override).
    pub base_url: String,
    /// Model (preset default or `cloud.model` override).
    pub model: String,
    /// BYO API key, if the provider needs one. Ollama needs none.
    pub api_key: Option<SecretString>,
    /// Seconds before a call times out (one retry, then `Err`).
    pub timeout_secs: u64,
    /// Brain label, e.g. "cloud-openai" — leaked once at construction
    /// because `BrainOutcome.brain` is a `&'static str`.
    label: &'static str,
}

impl CloudBrain {
    pub fn new(
        provider_name: &str,
        base_url: &str,
        model: &str,
        api_key: Option<SecretString>,
        timeout_secs: u64,
    ) -> Self {
        let label = Box::leak(format!("cloud-{provider_name}").into_boxed_str());
        Self {
            provider_name: provider_name.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            api_key,
            timeout_secs: timeout_secs.max(1),
            label,
        }
    }

    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    /// One attempt: POST the request, parse the reply into an intent.
    fn attempt(&self, transcript: &str) -> Result<Option<Intent>> {
        let body = chat_request_json(&self.model, transcript)?;
        let body = serde_json::to_string(&body)?;
        let key = self
            .api_key
            .as_ref()
            .map(|k| k.as_str())
            .filter(|k| !k.is_empty());
        let (_status, resp) = curl_post_json(
            &self.chat_url(),
            key,
            "Authorization: Bearer",
            &[],
            &body,
            self.timeout_secs,
        )?;
        parse_chat_response(&resp)
    }
}

impl Brain for CloudBrain {
    fn decide(&self, transcript: &str) -> Result<BrainOutcome> {
        let start = Instant::now();
        let mut last_err: Option<anyhow::Error> = None;
        // One retry, then the caller falls back to local (plan §11).
        for _ in 0..2 {
            match self.attempt(transcript) {
                Ok(intent) => {
                    let mut outcome = match intent {
                        Some(i) => BrainOutcome::call(i, self.label, start.elapsed().as_millis()),
                        None => BrainOutcome::refuse(self.label, start.elapsed().as_millis()),
                    };
                    outcome.cloud = true;
                    return Ok(outcome);
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap())
    }

    fn describe(&self) -> String {
        format!(
            "cloud {} ({} model {}, timeout {}s)",
            self.provider_name, self.base_url, self.model, self.timeout_secs
        )
    }
}

/// One cloud TTS provider (plan §12). Each speaks a different
/// request/response shape; the `kind` selects it. Only the reply
/// *text* is sent — never audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TtsProviderKind {
    /// ElevenLabs: `POST /v1/text-to-speech/{voice}`, `xi-api-key`
    /// header, raw MP3 back. Quality pick; priciest.
    ElevenLabs,
    /// OpenAI: `POST /v1/audio/speech`, Bearer, raw audio back.
    /// `gpt-4o-mini-tts` is the forward path (tts-1 shuts down
    /// Jan 6, 2027).
    OpenAi,
    /// Google Cloud Chirp 3 HD: `POST /v1/text:synthesize`,
    /// `X-Goog-Api-Key` header, `{"audioContent": base64}` back.
    /// Best free tier (1M chars/month).
    Google,
    /// Speechify: `POST /v1/audio/speech`, Bearer, raw audio back.
    Speechify,
    /// Grok TTS (xAI): `POST /v1/audio/speech`, Bearer, raw audio
    /// back. Plan §12's endpoint is `/v1/tts`; xAI's audio API
    /// follows the OpenAI audio/speech shape, so this preset uses
    /// that shape at the documented TTS path — unproven against the
    /// live API (no key in the VM), see README.
    Grok,
}

pub struct CloudTtsProvider {
    pub name: &'static str,
    pub kind: TtsProviderKind,
    pub base_url: &'static str,
    /// Default voice when `cloud.tts_voice` is unset. `None` means
    /// the voice is a required setting (ElevenLabs voice IDs are
    /// opaque; Speechify's are account-specific).
    pub default_voice: Option<&'static str>,
    /// Model id sent with the request, when the provider takes one.
    pub default_model: Option<&'static str>,
    /// Env var holding the provider's API key.
    pub key_env: &'static str,
}

pub const CLOUD_TTS_PROVIDERS: &[CloudTtsProvider] = &[
    CloudTtsProvider {
        name: "elevenlabs",
        kind: TtsProviderKind::ElevenLabs,
        base_url: "https://api.elevenlabs.io",
        default_voice: Some("21m00Tcm4TlvDq8ikWAM"), // Rachel, the documented default voice
        default_model: Some("eleven_flash_v2_5"),
        key_env: "ELEVENLABS_API_KEY",
    },
    CloudTtsProvider {
        name: "openai",
        kind: TtsProviderKind::OpenAi,
        base_url: "https://api.openai.com/v1",
        default_voice: Some("alloy"),
        default_model: Some("gpt-4o-mini-tts"),
        key_env: "OPENAI_API_KEY",
    },
    CloudTtsProvider {
        name: "google",
        kind: TtsProviderKind::Google,
        base_url: "https://texttospeech.googleapis.com",
        default_voice: Some("en-US-Chirp3-HD-Aoede"),
        default_model: None,
        key_env: "GOOGLE_API_KEY",
    },
    CloudTtsProvider {
        name: "speechify",
        kind: TtsProviderKind::Speechify,
        base_url: "https://api.sws.speechify.com",
        default_voice: Some("henry"),
        default_model: None,
        key_env: "SPEECHIFY_API_KEY",
    },
    CloudTtsProvider {
        name: "grok",
        kind: TtsProviderKind::Grok,
        base_url: "https://api.x.ai/v1",
        default_voice: Some("Ara"),
        default_model: Some("grok-tts"),
        key_env: "XAI_API_KEY",
    },
];

pub fn cloud_tts_provider(name: &str) -> Option<&'static CloudTtsProvider> {
    CLOUD_TTS_PROVIDERS.iter().find(|p| p.name == name)
}

impl CloudTtsProvider {
    /// Synthesize `text` to audio bytes. Returns raw audio (MP3
    /// unless the provider says otherwise); the caller plays it with
    /// the configured player.
    pub fn synthesize(
        &self,
        base_url: &str,
        voice: &str,
        api_key: Option<&str>,
        text: &str,
        timeout_secs: u64,
    ) -> Result<Vec<u8>> {
        let base = base_url.trim_end_matches('/');
        let key = api_key.filter(|k| !k.is_empty());
        match self.kind {
            TtsProviderKind::ElevenLabs => {
                let url = format!("{base}/v1/text-to-speech/{voice}");
                let body = json!({
                    "text": text,
                    "model_id": self.default_model.unwrap_or("eleven_flash_v2_5"),
                    "output_format": "mp3_44100_128",
                });
                curl_post_bytes(
                    &url,
                    key,
                    "xi-api-key",
                    &[],
                    &serde_json::to_string(&body)?,
                    timeout_secs,
                )
            }
            TtsProviderKind::OpenAi | TtsProviderKind::Grok => {
                let url = format!("{base}/audio/speech");
                let mut body = json!({
                    "input": text,
                    "voice": voice,
                    "response_format": "mp3",
                });
                if let Some(m) = self.default_model {
                    body["model"] = json!(m);
                }
                curl_post_bytes(
                    &url,
                    key,
                    "Authorization: Bearer",
                    &[],
                    &serde_json::to_string(&body)?,
                    timeout_secs,
                )
            }
            TtsProviderKind::Google => {
                let url = format!("{base}/v1/text:synthesize");
                let body = json!({
                    "input": {"text": text},
                    "voice": {"languageCode": "en-US", "name": voice},
                    "audioConfig": {"audioEncoding": "MP3"},
                });
                let (_status, resp) = curl_post_json(
                    &url,
                    key,
                    "X-Goog-Api-Key",
                    &[],
                    &serde_json::to_string(&body)?,
                    timeout_secs,
                )?;
                let v: Value = serde_json::from_str(&resp)
                    .map_err(|e| anyhow!("google TTS response is not JSON: {e}"))?;
                let b64 = v
                    .get("audioContent")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("google TTS response has no audioContent"))?;
                base64_decode(b64)
            }
            TtsProviderKind::Speechify => {
                let url = format!("{base}/v1/audio/speech");
                let body = json!({
                    "input": text,
                    "voice_id": voice,
                    "audio_format": "mp3",
                });
                curl_post_bytes(
                    &url,
                    key,
                    "Authorization: Bearer",
                    &[],
                    &serde_json::to_string(&body)?,
                    timeout_secs,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn presets_cover_the_plan() {
        for name in [
            "openai",
            "grok",
            "gemini",
            "mistral",
            "deepseek",
            "openrouter",
            "ollama",
        ] {
            assert!(cloud_provider(name).is_some(), "{name}");
        }
        assert!(cloud_provider("claude").is_none()); // Claude goes via openrouter
        assert!(cloud_provider("bogus").is_none());
        for name in ["elevenlabs", "openai", "google", "speechify", "grok"] {
            assert!(cloud_tts_provider(name).is_some(), "{name}");
        }
    }

    #[test]
    fn chat_request_carries_eleven_tools_and_no_free_text() {
        let body = chat_request_json("gpt-4o-mini", "what's the battery at").unwrap();
        assert_eq!(body["model"], "gpt-4o-mini");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "what's the battery at");
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 11);
        assert!(tools.iter().all(|t| t["type"] == "function"));
        assert_eq!(body["temperature"], 0);
    }

    fn chat_ok(name: &str, args: Value) -> String {
        json!({
            "choices": [{"message": {"role": "assistant", "content": null,
                "tool_calls": [{"id": "call_1", "type": "function",
                    "function": {"name": name, "arguments": args.to_string()}}]}}]
        })
        .to_string()
    }

    #[test]
    fn parse_tool_call_free_text_and_errors() {
        assert_eq!(
            parse_chat_response(&chat_ok("battery", json!({}))).unwrap(),
            Some(Intent::Battery)
        );
        assert_eq!(
            parse_chat_response(&chat_ok("string_power", json!({"string": 2}))).unwrap(),
            Some(Intent::StringPower(2))
        );
        // Free text with no tool call is a refusal, never an answer.
        let text_only = json!({"choices": [{"message": {"role": "assistant", "content": "Battery is at 75 percent."}}]}).to_string();
        assert_eq!(parse_chat_response(&text_only).unwrap(), None);
        // Unknown tool name is a refusal, not a crash.
        assert_eq!(
            parse_chat_response(&chat_ok("set_generator", json!({}))).unwrap(),
            None
        );
        // Provider error is an Err (caller falls back to local).
        let err = json!({"error": {"message": "Incorrect API key provided", "type": "invalid_request_error"}}).to_string();
        assert!(parse_chat_response(&err).is_err());
        assert!(parse_chat_response("not json").is_err());
    }

    #[test]
    fn base64_round_trips() {
        // "Hello, world!" in base64, with padding and whitespace.
        let decoded = base64_decode("SGVsbG8sIHdvcmxkIQ==\n").unwrap();
        assert_eq!(decoded, b"Hello, world!");
        assert_eq!(base64_decode("").unwrap(), Vec::<u8>::new());
        assert!(base64_decode("!!!").is_err());
    }

    #[test]
    fn monitor_caches_and_needs_two_failures() {
        // Point at an unroutable address so the check fails fast.
        let m = ConnectivityMonitor::new("http://127.0.0.1:1/".to_string(), 3600);
        // First failure alone does not flip it offline (optimistic).
        assert!(m.is_online());
        // Invalidate and fail again: two consecutive failures = offline.
        m.invalidate();
        assert!(!m.is_online());
        // A success flips it straight back (set_for_test simulates it).
        m.set_for_test(true);
        assert!(m.is_online());
    }

    #[test]
    fn cloud_brain_fails_plainly_without_a_server() {
        // No server on this port: two attempts, then Err — the caller
        // falls back to local. This must be fast (1s timeouts).
        let brain = CloudBrain::new(
            "openai",
            "http://127.0.0.1:1/v1",
            "gpt-4o-mini",
            Some(SecretString::new("sk-test".to_string())),
            1,
        );
        let err = brain.decide("what's the battery at").unwrap_err();
        assert!(
            err.to_string().contains("curl") || err.to_string().contains("HTTP"),
            "{err}"
        );
        // ...and the error never contains the key.
        assert!(!err.to_string().contains("sk-test"), "{err}");
    }
}
