//! Tailscale / Headscale mesh-VPN provider helpers (moved from the deleted
//! `opensolar-tunnel` crate, Phase 1c). Tailscale is the primary remote
//! method; the Cloudflare half of the old `providers.rs` was deleted with
//! the relay.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};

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
    let Ok(output) = crate::runtime::run_command_timeout(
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

/// 1-click Tailscale / Headscale join helper using an ephemeral or reusable auth key.
pub fn connect_tailscale(
    auth_key: &str,
    login_server: Option<&str>,
    hostname: &str,
) -> ProviderActionResult {
    let mut args = vec![
        "up".to_string(),
        format!("--authkey={}", auth_key.trim()),
        format!("--hostname={hostname}"),
    ];
    if let Some(srv) = login_server.filter(|s| !s.trim().is_empty()) {
        args.push(format!("--login-server={}", srv.trim()));
    }
    let hint = format!(
        "sudo tailscale up --authkey=<YOUR_AUTH_KEY> --hostname={hostname}{}",
        login_server
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!(" --login-server={s}"))
            .unwrap_or_default()
    );

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match crate::runtime::run_command_timeout(
        "tailscale",
        &arg_refs,
        std::time::Duration::from_secs(120),
    ) {
        Ok(out) if out.status.success() => ProviderActionResult {
            ok: true,
            message: "Joined Tailscale / Headscale Tailnet successfully.".into(),
            command_hint: Some(hint),
        },
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let kind = classify_tailscale_error(&err);
            let message = if kind == "permission" {
                format!("tailscale up returned non-zero status: {err}. {TAILSCALE_OPERATOR_HINT}")
            } else if kind == "tailnet_lock" {
                format!("tailscale up returned non-zero status: {err}. This tailnet has Tailnet Lock enabled — the node must be signed from a trusted signing node in the Admin Console; it cannot self-approve.")
            } else {
                format!("tailscale up returned non-zero status: {err}")
            };
            ProviderActionResult {
                ok: false,
                message,
                command_hint: Some(hint),
            }
        }
        Err(_) => ProviderActionResult {
            ok: false,
            message: "tailscale binary not found on this host. Install Tailscale on the Pi and run the command hint below.".into(),
            command_hint: Some(format!(
                "curl -fsSL https://tailscale.com/install.sh | sh && {hint}"
            )),
        },
    }
}

/// Phase of an interactive (`tailscale up`, no auth key) login session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailscaleLoginPhase {
    /// No login in progress.
    Idle,
    /// `tailscale up` spawned, waiting for its first output.
    Starting,
    /// Login URL captured; waiting for the user to scan it and sign in.
    WaitingLogin,
    /// Signed in but the node is not yet on the tailnet (manual device
    /// approval, or Tailnet Lock signing, pending in the Admin Console).
    WaitingApproval,
    /// Node is on the tailnet (`tailscale status` reports Running).
    Connected,
    /// `tailscale up` exited non-zero; see `detail` / `error_kind`.
    Failed,
    /// Login URL lifetime lapsed with no completion (regenerate to retry —
    /// note each fresh `up` regenerates the node key and creates a
    /// duplicate machine entry in the Admin Console).
    Expired,
    /// Cancelled by the user; the `tailscale up` process was stopped.
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleLoginStatus {
    pub phase: TailscaleLoginPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailnet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_name: Option<String>,
    #[serde(default)]
    pub ip_addresses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_expires_in_days: Option<i64>,
    #[serde(default)]
    pub key_expiry_warning: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_key_expiry_url: Option<String>,
    pub detail: String,
    /// Machine-readable failure class when `phase == Failed`
    /// (`tailnet_lock` / `needs_approval` / `permission` / `network` /
    /// `other`); see [`classify_tailscale_error`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_seconds: Option<i64>,
}

#[derive(Debug, Clone)]
struct LoginSession {
    phase: TailscaleLoginPhase,
    login_url: Option<String>,
    started_at: i64,
    detail: String,
    error_kind: Option<String>,
}

