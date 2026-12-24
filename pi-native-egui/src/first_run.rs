//! First-run (onboarding) screen — Phase 1 #2 + Phase 1b #3.
//!
//! Shown on first boot when no owner exists, and never again once the
//! site is claimed. Two QRs, both EcLevel H with the UFP centre emblem
//! (see `auth::qr_image_with_logo`):
//! - Left: the onboarding payload (plain link
//!   `http://<lan-ip>:<serving-port>/setup?v=1&host=…&ip=…&site=…&pub=…
//!   &claim=OSP-XXXX-XXXX&exp=…`, openable by any phone camera) +
//!   the 8-char claim code in
//!   large type as the no-camera fallback.
//! - Right: the Tailscale interactive-login URL, with states waiting /
//!   waiting-for-approval / connected / login-expired / no-internet.
//!
//! Daemon contract (landed in `edge/` on this branch —
//! `edge/crates/opensolar-api/src/setup.rs`,
//! `edge/crates/opensolar-core/src/onboarding.rs`,
//! `edge/crates/opensolar-core/src/providers.rs`):
//! - `GET /api/v1/setup/state` ->
//!   `{claimed, owner_exists, setup_required, site_id, site_name,
//!     claim_code?, onboarding_uri?}` — the URI is the canonical
//!   `http://<lan-ip>:<serving-port>/setup?v=1&host=…&site=…&pub=…&claim=…&exp=…&ip=…`
//!   (optional `&name=…`), fresh 15-minute expiry per call.
//! - `POST /api/v1/remote/tailscale/login/start` `{}` and
//!   `GET /api/v1/remote/tailscale/login/status` ->
//!   `{phase: "idle"|"starting"|"waiting_login"|"waiting_approval"|
//!     "connected"|"failed"|"expired"|"cancelled", login_url?,
//!     tailnet?, dns_name?, ip_addresses?, detail, error_kind?}`
//!   (`error_kind`: `tailnet_lock` / `needs_approval` / `permission` /
//!   `network` / `other`).
//!
//! Until a daemon with those endpoints answers, the poll falls back
//! to endpoints that exist today: `GET /api/v1/auth/status`
//! (`setup_required` = unclaimed) + `GET /api/v1/remote/status`
//! (`claim_code`, `site_id`, `device_public_key`, `lan_hint`), and
//! the setup-link payload is built client-side from those fields in the
//! same canonical shape. A missing Tailscale login endpoint degrades
//! to `TsState::Unavailable` instead of failing the screen. A daemon
//! that does not answer at all degrades to a waiting state — the
//! screen never crashes or blanks on a missing backend.

use crate::api::{self, Api};
use crate::auth;
use crate::lcars;
use egui::{Color32, FontFamily, FontId, RichText, TextureHandle};
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How far ahead the client-side fallback payload expiry is set
/// (10 minutes — the daemon rotates the claim code every 10 minutes
/// while unclaimed, Dec 11 2026 decision, and the poll refreshes
/// the payload each cycle).
pub const FALLBACK_PAYLOAD_TTL_SECS: u64 = 600;

/// One poll cycle's view of the setup state.
#[derive(Clone, Debug, Default)]
pub struct SetupPoll {
    /// The daemon answered at all.
    pub reachable: bool,
    /// An owner has claimed this site.
    pub claimed: bool,
    /// A phone has connected but the claim has not completed yet.
    pub phone_connected: bool,
    /// Full setup-link payload to encode, if known.
    pub payload: Option<String>,
    /// 8-char claim code (`OSP-XXXX-XXXX`), if known.
    pub claim_code: Option<String>,
    /// Unix expiry of the current claim code (10-minute rotation),
    /// shown honestly under the code.
    pub claim_expires_at_unix: Option<u64>,
    /// Last poll error, for the waiting-state note.
    pub error: Option<String>,
}

/// Onboarding phase shown on the screen: waiting -> phone connected
/// -> done. Derived from the poll, never set by the UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OnboardPhase {
    Waiting,
    PhoneConnected,
    Done,
}

impl SetupPoll {
    pub fn phase(&self) -> OnboardPhase {
        if self.claimed {
            OnboardPhase::Done
        } else if self.phone_connected {
            OnboardPhase::PhoneConnected
        } else {
            OnboardPhase::Waiting
        }
    }
}

