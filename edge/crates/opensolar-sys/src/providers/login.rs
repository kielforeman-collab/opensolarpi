#[allow(unused_imports)]
use super::*;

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
pub(super) struct LoginSession {
    /// Start generation that claimed this session; lets a stale
    /// start()/watchdog/cancel() from a superseded login recognise
    /// that it no longer owns the session.
    pub(super) generation: u64,
    pub(super) phase: TailscaleLoginPhase,
    pub(super) login_url: Option<String>,
    pub(super) started_at: i64,
    pub(super) detail: String,
    pub(super) error_kind: Option<String>,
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
    pub(super) session: Mutex<Option<LoginSession>>,
    /// The `tailscale up` child, kept here (not moved into the
    /// watchdog) so `cancel()` can always take and kill it. The
    /// watchdog only polls `try_wait` under this lock, briefly.
    pub(super) child: tokio::sync::Mutex<Option<tokio::process::Child>>,
    /// Set by `cancel()` so the background task does not overwrite the
    /// Cancelled phase with a failure derived from the kill.
    pub(super) cancelled: AtomicBool,
    /// Bumped by every fresh `start()` claim. A start/watchdog that
    /// captured an older generation must not spawn, store a child,
    /// or mutate the session (start/cancel orphan race).
    pub(super) generation: AtomicU64,
    /// Binary to run; `tailscale` in production, a mock script in tests.
    pub(super) program: String,
}
impl Default for TailscaleLoginManager {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
            child: tokio::sync::Mutex::new(None),
            cancelled: AtomicBool::new(false),
            generation: AtomicU64::new(0),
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
/// Kill a child and reap it by polling `try_wait`, bounded at 5 s.
///
/// Deliberately not `child.kill().await` / `child.wait().await`:
/// tokio's SIGCHLD-driven wait hung indefinitely on CI runners
/// (cancel() never returned and even the caller's 10 s timeout
/// never fired — Phase 3.1 gate investigation, checkpoints showed
/// the hang inside `kill().await`). Polling try_wait is the same
/// mechanism the watchdog already uses successfully.
pub(super) async fn kill_child_bounded(child: &mut tokio::process::Child) {
    let _ = child.start_kill();
    for _ in 0..50 {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

impl TailscaleLoginManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(super) fn with_program(program: String) -> Self {
        Self {
            program,
            ..Self::default()
        }
    }

    /// True while `generation` is still the live login and no
    /// cancel() has landed since it claimed the session.
    pub(super) fn is_current(&self, generation: u64) -> bool {
        !self.cancelled.load(Ordering::SeqCst)
            && self.generation.load(Ordering::SeqCst) == generation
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

    pub(super) fn status_with_live(&self, live: TailscaleStatus) -> TailscaleLoginStatus {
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
        let (already_running, generation) = {
            let mut sess = self.session.lock().unwrap_or_else(|e| e.into_inner());
            let running = sess.as_ref().is_some_and(|s| {
                matches!(
                    s.phase,
                    TailscaleLoginPhase::Starting
                        | TailscaleLoginPhase::WaitingLogin
                        | TailscaleLoginPhase::WaitingApproval
                )
            });
            let generation = if running {
                sess.as_ref().map(|s| s.generation).unwrap_or(0)
            } else {
                let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
                *sess = Some(LoginSession {
                    generation,
                    phase: TailscaleLoginPhase::Starting,
                    login_url: None,
                    started_at: Utc::now().timestamp(),
                    detail: "Waiting for the Tailscale login URL…".into(),
                    error_kind: None,
                });
                self.cancelled.store(false, Ordering::SeqCst);
                generation
            };
            (running, generation)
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
                opensolar_core::runtime::run_command_timeout(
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
        if !self.is_current(generation) {
            // cancel() landed during the version probe: it already
            // marked the session Cancelled; do not spawn or overwrite.
            return self.status_async().await;
        }
        if !version_ok {
            self.set_session(LoginSession {
                generation,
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
            if !self.is_current(generation) {
                return self.status_async().await;
            }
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

        if !self.is_current(generation) {
            return self.status_async().await;
        }
        let mut cmd = tokio::process::Command::new(&self.program);
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // If this start() future (or the manager) is dropped
            // before the child is stored/watched, never orphan
            // `tailscale up`.
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.set_session(LoginSession {
                    generation,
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
        {
            // Re-check under the child lock: cancel() sets
            // `cancelled` before taking this lock, so either it
            // runs after the store (and kills the stored child) or
            // we see the cancellation here and kill it ourselves —
            // the child is never stored unwatched (orphan race).
            let mut slot = self.child.lock().await;
            if !self.is_current(generation) {
                drop(slot);
                kill_child_bounded(&mut child).await;
                return self.status_async().await;
            }
            *slot = Some(child);
        }

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            mgr.run_login_watchdog(generation, stdout, stderr).await;
        });
        self.status_async().await
    }

    pub(super) fn set_session(&self, session: LoginSession) {
        if let Ok(mut g) = self.session.lock() {
            *g = Some(session);
        }
    }

    pub(super) fn update_session(&self, f: impl FnOnce(&mut LoginSession)) {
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
    pub(super) async fn run_login_watchdog(
        self: &Arc<Self>,
        generation: u64,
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
                // Branch guards are load-bearing: without them a
                // pipe at EOF resolves immediately on every loop
                // iteration and busy-spins a Tokio worker at 100%
                // CPU, starving the timer/IO driver (the CI hang).
                tokio::select! {
                    res = async { out_lines.as_mut().unwrap().next_line().await }, if out_lines.is_some() => {
                        match res {
                            Ok(Some(line)) => {
                                if let Some(url) = extract_login_url(&line) {
                                    drain_mgr.update_session(|s| {
                                        if s.generation == generation && s.login_url.is_none() {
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
                    res = async { err_lines.as_mut().unwrap().next_line().await }, if err_lines.is_some() => {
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
                                        if s.generation == generation && s.login_url.is_none() {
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
            if !self.is_current(generation) {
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
                    kill_child_bounded(&mut child).await;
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
                self.finish_after_exit(generation, status.success(), &tail)
                    .await;
            }
            WaitOutcome::Exited(Err(e)) => {
                drain.abort();
                self.finish_failed(
                    generation,
                    &format!("waiting on tailscale up failed: {e}"),
                    "other",
                );
            }
            WaitOutcome::TimedOut => {
                drain.abort();
                if self.is_current(generation) {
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
    pub(super) async fn finish_after_exit(
        &self,
        generation: u64,
        exit_ok: bool,
        stderr_tail: &str,
    ) {
        if !self.is_current(generation) {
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
        self.finish_failed(generation, &detail, kind);
    }

    pub(super) fn finish_failed(&self, generation: u64, detail: &str, kind: &str) {
        if !self.is_current(generation) {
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
        let generation = self.generation.load(Ordering::SeqCst);
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().await.take() {
            kill_child_bounded(&mut child).await;
        }
        // Only mark the session this cancel targeted: a fresh
        // start() that claimed a new generation while we were
        // killing the old child must not be clobbered to Cancelled.
        self.update_session(|s| {
            if s.generation == generation {
                s.phase = TailscaleLoginPhase::Cancelled;
                s.detail = "Login cancelled.".into();
                s.error_kind = None;
            }
        });
    }

    /// Logs the Pi out of its tailnet (`tailscale logout`) and clears the
    /// login session. Used for the wrong-account unjoin / resale-reset path.
    pub async fn logout(&self) -> ProviderActionResult {
        self.cancel().await;
        let logout = tokio::process::Command::new(&self.program)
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