/// Owns one interactive `tailscale up` login at a time.
///
/// The `tailscale up` process **must stay alive** until the user approves
/// the login — killing it (or wrapping it in `timeout`) means the login
/// never finalises, and each fresh `up` regenerates the node key and
/// creates a duplicate machine entry. So this manager holds the child
/// process open, streams its stdout/stderr for the login URL, and only
/// stops it on cancel, on the login-URL timeout, or when it exits itself.
pub struct TailscaleLoginManager {
    session: Mutex<Option<LoginSession>>,
    /// The `tailscale up` child, kept here (not moved into the
    /// watchdog) so `cancel()` can always take and kill it. The
    /// watchdog only polls `try_wait` under this lock, briefly.
    child: tokio::sync::Mutex<Option<tokio::process::Child>>,
    /// Set by `cancel()` so the background task does not overwrite the
    /// Cancelled phase with a failure derived from the kill.
    cancelled: AtomicBool,
    /// Binary to run; `tailscale` in production, a mock script in tests.
    program: String,
}

impl Default for TailscaleLoginManager {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
            child: tokio::sync::Mutex::new(None),
            cancelled: AtomicBool::new(false),
            program: "tailscale".into(),
        }
    }
}

/// Phase 1.2: async twin of [`connect_tailscale`] (subprocess off workers).
pub async fn connect_tailscale_async(
    auth_key: String,
    login_server: Option<String>,
    hostname: String,
) -> ProviderActionResult {
    tokio::task::spawn_blocking(move || {
        connect_tailscale(&auth_key, login_server.as_deref(), &hostname)
    })
    .await
    .unwrap_or_else(|_| ProviderActionResult {
        ok: false,
        message: "tailscale connect task failed".into(),
        command_hint: None,
    })
}