/// Tailscale interactive-login state (Phase 1b #3).
#[derive(Clone, Debug, PartialEq)]
pub enum TsState {
    /// No status yet (daemon unreachable, or login not started).
    Unknown,
    /// Login URL issued, waiting for a scan.
    Waiting,
    /// Scanned + signed in; the tailnet admin must approve the device.
    WaitingApproval,
    /// Joined a tailnet.
    Connected {
        tailnet_ip: String,
        magic_dns: String,
        tailnet: String,
    },
    /// The login URL expired before anyone scanned it.
    Expired,
    /// `tailscale up` exited non-zero (Tailnet Lock, no network,
    /// permission …); `detail` is the daemon's message.
    Failed { detail: String },
    /// The Pi has no internet route to login.tailscale.com.
    NoInternet,
    /// The daemon has no interactive-login endpoint (older build).
    Unavailable,
}

impl TsState {
    pub fn label(&self) -> &'static str {
        match self {
            TsState::Unknown => "WAITING",
            TsState::Waiting => "WAITING FOR SCAN",
            TsState::WaitingApproval => "WAITING FOR APPROVAL",
            TsState::Connected { .. } => "CONNECTED",
            TsState::Expired => "LOGIN EXPIRED",
            TsState::Failed { .. } => "LOGIN FAILED",
            TsState::NoInternet => "NO INTERNET",
            TsState::Unavailable => "NOT AVAILABLE",
        }
    }
}

/// One poll cycle's Tailscale view.
#[derive(Clone, Debug, Default)]
pub struct TsPoll {
    pub state: TsState,
    pub login_url: Option<String>,
}

impl Default for TsState {
    fn default() -> Self {
        TsState::Unknown
    }
}

/// Build the versioned onboarding payload (one source of truth for
/// the client-side fallback; the daemon builds the same shape in
/// `OnboardingPayload::to_uri` — canonical order `v, host, site, pub,
/// claim, exp`, then `&ip=` when the LAN IP is known).
pub fn build_onboarding_payload(
    host: &str,
    ip: &str,
    site: &str,
    pubkey: &str,
    claim: &str,
    exp_unix: u64,
    port: u16,
) -> String {
    let port = if port == 0 { 8080 } else { port };
    // Plain web link (Dec 7 phone test: a custom osp:// scheme scans
    // as "app not found" with no app installed). Authority is the LAN
    // IP when known, else the mDNS host — same rule as the daemon's
    // OnboardingPayload::to_uri.
    let authority = if ip.is_empty() { host } else { ip };
    let mut uri = format!(
        "http://{authority}:{port}/setup?v=1&host={}&site={}&pub={}&claim={}&exp={}",
        api::url_encode(host),
        api::url_encode(site),
        api::url_encode(pubkey),
        api::url_encode(claim),
        exp_unix,
    );
    if !ip.is_empty() {
        uri.push_str(&format!("&ip={}", api::url_encode(ip)));
    }
    if port != 8080 {
        uri.push_str(&format!("&port={port}"));
    }
    uri
}

/// Rewrite a legacy `osp://onboard?...` payload (older daemon) as the
/// plain web link `http://<ip-or-host>:<port>/setup?...` (Dec 7 phone
/// test: osp:// scans as "app not found"). http(s) passes through.
pub fn normalize_onboarding_uri(uri: &str) -> String {
    let Some(query) = uri.strip_prefix("osp://onboard?") else {
        return uri.to_string();
    };
    let param = |key: &str| {
        query.split('&').find_map(|kv| {
            kv.split_once('=')
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        })
    };
    let authority = param("ip")
        .filter(|s| !s.is_empty())
        .or_else(|| param("host"))
        .unwrap_or_else(|| "opensolar.local".to_string());
    // Serving port rides in `port=` for non-default daemons.
    let port = param("port")
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p != 0)
        .unwrap_or(8080);
    format!("http://{authority}:{port}/setup?{query}")
}

