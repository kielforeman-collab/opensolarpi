//! Split from `first_run.rs` (Phase 2.2) — moved verbatim;
//! visibility widened to pub(crate) where siblings need it.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::api::{self, Api};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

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

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn is_not_found(err: &str) -> bool {
    err.contains("HTTP 404")
}

/// Split a `lan_hint` like `http://192.168.1.42:18081` into
/// (host, ip, port). Returns the raw hint as host when it cannot be
/// parsed; port defaults to 8080 when the hint names none.
pub(crate) fn split_lan_hint(hint: &str) -> (String, String, u16) {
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
pub(crate) fn explicit_port(url: &str) -> Option<u16> {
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