impl TailscaleLoginManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    fn with_program(program: String) -> Self {
        Self {
            program,
            ..Self::default()
        }
    }

    /// Pollable status: merges the login session (if any) with a live
    /// `tailscale status` read, so a node that becomes Running — e.g. an
    /// admin approved it in the console after sign-in — reports Connected
    /// even if the `tailscale up` process has already exited.
    pub fn status(&self) -> TailscaleLoginStatus {
        self.status_with_live(detect_tailscale_status())
    }

    /// Phase 1.2: status with the live `tailscale status` subprocess
    /// off the async worker.
    pub async fn status_async(&self) -> TailscaleLoginStatus {
        self.status_with_live(detect_tailscale_status_async().await)
    }

    fn status_with_live(&self, live: TailscaleStatus) -> TailscaleLoginStatus {
        let sess = self.session.lock().ok().and_then(|g| g.clone());
        let now = Utc::now().timestamp();

        if live.running {
            return TailscaleLoginStatus {
                phase: TailscaleLoginPhase::Connected,
                login_url: sess.as_ref().and_then(|s| s.login_url.clone()),
                tailnet: live.tailnet,
                dns_name: live.dns_name,
                ip_addresses: live.ip_addresses,
                key_expiry: live.key_expiry,
                key_expires_in_days: live.key_expires_in_days,
                key_expiry_warning: live.key_expiry_warning,
                disable_key_expiry_url: live.disable_key_expiry_url,
                detail: "Connected to tailnet.".into(),
                error_kind: None,
                started_at: sess.as_ref().map(|s| s.started_at),
                age_seconds: sess.as_ref().map(|s| now - s.started_at),
            };
        }

        let (phase, login_url, detail, error_kind, started_at) = match &sess {
            None => (
                TailscaleLoginPhase::Idle,
                None,
                if live.installed {
                    live.detail.clone()
                } else {
                    "Tailscale not installed.".into()
                },
                None,
                None,
            ),
            Some(s) => (
                s.phase,
                s.login_url.clone(),
                s.detail.clone(),
                s.error_kind.clone(),
                Some(s.started_at),
            ),
        };
        TailscaleLoginStatus {
            phase,
            login_url,
            tailnet: live.tailnet,
            dns_name: live.dns_name,
            ip_addresses: live.ip_addresses,
            key_expiry: live.key_expiry,
            key_expires_in_days: live.key_expires_in_days,
            key_expiry_warning: live.key_expiry_warning,
            disable_key_expiry_url: live.disable_key_expiry_url,
            detail,
            error_kind,
            started_at,
            age_seconds: started_at.map(|t| now - t),
        }
    }

    /// Starts an interactive login (`tailscale up --hostname={hostname}`,
    /// no `--authkey`). If a login is already in progress its status is
    /// returned instead of spawning a duplicate `up` (a duplicate would
    /// regenerate the node key and create a duplicate machine entry).
    /// If the node is already on the tailnet, returns Connected at once.
    pub async fn start(
        self: &Arc<Self>,
        hostname: &str,
        login_server: Option<&str>,
        force_reauth: bool,
    ) -> TailscaleLoginStatus {
        // Claim the session atomically before doing anything slow:
        // a concurrent/double start sees Starting and returns the
        // existing session instead of spawning a duplicate `up`.
        // The guard is dropped before status() — status() locks the
        // same std Mutex, so calling it under the guard deadlocked.
        let already_running = {
            let mut sess = self.session.lock().unwrap();
            let running = sess.as_ref().is_some_and(|s| {
                matches!(
                    s.phase,
                    TailscaleLoginPhase::Starting
                        | TailscaleLoginPhase::WaitingLogin
                        | TailscaleLoginPhase::WaitingApproval
                )
            });
            if !running {
                *sess = Some(LoginSession {
                    phase: TailscaleLoginPhase::Starting,
                    login_url: None,
                    started_at: Utc::now().timestamp(),
                    detail: "Waiting for the Tailscale login URL…".into(),
                    error_kind: None,
                });
                self.cancelled.store(false, Ordering::SeqCst);
            }
            running
        };
        if already_running {
            return self.status_async().await;
        }

        // A usable binary answers either `tailscale version` (the
        // documented subcommand) or `tailscale --version`; accept either
        // so a CLI shape difference never misreports a real install.
        let program = self.program.clone();
        let version_ok = tokio::task::spawn_blocking(move || {
            ["version", "--version"].iter().any(|arg| {
                crate::runtime::run_command_timeout(
                    &program,
                    &[arg],
                    std::time::Duration::from_secs(5),
                )
                .map(|o| o.status.success())
                .unwrap_or(false)
            })
        })
        .await
        .unwrap_or(false);
        if !version_ok {
            self.set_session(LoginSession {
                phase: TailscaleLoginPhase::Failed,
                login_url: None,
                started_at: Utc::now().timestamp(),
                detail: "tailscale binary not found on this host. Install Tailscale on the Pi first (the Pi image bundles it; curl installs can run `curl -fsSL https://tailscale.com/install.sh | sh`).".into(),
                error_kind: Some("not_installed".into()),
            });
            return self.status_async().await;
        }

        // Already on the tailnet: nothing to log in to.
        if detect_tailscale_status_async().await.running {
            self.update_session(|s| {
                s.phase = TailscaleLoginPhase::Connected;
                s.detail = "Connected to tailnet.".into();
            });
            return self.status_async().await;
        }

        let mut args: Vec<String> = vec!["up".into(), format!("--hostname={hostname}")];
        if force_reauth {
            args.push("--force-reauth".into());
        }
        if let Some(srv) = login_server.filter(|s| !s.trim().is_empty()) {
            args.push(format!("--login-server={}", srv.trim()));
        }

        let mut cmd = tokio::process::Command::new(&self.program);
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.set_session(LoginSession {
                    phase: TailscaleLoginPhase::Failed,
                    login_url: None,
                    started_at: Utc::now().timestamp(),
                    detail: format!("Failed spawning tailscale: {e}"),
                    error_kind: Some("other".into()),
                });
                return self.status_async().await;
            }
        };

        let stdout = child.stdout.take().map(BufReader::new);
        let stderr = child.stderr.take().map(BufReader::new);
        *self.child.lock().await = Some(child);

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            mgr.run_login_watchdog(stdout, stderr).await;
        });
        self.status_async().await
    }

    fn set_session(&self, session: LoginSession) {
        if let Ok(mut g) = self.session.lock() {
            *g = Some(session);
        }
    }

    fn update_session(&self, f: impl FnOnce(&mut LoginSession)) {
        if let Ok(mut g) = self.session.lock() {
            if let Some(s) = g.as_mut() {
                f(s);
            }
        }
    }

    /// Background task: streams the child's stdout/stderr for the login
    /// URL, then waits for it to exit (bounded by the login-URL timeout).
    /// The child is deliberately NOT wrapped in `timeout` for its whole
    /// life — it must stay alive until approval — the timeout only bounds
    /// how long we wait for the login to complete. A separate drain task
    /// keeps reading both pipes for the child's whole life so it can never
    /// block on a full pipe buffer.
    async fn run_login_watchdog(
        self: &Arc<Self>,
        stdout: Option<BufReader<tokio::process::ChildStdout>>,
        stderr: Option<BufReader<tokio::process::ChildStderr>>,
    ) {
        let stderr_tail: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let drain_mgr = Arc::clone(self);
        let drain_tail = Arc::clone(&stderr_tail);
        let drain = tokio::spawn(async move {
            let mut out_lines = stdout.map(|r| r.lines());
            let mut err_lines = stderr.map(|r| r.lines());
            loop {
                if out_lines.is_none() && err_lines.is_none() {
                    break;
                }
                let out_fut = async {
                    match out_lines.as_mut() {
                        Some(l) => l.next_line().await,
                        None => Ok(None),
                    }
                };
                let err_fut = async {
                    match err_lines.as_mut() {
                        Some(l) => l.next_line().await,
                        None => Ok(None),
                    }
                };
                tokio::select! {
                    res = out_fut => {
                        match res {
                            Ok(Some(line)) => {
                                if let Some(url) = extract_login_url(&line) {
                                    drain_mgr.update_session(|s| {
                                        if s.login_url.is_none() {
                                            s.phase = TailscaleLoginPhase::WaitingLogin;
                                            s.login_url = Some(url);
                                            s.detail = "Scan the QR code (or open the login link) and sign in to join this Pi to your tailnet.".into();
                                        }
                                    });
                                }
                            }
                            _ => { out_lines = None; }
                        }
                    }
                    res = err_fut => {
                        match res {
                            Ok(Some(line)) => {
                                if let Ok(mut tail) = drain_tail.lock() {
                                    if tail.len() < 2000 {
                                        tail.push_str(&line);
                                        tail.push('\n');
                                    }
                                }
                                if let Some(url) = extract_login_url(&line) {
                                    drain_mgr.update_session(|s| {
                                        if s.login_url.is_none() {
                                            s.phase = TailscaleLoginPhase::WaitingLogin;
                                            s.login_url = Some(url);
                                            s.detail = "Scan the QR code (or open the login link) and sign in to join this Pi to your tailnet.".into();
                                        }
                                    });
                                }
                            }
                            _ => { err_lines = None; }
                        }
                    }
                }
            }
        });

        // Wait for the process to exit — approval finalises it — bounded
        // by the login timeout. On timeout we stop the child and mark
        // Expired (a fresh login regenerates the node key; see the
        // Expired-phase note). The child stays in `self.child` the whole
        // time (polled via try_wait) so cancel() can take and kill it;
        // moving it into this task made cancel() find an empty slot.
        enum WaitOutcome {
            Exited(std::io::Result<std::process::ExitStatus>),
            TimedOut,
            /// cancel() took the child (and killed it), or it is gone.
            Taken,
        }
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(TAILSCALE_LOGIN_TIMEOUT_SECS);
        let outcome = loop {
            if self.cancelled.load(Ordering::SeqCst) {
                break WaitOutcome::Taken;
            }
            {
                let mut guard = self.child.lock().await;
                match guard.as_mut() {
                    None => break WaitOutcome::Taken,
                    Some(child) => match child.try_wait() {
                        Ok(Some(status)) => {
                            guard.take();
                            break WaitOutcome::Exited(Ok(status));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            guard.take();
                            break WaitOutcome::Exited(Err(e));
                        }
                    },
                }
            }
            if tokio::time::Instant::now() >= deadline {
                if let Some(mut child) = self.child.lock().await.take() {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
                break WaitOutcome::TimedOut;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        match outcome {
            WaitOutcome::Exited(Ok(status)) => {
                // Let the drain finish (pipes close on exit) before
                // reading the stderr tail for the failure message.
                let _ = tokio::time::timeout(std::time::Duration::from_secs(5), drain).await;
                let tail = stderr_tail.lock().map(|g| g.clone()).unwrap_or_default();
                self.finish_after_exit(status.success(), &tail).await;
            }
            WaitOutcome::Exited(Err(e)) => {
                drain.abort();
                self.finish_failed(&format!("waiting on tailscale up failed: {e}"), "other");
            }
            WaitOutcome::TimedOut => {
                drain.abort();
                if !self.cancelled.load(Ordering::SeqCst) {
                    self.update_session(|s| {
                        s.phase = TailscaleLoginPhase::Expired;
                        s.detail = format!(
                            "The login URL expired after {} minutes with no sign-in. Start a fresh login to get a new QR code (note: each fresh login creates a new machine entry in the Admin Console — delete the stale one there).",
                            TAILSCALE_LOGIN_TIMEOUT_SECS / 60
                        );
                    });
                }
            }
            WaitOutcome::Taken => {
                drain.abort();
            }
        }
    }

    /// Decides the terminal phase after `tailscale up` exits, consulting
    /// live status so an approved-while-we-weren't-looking node still
    /// lands on Connected.
    async fn finish_after_exit(&self, exit_ok: bool, stderr_tail: &str) {
        if self.cancelled.load(Ordering::SeqCst) {
            return;
        }
        let live = detect_tailscale_status_async().await;
        if live.running {
            self.update_session(|s| {
                s.phase = TailscaleLoginPhase::Connected;
                s.detail = "Connected to tailnet.".into();
                s.error_kind = None;
            });
            return;
        }
        if exit_ok {
            // Signed in but not on the tailnet: the usual cause is manual
            // device approval (or Tailnet Lock signing) pending in the
            // Admin Console. The status poll keeps re-checking live state,
            // so approval later flips this to Connected.
            let kind = classify_tailscale_error(stderr_tail);
            self.update_session(|s| {
                s.phase = TailscaleLoginPhase::WaitingApproval;
                s.detail = if kind == "tailnet_lock" {
                    "Signed in, but this tailnet has Tailnet Lock enabled — the Pi must be signed from a trusted signing node in the Admin Console before it joins.".into()
                } else {
                    "Signed in, but the Pi is not on the tailnet yet — it is likely waiting for device approval in the Tailscale Admin Console (Machines). Approve it there and this screen will update.".into()
                };
                s.error_kind = Some(kind.into());
            });
            return;
        }
        let kind = classify_tailscale_error(stderr_tail);
        let detail = if kind == "tailnet_lock" {
            format!("tailscale up failed: {stderr_tail}. This tailnet has Tailnet Lock enabled — the node must be signed from a trusted signing node in the Admin Console.")
        } else if kind == "permission" {
            format!("tailscale up failed: {stderr_tail}. {TAILSCALE_OPERATOR_HINT}")
        } else {
            format!("tailscale up failed: {}", stderr_tail.trim())
        };
        self.finish_failed(&detail, kind);
    }

    fn finish_failed(&self, detail: &str, kind: &str) {
        if self.cancelled.load(Ordering::SeqCst) {
            return;
        }
        let detail = detail.to_string();
        let kind = kind.to_string();
        self.update_session(|s| {
            s.phase = TailscaleLoginPhase::Failed;
            s.detail = detail;
            s.error_kind = Some(kind);
        });
    }

    /// Cancels an in-progress login: stops the `tailscale up` process and
    /// marks the session Cancelled. A later `start()` begins a fresh login
    /// (fresh node key, new machine entry — see the module docs).
    pub async fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        self.update_session(|s| {
            s.phase = TailscaleLoginPhase::Cancelled;
            s.detail = "Login cancelled.".into();
            s.error_kind = None;
        });
    }

    /// Logs the Pi out of its tailnet (`tailscale logout`) and clears the
    /// login session. Used for the wrong-account unjoin / resale-reset path.
    pub async fn logout(&self) -> ProviderActionResult {
        self.cancel().await;
        let logout = tokio::process::Command::new("tailscale")
            .args(["logout"])
            .kill_on_drop(true)
            .output();
        match tokio::time::timeout(std::time::Duration::from_secs(15), logout).await {
            Err(_) => ProviderActionResult {
                ok: false,
                message: "tailscale logout timed out.".into(),
                command_hint: Some("sudo tailscale logout".into()),
            },
            Ok(result) => match result {
            Ok(out) if out.status.success() => ProviderActionResult {
                ok: true,
                message: "Logged out of Tailscale tailnet.".into(),
                command_hint: None,
            },
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                ProviderActionResult {
                    ok: false,
                    message: format!("tailscale logout failed: {err}"),
                    command_hint: Some("sudo tailscale logout".into()),
                }
            }
            Err(_) => ProviderActionResult {
                ok: false,
                message: "tailscale binary not found on this host.".into(),
                command_hint: None,
            },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_url_extraction() {
        assert_eq!(
            extract_login_url("To sign in, visit https://login.tailscale.com/a/abc123XYZ-_"),
            Some("https://login.tailscale.com/a/abc123XYZ-_".into())
        );
        assert_eq!(extract_login_url("Success."), None);
        assert_eq!(
            extract_login_url("visit https://login.tailscale.com/a/abc."),
            Some("https://login.tailscale.com/a/abc".into())
        );
        assert_eq!(extract_login_url("https://login.tailscale.com/a/"), None);
    }

    #[test]
    fn tailscale_error_classification() {
        assert_eq!(
            classify_tailscale_error("tailnet lock is enabled for this tailnet"),
            "tailnet_lock"
        );
        assert_eq!(
            classify_tailscale_error("device is awaiting approval by a tailnet admin"),
            "needs_approval"
        );
        assert_eq!(
            classify_tailscale_error("failed to connect to local tailscaled: permission denied"),
            "permission"
        );
        assert_eq!(
            classify_tailscale_error("network is unreachable"),
            "network"
        );
        assert_eq!(classify_tailscale_error("some other failure"), "other");
    }

    #[test]
    fn status_json_parses_key_expiry_and_tailnet() {
        let val = serde_json::json!({
            "BackendState": "Running",
            "TailscaleIPs": ["100.64.0.7"],
            "Self": {
                "DNSName": "opensolarpi.tail123.ts.net.",
                "KeyExpiry": "2027-06-04T12:00:00Z"
            },
            "CurrentTailnet": { "Name": "user@gmail.com", "MagicDNSSuffix": "tail123.ts.net" }
        });
        let st = parse_tailscale_status_json(&val);
        assert!(st.running);
        assert_eq!(st.dns_name.as_deref(), Some("opensolarpi.tail123.ts.net"));
        assert_eq!(st.tailnet.as_deref(), Some("user@gmail.com"));
        assert_eq!(st.key_expiry.as_deref(), Some("2027-06-04T12:00:00Z"));
        assert!(st.key_expires_in_days.unwrap() > 100);
        assert!(!st.key_expiry_warning);
        assert_eq!(
            st.disable_key_expiry_url.as_deref(),
            Some(TAILSCALE_DISABLE_KEY_EXPIRY_URL)
        );
    }

    #[test]
    fn status_json_no_expiry_means_no_warning() {
        let val = serde_json::json!({
            "BackendState": "Running",
            "TailscaleIPs": ["100.64.0.7"],
            "Self": { "DNSName": "pi.ts.net.", "KeyExpiry": null },
            "CurrentTailnet": { "Name": "user@gmail.com" }
        });
        let st = parse_tailscale_status_json(&val);
        assert!(st.key_expiry.is_none());
        assert!(st.key_expires_in_days.is_none());
        assert!(!st.key_expiry_warning);
    }

    #[test]
    fn status_json_expiring_soon_warns() {
        let soon = (Utc::now() + chrono::Duration::days(5)).to_rfc3339();
        let val = serde_json::json!({
            "BackendState": "Running",
            "TailscaleIPs": ["100.64.0.7"],
            "Self": { "DNSName": "pi.ts.net.", "KeyExpiry": soon },
            "CurrentTailnet": { "Name": "user@gmail.com" }
        });
        let st = parse_tailscale_status_json(&val);
        assert_eq!(st.key_expires_in_days, Some(5));
        assert!(st.key_expiry_warning);
    }

    /// Mock `tailscale`: `version` succeeds, `up` records its pid and
    /// sleeps like a login awaiting approval. Returns (manager, pid file).
    #[cfg(unix)]
    fn mock_login_manager(tag: &str) -> (Arc<TailscaleLoginManager>, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("osp-ts-mock-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pids = dir.join("pids");
        let _ = std::fs::remove_file(&pids);
        let script = dir.join("tailscale");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = up ]; then\n\
                   echo $$ >> {pids}\n\
                   echo 'To sign in, visit https://login.tailscale.com/a/abc123'\n\
                   exec sleep 60\n\
                 fi\n\
                 echo 1.0.0\n",
                pids = pids.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (
            Arc::new(TailscaleLoginManager::with_program(
                script.to_string_lossy().into_owned(),
            )),
            pids,
        )
    }

    #[cfg(unix)]
    fn mock_pids(pids: &std::path::Path) -> Vec<i32> {
        std::fs::read_to_string(pids)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect()
    }

    /// Poll until the mock `up` child has recorded its pid. start()
    /// returns as soon as the child is spawned; the script writes
    /// the pid file asynchronously, so counting immediately races
    /// (deterministic failure on loaded CI runners).
    #[cfg(unix)]
    async fn wait_mock_pids(pids: &std::path::Path, want: usize) -> Vec<i32> {
        for _ in 0..100 {
            let got = mock_pids(pids);
            if got.len() >= want {
                return got;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        mock_pids(pids)
    }

    /// Regression (1.1): a second start() while a login is in progress
    /// must return the existing session, not deadlock on the session
    /// lock (status() under the guard) and not spawn a duplicate `up`.
    #[cfg(unix)]
    #[tokio::test]
    async fn double_start_returns_existing_session_without_duplicate_child() {
        let (mgr, pids) = mock_login_manager("double");
        let first = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            mgr.start("pi", None, false),
        )
        .await
        .expect("first start must not deadlock");
        assert!(matches!(
            first.phase,
            TailscaleLoginPhase::Starting | TailscaleLoginPhase::WaitingLogin
        ));
        let second = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            mgr.start("pi", None, false),
        )
        .await
        .expect("double start must not deadlock");
        assert!(matches!(
            second.phase,
            TailscaleLoginPhase::Starting | TailscaleLoginPhase::WaitingLogin
        ));
        assert_eq!(
            wait_mock_pids(&pids, 1).await.len(),
            1,
            "exactly one `up` child"
        );
        mgr.cancel().await;
    }

    /// Regression (1.1): cancel() must actually kill the `up` child.
    /// The watchdog used to take the child out of the slot, so cancel
    /// found `None` and the login process ran on.
    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_kills_login_child() {
        let (mgr, pids) = mock_login_manager("cancel");
        mgr.start("pi", None, false).await;
        let pid = wait_mock_pids(&pids, 1).await[0];
        // Alive before cancel (signal 0 probe).
        assert!(Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .unwrap()
            .success());
        mgr.cancel().await;
        assert!(mgr.child.lock().await.is_none());
        assert_eq!(mgr.status().phase, TailscaleLoginPhase::Cancelled);
        // Dead after cancel: poll briefly for reaping.
        let mut dead = false;
        for _ in 0..50 {
            if !Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .unwrap()
                .success()
            {
                dead = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(dead, "cancel() must kill the login child (pid {pid})");
    }
}