/// True when two payloads differ only in the `exp=` value.
pub fn same_payload_except_exp(a: &str, b: &str) -> bool {
    fn strip_exp(uri: &str) -> String {
        uri.split('&')
            .filter(|kv| !kv.starts_with("exp=") && !kv.contains("?exp="))
            .collect::<Vec<_>>()
            .join("&")
    }
    strip_exp(a) == strip_exp(b)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_not_found(err: &str) -> bool {
    err.contains("HTTP 404")
}

/// Split a `lan_hint` like `http://192.168.1.42:18081` into
/// (host, ip, port). Returns the raw hint as host when it cannot be
/// parsed; port defaults to 8080 when the hint names none.
fn split_lan_hint(hint: &str) -> (String, String, u16) {
    let no_scheme = hint.split("://").nth(1).unwrap_or(hint);
    let hostport = no_scheme.split('/').next().unwrap_or(no_scheme);
    let host = hostport.split(':').next().unwrap_or(hostport).to_string();
    let port = hostport
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .filter(|p| *p != 0)
        .unwrap_or(8080);
    let ip = if host
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
    {
        host.clone()
    } else {
        String::new()
    };
    (host, ip, port)
}

/// Explicit `:port` in a URL authority, if present.
fn explicit_port(url: &str) -> Option<u16> {
    let no_scheme = url.split("://").nth(1).unwrap_or(url);
    let hostport = no_scheme.split('/').next().unwrap_or(no_scheme);
    hostport
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .filter(|p| *p != 0)
}

/// Poll the daemon once for setup state. Tries the Phase 1 endpoint
/// first, falls back to the endpoints that exist today.
pub fn poll_setup(api: &Api) -> SetupPoll {
    match api.setup_state() {
        Ok(v) => {
            let claimed = v.get("claimed").and_then(|b| b.as_bool()).unwrap_or(false);
            let payload = v
                .get("onboarding_uri")
                .or_else(|| v.get("onboarding_payload"))
                .or_else(|| v.get("payload"))
                .and_then(|s| s.as_str())
                .map(|s| s.to_string());
            return SetupPoll {
                reachable: true,
                claimed,
                phone_connected: v
                    .get("phone_connected")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false),
                payload,
                claim_code: v
                    .get("claim_code")
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string()),
                claim_expires_at_unix: v.get("claim_expires_at_unix").and_then(|n| n.as_u64()),
                error: None,
            };
        }
        Err(e) => {
            if !is_not_found(&e) {
                return SetupPoll {
                    reachable: false,
                    error: Some(e),
                    ..Default::default()
                };
            }
            // Endpoint not built yet: fall back to auth/status +
            // remote/status and build the payload client-side.
        }
    }
    let setup_required = match api.auth_status() {
        Ok(v) => v
            .get("setup_required")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
        Err(e) => {
            return SetupPoll {
                reachable: false,
                error: Some(e),
                ..Default::default()
            }
        }
    };
    if !setup_required {
        return SetupPoll {
            reachable: true,
            claimed: true,
            ..Default::default()
        };
    }
    let remote = api.remote_status().ok();
    let claim_code = remote
        .as_ref()
        .and_then(|v| v.get("claim_code"))
        .and_then(|s| s.as_str())
        .map(|s| s.to_string());
    let site_id = remote
        .as_ref()
        .and_then(|v| v.get("site_id"))
        .and_then(|s| s.as_str())
        .unwrap_or("opensolarpi")
        .to_string();
    let pubkey = remote
        .as_ref()
        .and_then(|v| v.get("device_public_key"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let lan_hint = remote
        .as_ref()
        .and_then(|v| v.get("lan_hint"))
        .and_then(|s| s.as_str())
        .unwrap_or("http://opensolar.local:8080")
        .to_string();
    let (host, ip, hint_port) = split_lan_hint(&lan_hint);
    // The daemon URL this panel is actually talking to names the
    // real serving port; lan_hint may still say 8080.
    let port = explicit_port(&api.base).unwrap_or(hint_port);
    let payload = claim_code.as_ref().map(|claim| {
        build_onboarding_payload(
            &host,
            &ip,
            &site_id,
            &pubkey,
            claim,
            now_unix() + FALLBACK_PAYLOAD_TTL_SECS,
            port,
        )
    });
    SetupPoll {
        reachable: true,
        claimed: false,
        phone_connected: false,
        payload,
        claim_code,
        claim_expires_at_unix: Some(now_unix() + FALLBACK_PAYLOAD_TTL_SECS),
        error: None,
    }
}

/// Map a daemon login phase onto `TsState`. The daemon reports
/// `phase` (snake_case `TailscaleLoginPhase`); `state` is accepted as
/// a fallback spelling. `error_kind` separates a network failure
/// (no internet) from the other failure classes.
pub fn ts_state_from_str(s: &str, v: &Value) -> TsState {
    match s {
        "waiting_login" | "waiting" => TsState::Waiting,
        "waiting_for_approval" | "waiting-approval" | "pending_approval" | "waiting_approval" => {
            TsState::WaitingApproval
        }
        "connected" => TsState::Connected {
            tailnet_ip: v
                .get("ip_addresses")
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string(),
            magic_dns: v
                .get("dns_name")
                .or_else(|| v.get("magic_dns"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string(),
            tailnet: v
                .get("tailnet")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string(),
        },
        "expired" => TsState::Expired,
        "failed" => match v.get("error_kind").and_then(|s| s.as_str()) {
            Some("network") => TsState::NoInternet,
            Some("needs_approval") => TsState::WaitingApproval,
            _ => TsState::Failed {
                detail: v
                    .get("detail")
                    .and_then(|s| s.as_str())
                    .unwrap_or("The login failed.")
                    .to_string(),
            },
        },
        "no_internet" | "offline" => TsState::NoInternet,
        _ => TsState::Unknown,
    }
}

/// Poll the daemon once for Tailscale login status. Returns
/// `Unavailable` when the endpoint does not exist yet (older daemon),
/// `Unknown` when the daemon does not answer.
pub fn poll_tailscale(api: &Api) -> TsPoll {
    match api.tailscale_login_status() {
        Ok(v) => {
            let state = v
                .get("phase")
                .or_else(|| v.get("state"))
                .and_then(|s| s.as_str())
                .unwrap_or("unknown");
            TsPoll {
                state: ts_state_from_str(state, &v),
                login_url: v
                    .get("login_url")
                    .and_then(|s| s.as_str())
                    .map(|s| s.to_string()),
            }
        }
        Err(e) => {
            if is_not_found(&e) {
                TsPoll {
                    state: TsState::Unavailable,
                    login_url: None,
                }
            } else {
                TsPoll::default()
            }
        }
    }
}

/// The first-run screen's live state. Owned by `App`; the poll thread
/// sends `Msg::FirstRun` snapshots into it.
pub struct FirstRun {
    /// Show the screen (true until the site is claimed).
    pub active: bool,
    /// Demo data for screenshots/QA (`--demo-firstrun`): fabricated
    /// payload + fake Tailscale URL, no daemon needed. Never set on a
    /// real Pi boot.
    pub demo: bool,
    pub setup: SetupPoll,
    pub ts: TsState,
    pub ts_url: Option<String>,
    /// Last poll error, shown in the waiting state.
    pub note: String,
    /// Cached QR textures, rebuilt only when the payload changes.
    onboard_tex: Option<TextureHandle>,
    onboard_payload: String,
    ts_tex: Option<TextureHandle>,
    ts_payload: String,
    /// When the last poll arrived (the screen repaints on a timer
    /// while active, so a stale daemon shows as waiting, not frozen).
    pub last_poll: Option<Instant>,
}

impl FirstRun {
    pub fn new(active: bool, demo: bool) -> Self {
        let mut fr = FirstRun {
            active,
            demo,
            setup: SetupPoll::default(),
            ts: TsState::Unknown,
            ts_url: None,
            note: String::new(),
            onboard_tex: None,
            onboard_payload: String::new(),
            ts_tex: None,
            ts_payload: String::new(),
            last_poll: None,
        };
        if demo {
            fr.setup = SetupPoll {
                reachable: true,
                claimed: false,
                phone_connected: false,
                payload: Some(build_onboarding_payload(
                    "opensolar.local",
                    "192.168.1.42",
                    "osp-home",
                    "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                    "OSP-AB12-CD34",
                    now_unix() + FALLBACK_PAYLOAD_TTL_SECS,
                    8080,
                )),
                claim_code: Some("OSP-AB12-CD34".to_string()),
                claim_expires_at_unix: Some(now_unix() + FALLBACK_PAYLOAD_TTL_SECS),
                error: None,
            };
            fr.ts = TsState::Waiting;
            fr.ts_url = Some("https://login.tailscale.com/a/DEMO-LOGIN-CODE".to_string());
        }
        fr
    }

    pub fn phase(&self) -> OnboardPhase {
        self.setup.phase()
    }

    /// The poll thread's snapshot lands here (called from `App::ui`
    /// when a `Msg::FirstRun` arrives).
    pub fn apply_poll(&mut self, mut setup: SetupPoll, ts: TsPoll) {
        // QR stability (Dec 14 phone test): the pattern changed every
        // poll because `exp=` is recomputed per render (fallback path:
        // now+TTL each poll; daemon path can tick by a second). Keep
        // the on-screen payload while only `exp=` moved — it changes
        // for real only when the claim code rotates (10 min).
        // Also rewrite a legacy `osp://onboard` URI from an older
        // daemon to the plain web link a phone camera can open.
        if let Some(p) = setup.payload.take() {
            let p = normalize_onboarding_uri(&p);
            setup.payload = Some(match &self.setup.payload {
                Some(old) if same_payload_except_exp(old, &p) => old.clone(),
                _ => p,
            });
        }
        self.setup = setup;
        self.ts = ts.state;
        self.ts_url = ts.login_url;
        self.last_poll = Some(Instant::now());
        if self.setup.claimed {
            self.active = false;
        }
    }

    /// (Re)build the onboarding QR texture when the payload changed.
    fn onboard_texture(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let payload = self.setup.payload.clone()?;
        if self.onboard_tex.is_none() || self.onboard_payload != payload {
            let logo = auth::load_emblem();
            let img = logo
                .as_ref()
                .and_then(|l| auth::qr_image_with_logo(&payload, l))
                .or_else(|| auth::qr_image_with_level(&payload, qrcode::EcLevel::H));
            self.onboard_tex = img.map(|i| {
                ctx.load_texture("first-run-onboard-qr", i, egui::TextureOptions::NEAREST)
            });
            self.onboard_payload = payload;
        }
        self.onboard_tex.clone()
    }

    /// (Re)build the Tailscale login QR texture when the URL changed.
    fn ts_texture(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let url = self.ts_url.clone()?;
        if self.ts_tex.is_none() || self.ts_payload != url {
            let logo = auth::load_emblem();
            let img = logo
                .as_ref()
                .and_then(|l| auth::qr_image_with_logo(&url, l))
                .or_else(|| auth::qr_image_with_level(&url, qrcode::EcLevel::H));
            self.ts_tex = img.map(|i| {
                ctx.load_texture("first-run-tailscale-qr", i, egui::TextureOptions::NEAREST)
            });
            self.ts_payload = url;
        }
        self.ts_tex.clone()
    }
}

/// The poll loop run by the background thread in `App::new`: every 2 s
/// it polls setup state, starts the Tailscale interactive login once
/// while unclaimed, and polls its status. Sends snapshots on `tx` and
/// returns (thread exits) once the site is claimed.
pub fn poll_loop(api: Api, tx: std::sync::mpsc::Sender<crate::Msg>) {
    let mut ts_started = false;
    loop {
        let setup = poll_setup(&api);
        let mut ts = poll_tailscale(&api);
        if !setup.claimed && !ts_started && ts.state != TsState::Unavailable {
            // Start the interactive login once; the process behind it
            // must stay alive until approval, so this is a single
            // start, never a per-poll restart.
            match api.tailscale_login_start() {
                Ok(v) => {
                    ts_started = true;
                    let state = v
                        .get("phase")
                        .or_else(|| v.get("state"))
                        .and_then(|s| s.as_str())
                        .unwrap_or("waiting_login");
                    ts = TsPoll {
                        state: ts_state_from_str(state, &v),
                        login_url: v
                            .get("login_url")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string())
                            .or(ts.login_url),
                    };
                }
                Err(e) => {
                    if is_not_found(&e) {
                        ts = TsPoll {
                            state: TsState::Unavailable,
                            login_url: None,
                        };
                    }
                    // Any other error: leave Unknown; the next poll
                    // retries the start.
                }
            }
        }
        let claimed = setup.claimed;
        if tx.send(crate::Msg::FirstRun(setup, ts)).is_err() {
            return;
        }
        if claimed {
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn heading(ui: &mut egui::Ui, text: &str, color: Color32, s: f32) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(
                (20.0 * s).max(12.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ))
            .color(color),
    );
}

fn body(ui: &mut egui::Ui, text: &str, s: f32) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(
                (15.0 * s).max(10.0),
                FontFamily::Name(lcars::FONT_ANTONIO.into()),
            ))
            .color(lcars::text()),
    );
}

