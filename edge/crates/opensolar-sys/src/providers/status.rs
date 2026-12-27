#[allow(unused_imports)]
use super::*;

/// Admin Console deep link shown on the "you're connected" screen so the
/// owner can disable the 180-day node-key expiry for this Pi
/// (Admin Console → Machines → Pi → Disable key expiry).
pub const TAILSCALE_DISABLE_KEY_EXPIRY_URL: &str = "https://login.tailscale.com/admin/machines";
/// How long an interactive `tailscale up` login session is given before the
/// login URL is treated as expired and the process is stopped (the exact
/// login-URL lifetime is unverified against a real account — the UI offers
/// a regenerate button and this timeout is the backstop, not a measurement).
pub const TAILSCALE_LOGIN_TIMEOUT_SECS: u64 = 900;
/// Least-privilege fix for the daemon running as user `opensolar` while
/// `tailscale` needs root: `tailscale set --operator=opensolar` (run once
/// as root — the Pi image does it at first boot via
/// `opensolar-tailscale-operator.service`, `install-pi.sh` does it after
/// installing) grants that user the right to run `tailscale up/down/...`
/// with no sudo and no broad sudoers rule. This hint is surfaced whenever
/// a `tailscale` invocation fails on permissions.
pub const TAILSCALE_OPERATOR_HINT: &str = "tailscale refused the operation (permission denied). The daemon runs as user `opensolar`; grant it operator rights once as root with `sudo tailscale set --operator=opensolar`, then retry — no sudoers rule is needed.";
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleStatus {
    pub installed: bool,
    pub running: bool,
    pub ip_addresses: Vec<String>,
    pub dns_name: Option<String>,
    pub detail: String,
    /// Tailnet name (e.g. `user@gmail.com`) this Pi joined, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailnet: Option<String>,
    /// Node-key expiry timestamp from `tailscale status --json`
    /// (`Self.KeyExpiry`, RFC 3339), if the node has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expiry: Option<String>,
    /// Whole days until the node key expires, when known. Negative when
    /// already expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expires_in_days: Option<i64>,
    /// True when the node key expires within 14 days (or has expired).
    #[serde(default)]
    pub key_expiry_warning: bool,
    /// Deep link to disable key expiry (Admin Console → Machines → Pi);
    /// present only while connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_key_expiry_url: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderActionResult {
    pub ok: bool,
    pub message: String,
    pub command_hint: Option<String>,
}
/// Inspect Tailscale / Headscale mesh VPN state on the Raspberry Pi.
pub fn detect_tailscale_status() -> TailscaleStatus {
    let Ok(output) = opensolar_core::runtime::run_command_timeout(
        "tailscale",
        &["status", "--json"],
        std::time::Duration::from_secs(5),
    )
    else {
        return TailscaleStatus {
            installed: false,
            running: false,
            ip_addresses: Vec::new(),
            dns_name: None,
            detail: "tailscale CLI not installed (install via curl -fsSL https://tailscale.com/install.sh | sh)".into(),
            tailnet: None,
            key_expiry: None,
            key_expires_in_days: None,
            key_expiry_warning: false,
            disable_key_expiry_url: None,
        };
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return TailscaleStatus {
            installed: true,
            running: false,
            ip_addresses: Vec::new(),
            dns_name: None,
            detail: if stderr.is_empty() {
                "Tailscale installed but not logged in".into()
            } else {
                stderr
            },
            tailnet: None,
            key_expiry: None,
            key_expires_in_days: None,
            key_expiry_warning: false,
            disable_key_expiry_url: None,
        };
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    parse_tailscale_status_json(&val)
}
/// Phase 1.2 (audit 2.1): async twin — the `tailscale` subprocess
/// runs on the blocking pool, never on an async worker.
pub async fn detect_tailscale_status_async() -> TailscaleStatus {
    tokio::task::spawn_blocking(detect_tailscale_status)
        .await
        .unwrap_or_else(|_| TailscaleStatus {
            installed: false,
            running: false,
            ip_addresses: Vec::new(),
            dns_name: None,
            detail: "tailscale status check failed".into(),
            tailnet: None,
            key_expiry: None,
            key_expires_in_days: None,
            key_expiry_warning: false,
            disable_key_expiry_url: None,
        })
}
/// Pure parse of `tailscale status --json` output (kept separate from the
/// process spawn so it is unit-testable against captured fixtures).
pub fn parse_tailscale_status_json(val: &serde_json::Value) -> TailscaleStatus {
    let backend_state = val
        .get("BackendState")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown");
    let ips: Vec<String> = val
        .get("TailscaleIPs")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let dns_name = val
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_end_matches('.').to_string());
    let tailnet = val
        .get("CurrentTailnet")
        .and_then(|t| t.get("Name"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);
    let key_expiry = val
        .get("Self")
        .and_then(|s| s.get("KeyExpiry"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);
    let key_expires_in_days = key_expiry.as_deref().and_then(|s| {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|exp| (exp.with_timezone(&Utc).timestamp() - Utc::now().timestamp()) / 86_400)
    });
    let key_expiry_warning = key_expires_in_days.map(|d| d <= 14).unwrap_or(false);
    let running = backend_state == "Running";

    TailscaleStatus {
        installed: true,
        running,
        ip_addresses: ips,
        dns_name,
        detail: format!("BackendState: {backend_state}"),
        tailnet,
        key_expiry,
        key_expires_in_days,
        key_expiry_warning,
        disable_key_expiry_url: if running {
            Some(TAILSCALE_DISABLE_KEY_EXPIRY_URL.into())
        } else {
            None
        },
    }
}
/// Extract the single-use interactive login URL (`https://login.tailscale.com/a/<code>`)
/// from a line of `tailscale up` output. Returns `None` when absent.
pub fn extract_login_url(line: &str) -> Option<String> {
    const PREFIX: &str = "https://login.tailscale.com/a/";
    let idx = line.find(PREFIX)?;
    let rest = &line[idx + PREFIX.len()..];
    let code: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if code.is_empty() {
        return None;
    }
    Some(format!("{PREFIX}{code}"))
}
/// Classify a `tailscale up` failure so the UI can tell the states apart
/// instead of showing one generic error:
/// - `tailnet_lock`: the tailnet has Tailnet Lock on — the node needs
///   signing from a trusted signing node, it will never complete alone.
/// - `needs_approval`: the tailnet requires manual device approval.
/// - `permission`: the daemon user lacks rights (see [`TAILSCALE_OPERATOR_HINT`]).
/// - `network`: no route / no internet.
/// - `other`: anything else.
pub fn classify_tailscale_error(stderr: &str) -> &'static str {
    let lower = stderr.to_lowercase();
    if lower.contains("tailnet lock") {
        "tailnet_lock"
    } else if lower.contains("approval")
        || lower.contains("not authorized")
        || lower.contains("awaiting authorization")
    {
        "needs_approval"
    } else if lower.contains("permission denied")
        || lower.contains("must be root")
        || lower.contains("access denied")
        || lower.contains("operation not permitted")
        || lower.contains("only root can")
    {
        "permission"
    } else if lower.contains("network is unreachable")
        || lower.contains("connection refused")
        || lower.contains("no such host")
        || lower.contains("temporary failure in name resolution")
    {
        "network"
    } else {
        "other"
    }
}