impl crate::App {
    /// The first-run screen: two QR columns under an LCARS title bar.
    /// This is a dedicated screen, not a layout JSON — it must render
    /// before any layout screen loads, and even when the daemon is
    /// unreachable.
    pub fn first_run_view(&mut self, ui: &mut egui::Ui) {
        let s = self.scale;
        let demo = self.first_run.demo;
        // Keep polling the screen state while it is up.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        let avail = ui.available_rect_before_wrap();
        let p = ui.painter().clone();
        p.rect_filled(avail, 0.0, lcars::BLACK);

        // ---- Title bar ----
        let phase = self.first_run.phase();
        let (phase_text, phase_color) = match phase {
            OnboardPhase::Waiting => ("WAITING FOR PHONE", lcars::accent()),
            OnboardPhase::PhoneConnected => ("PHONE CONNECTED", lcars::bright_blue()),
            OnboardPhase::Done => ("SETUP COMPLETE", lcars::GREEN),
        };
        let bar_h = 44.0 * s;
        let bar = egui::Rect::from_min_size(avail.min, egui::Vec2::new(avail.width(), bar_h));
        p.rect_filled(bar, 0.0, lcars::accent());
        p.text(
            egui::Pos2::new(bar.min.x + 14.0 * s, bar.center().y),
            egui::Align2::LEFT_CENTER,
            "OPENSOLARPI  •  FIRST RUN SETUP",
            FontId::new(
                (22.0 * s).max(13.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ),
            lcars::TEXT_ON_LIGHT,
        );
        p.text(
            egui::Pos2::new(bar.max.x - 14.0 * s, bar.center().y),
            egui::Align2::RIGHT_CENTER,
            if demo {
                format!("DEMO  •  {phase_text}")
            } else {
                phase_text.to_string()
            },
            FontId::new(
                (16.0 * s).max(10.0),
                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
            ),
            lcars::TEXT_ON_LIGHT,
        );

        // ---- Two QR columns ----
        let content = egui::Rect::from_min_max(
            egui::Pos2::new(avail.min.x, bar.max.y + 10.0 * s),
            egui::Pos2::new(avail.max.x, avail.max.y - 30.0 * s),
        );
        let col_w = content.width() / 2.0;
        let qr_side = (col_w.min(content.height() - 150.0 * s)).clamp(160.0, 520.0);

        // Left: onboarding QR.
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    content.min,
                    egui::Pos2::new(content.min.x + col_w, content.max.y),
                ))
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        left.add_space(4.0 * s);
        heading(&mut left, "1 · PAIR YOUR PHONE", lcars::accent(), s);
        body(&mut left, "Point your phone at this code", s);
        left.add_space(8.0 * s);
        if let Some(tex) = self.first_run.onboard_texture(ui.ctx()) {
            left.image((tex.id(), egui::Vec2::splat(qr_side)));
        } else {
            // No payload yet (daemon unreachable or no claim code):
            // a waiting box, never a blank hole.
            let (rect, _) =
                left.allocate_exact_size(egui::Vec2::splat(qr_side), egui::Sense::hover());
            p.rect_filled(rect, 0.0, lcars::dark());
            p.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0, lcars::accent()),
                egui::StrokeKind::Middle,
            );
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "WAITING FOR THE PI…",
                FontId::new(
                    (16.0 * s).max(10.0),
                    FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                ),
                lcars::text(),
            );
        }
        left.add_space(8.0 * s);
        match self.first_run.setup.claim_code.clone() {
            Some(code) => {
                left.label(
                    RichText::new(&code)
                        .font(FontId::new(
                            (34.0 * s).max(18.0),
                            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                        ))
                        .color(lcars::text_number()),
                );
                body(
                    &mut left,
                    "No camera? Type this code in the app instead.",
                    s,
                );
                if let Some(exp) = self.first_run.setup.claim_expires_at_unix {
                    let secs = exp.saturating_sub(now_unix());
                    body(
                        &mut left,
                        &format!(
                            "Code refreshes in {}m (rotates every 10 minutes).",
                            secs.div_ceil(60)
                        ),
                        s,
                    );
                }
            }
            None => {
                body(&mut left, "Waiting for the Pi to issue a claim code…", s);
            }
        }

        // Right: Tailscale login QR.
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    egui::Pos2::new(content.min.x + col_w, content.min.y),
                    content.max,
                ))
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        right.add_space(4.0 * s);
        heading(
            &mut right,
            "2 · REMOTE ACCESS — TAILSCALE",
            lcars::bright_blue(),
            s,
        );
        let ts_state = self.first_run.ts.clone();
        match &ts_state {
            TsState::Waiting | TsState::Unknown => {
                body(
                    &mut right,
                    "Scan to sign in with Google — the Pi joins your tailnet.",
                    s,
                );
                right.add_space(8.0 * s);
                if let Some(tex) = self.first_run.ts_texture(ui.ctx()) {
                    right.image((tex.id(), egui::Vec2::splat(qr_side)));
                } else {
                    let (rect, _) =
                        right.allocate_exact_size(egui::Vec2::splat(qr_side), egui::Sense::hover());
                    p.rect_filled(rect, 0.0, lcars::dark());
                    p.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0, lcars::bright_blue()),
                        egui::StrokeKind::Middle,
                    );
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if self.first_run.setup.reachable {
                            "WAITING FOR LOGIN LINK…"
                        } else {
                            "WAITING FOR THE PI…"
                        },
                        FontId::new(
                            (16.0 * s).max(10.0),
                            FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                        ),
                        lcars::text(),
                    );
                }
                right.add_space(8.0 * s);
                body(
                    &mut right,
                    "One Google tap creates a free Tailscale account in your name. Optional — setup works locally without it.",
                    s,
                );
            }
            TsState::WaitingApproval => {
                right.add_space(8.0 * s);
                body(&mut right, "Signed in — waiting for approval.", s);
                body(
                    &mut right,
                    "Approve this Pi in the Tailscale admin console (Machines).",
                    s,
                );
            }
            TsState::Connected {
                tailnet_ip,
                magic_dns,
                tailnet,
            } => {
                right.add_space(8.0 * s);
                body(&mut right, "This Pi joined your tailnet.", s);
                if !tailnet.is_empty() {
                    right.label(
                        RichText::new(format!("Tailnet: {tailnet}"))
                            .font(FontId::new(
                                (18.0 * s).max(11.0),
                                FontFamily::Name(lcars::FONT_ANTONIO_BOLD.into()),
                            ))
                            .color(lcars::text_number()),
                    );
                }
                if !tailnet_ip.is_empty() {
                    body(&mut right, &format!("Tailnet IP: {tailnet_ip}"), s);
                }
                if !magic_dns.is_empty() {
                    body(&mut right, &format!("Address: {magic_dns}"), s);
                }
                body(
                    &mut right,
                    "On your phone, install Tailscale, sign in with the same Google account, and connect.",
                    s,
                );
            }
            TsState::Expired | TsState::Failed { .. } => {
                right.add_space(8.0 * s);
                match &ts_state {
                    TsState::Failed { detail } => {
                        body(&mut right, "The Tailscale login failed.", s);
                        body(&mut right, detail, s);
                    }
                    _ => {
                        body(
                            &mut right,
                            "This login link expired before anyone scanned it.",
                            s,
                        );
                    }
                }
                right.add_space(8.0 * s);
                if crate::lcars_widgets::lcars_button(
                    &mut right,
                    "REGENERATE LOGIN QR",
                    lcars::bright_blue(),
                    240.0 * s,
                    30.0 * s,
                ) {
                    match self.api.tailscale_login_start() {
                        Ok(v) => {
                            self.first_run.ts_url = v
                                .get("login_url")
                                .and_then(|u| u.as_str())
                                .map(|u| u.to_string());
                            self.first_run.ts = TsState::Waiting;
                        }
                        Err(e) => {
                            self.first_run.note = format!("Regenerate failed: {e}");
                        }
                    }
                }
            }
            TsState::NoInternet => {
                right.add_space(8.0 * s);
                body(&mut right, "No internet connection.", s);
                body(
                    &mut right,
                    "Check the Pi's network, then this screen retries on its own.",
                    s,
                );
            }
            TsState::Unavailable => {
                right.add_space(8.0 * s);
                body(
                    &mut right,
                    "Tailscale login is not available on this build yet.",
                    s,
                );
                body(
                    &mut right,
                    "Pair the phone first — remote access can be set up from Settings later.",
                    s,
                );
            }
        }
        if !self.first_run.note.is_empty() {
            right.label(RichText::new(&self.first_run.note.clone()).color(lcars::orange_red()));
        }

        // ---- Bottom strip ----
        let foot = egui::Pos2::new(avail.min.x + 14.0 * s, avail.max.y - 22.0 * s);
        let foot_text = if !self.first_run.setup.reachable {
            "Waiting for the daemon — this screen appears once the Pi answers. Setup completes on your phone; this screen disappears once the Pi is claimed."
        } else {
            "Setup completes on your phone — this screen disappears once the Pi is claimed, and never appears again."
        };
        p.text(
            foot,
            egui::Align2::LEFT_BOTTOM,
            foot_text,
            FontId::new(
                (13.0 * s).max(9.0),
                FontFamily::Name(lcars::FONT_ANTONIO.into()),
            ),
            lcars::text(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_shape_matches_contract() {
        let p = build_onboarding_payload(
            "opensolar.local",
            "192.168.1.42",
            "osp-home",
            "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "OSP-AB12-CD34",
            1790000000,
            8080,
        );
        // Plain web link; authority is the LAN IP when known.
        assert!(p.starts_with("http://192.168.1.42:8080/setup?v=1&"));
        // Canonical param order (daemon OnboardingPayload::to_uri):
        // v, host, site, pub, claim, exp, then &ip=.
        assert!(p.starts_with(
            "http://192.168.1.42:8080/setup?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3A"
        ));
        assert!(p.ends_with("&ip=192.168.1.42"));
        for kv in [
            "host=opensolar.local",
            "ip=192.168.1.42",
            "site=osp-home",
            "claim=OSP-AB12-CD34",
            "exp=1790000000",
        ] {
            assert!(p.contains(kv), "payload missing {kv}: {p}");
        }
        // The ed25519 public key is URL-encoded (':' and '=' must not
        // appear raw in a query value).
        assert!(p.contains("pub=ed25519%3A"));
        assert!(!p.contains("pub=ed25519:"));
        assert!(p.contains("%3D"));
    }

    #[test]
    fn lan_hint_split() {
        assert_eq!(
            split_lan_hint("http://192.168.1.42:8080"),
            ("192.168.1.42".to_string(), "192.168.1.42".to_string(), 8080)
        );
        assert_eq!(
            split_lan_hint("http://opensolar.local:8080"),
            ("opensolar.local".to_string(), String::new(), 8080)
        );
        assert_eq!(
            split_lan_hint("http://192.168.1.42:18081"),
            (
                "192.168.1.42".to_string(),
                "192.168.1.42".to_string(),
                18081
            )
        );
        let p2 = build_onboarding_payload(
            "opensolar.local",
            "192.168.1.42",
            "osp-home",
            "ed25519:AAAA",
            "OSP-AB12-CD34",
            1790000000,
            18081,
        );
        assert!(p2.starts_with("http://192.168.1.42:18081/setup?"), "{p2}");
        assert!(p2.ends_with("&port=18081"), "{p2}");
        assert_eq!(
            split_lan_hint("opensolar.local"),
            ("opensolar.local".to_string(), String::new(), 8080)
        );
    }

    #[test]
    fn phase_transitions() {
        let waiting = SetupPoll {
            reachable: true,
            ..Default::default()
        };
        assert_eq!(waiting.phase(), OnboardPhase::Waiting);
        let connected = SetupPoll {
            reachable: true,
            phone_connected: true,
            ..Default::default()
        };
        assert_eq!(connected.phase(), OnboardPhase::PhoneConnected);
        let done = SetupPoll {
            reachable: true,
            claimed: true,
            phone_connected: true,
            ..Default::default()
        };
        assert_eq!(done.phase(), OnboardPhase::Done);
        // Claimed wins over phone-connected.
        assert_eq!(done.phase(), OnboardPhase::Done);
    }

    #[test]
    fn tailscale_state_mapping() {
        // Real daemon shape: {phase (snake_case), login_url?,
        // tailnet?, dns_name?, ip_addresses?, detail, error_kind?}
        let v = serde_json::json!({
            "phase": "connected",
            "ip_addresses": ["100.64.0.5"],
            "dns_name": "osp-home.tailnet.ts.net",
            "tailnet": "kiel@example.com",
            "detail": "Running",
        });
        assert_eq!(ts_state_from_str("waiting_login", &v), TsState::Waiting);
        assert_eq!(
            ts_state_from_str("waiting_approval", &v),
            TsState::WaitingApproval
        );
        assert_eq!(
            ts_state_from_str("connected", &v),
            TsState::Connected {
                tailnet_ip: "100.64.0.5".to_string(),
                magic_dns: "osp-home.tailnet.ts.net".to_string(),
                tailnet: "kiel@example.com".to_string(),
            }
        );
        assert_eq!(ts_state_from_str("expired", &v), TsState::Expired);
        assert_eq!(ts_state_from_str("idle", &v), TsState::Unknown);
        assert_eq!(ts_state_from_str("starting", &v), TsState::Unknown);
        assert_eq!(ts_state_from_str("bogus", &v), TsState::Unknown);
        // Failed splits on error_kind.
        let net = serde_json::json!({"error_kind": "network", "detail": "no route"});
        assert_eq!(ts_state_from_str("failed", &net), TsState::NoInternet);
        let appr = serde_json::json!({"error_kind": "needs_approval", "detail": "x"});
        assert_eq!(ts_state_from_str("failed", &appr), TsState::WaitingApproval);
        let lock = serde_json::json!({
            "error_kind": "tailnet_lock",
            "detail": "Tailnet Lock: needs signing from a trusted node.",
        });
        assert_eq!(
            ts_state_from_str("failed", &lock),
            TsState::Failed {
                detail: "Tailnet Lock: needs signing from a trusted node.".to_string(),
            }
        );
    }

    #[test]
    fn demo_state_is_complete_for_screenshots() {
        let fr = FirstRun::new(true, true);
        assert!(fr.active);
        assert!(fr.setup.payload.is_some());
        assert_eq!(fr.setup.claim_code.as_deref(), Some("OSP-AB12-CD34"));
        assert_eq!(fr.ts, TsState::Waiting);
        assert!(fr.ts_url.is_some());
        assert_eq!(fr.phase(), OnboardPhase::Waiting);
    }
    #[test]
    fn legacy_osp_uri_normalizes_to_web_link() {
        let legacy = "osp://onboard?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3AAAA&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42";
        assert_eq!(
            normalize_onboarding_uri(legacy),
            "http://192.168.1.42:8080/setup?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3AAAA&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42"
        );
        let web = "http://192.168.1.42:8080/setup?v=1&claim=X&exp=1";
        assert_eq!(normalize_onboarding_uri(web), web);
    }

    #[test]
    fn exp_only_change_is_same_payload() {
        let a =
            "http://192.168.1.42:8080/setup?v=1&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42";
        let b =
            "http://192.168.1.42:8080/setup?v=1&claim=OSP-AB12-CD34&exp=1790000001&ip=192.168.1.42";
        let c =
            "http://192.168.1.42:8080/setup?v=1&claim=OSP-ZZ99-YY88&exp=1790000600&ip=192.168.1.42";
        assert!(same_payload_except_exp(a, b));
        assert!(!same_payload_except_exp(a, c));
    }
}
