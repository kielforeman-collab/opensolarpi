use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Per-site RBAC role enforced by the OpenSolarPi Relay Server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteRole {
    Viewer,
    Admin,
    Owner,
}

impl SiteRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            SiteRole::Viewer => "viewer",
            SiteRole::Admin => "admin",
            SiteRole::Owner => "owner",
        }
    }

    pub fn parse_role(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "viewer" => Some(SiteRole::Viewer),
            "admin" => Some(SiteRole::Admin),
            "owner" => Some(SiteRole::Owner),
            _ => None,
        }
    }

    pub fn can_control(&self) -> bool {
        matches!(self, SiteRole::Admin | SiteRole::Owner)
    }

    pub fn can_manage_members(&self) -> bool {
        matches!(self, SiteRole::Owner)
    }

    /// Returns whether this role is permitted to invoke `method` on `path_and_query`
    /// through the Relay / Pi reverse tunnel.
    ///
    /// Viewers are strictly restricted to safe read-only telemetry endpoints: all mutations
    /// and all admin-only GET routes (`/config`, `/remote/*`, `/integrations/*`, `/settings*`,
    /// `/sys/*`, `/diagnostics/*`, or path-traversal attempts) return 403 Forbidden.
    pub fn can_access_proxy_request(&self, method: &str, path_and_query: &str) -> bool {
        if self.can_control() {
            return true;
        }
        let is_read = matches!(method, "GET" | "HEAD" | "OPTIONS");
        if !is_read {
            return false;
        }
        !is_admin_only_proxy_path(path_and_query)
    }
}

/// Returns `true` if `path_and_query` targets an Admin/Owner-only endpoint (or contains
/// path-traversal segments such as `..`) that must never be readable by a `Viewer`.
pub fn is_admin_only_proxy_path(path_and_query: &str) -> bool {
    let raw_path = path_and_query.split('?').next().unwrap_or(path_and_query);
    let lower = raw_path.to_ascii_lowercase();
    if lower.contains("..") || lower.contains("%2e") || lower.contains('\\') {
        return true;
    }
    let segs: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();
    // Strip optional `api/v1` prefix so both `/api/v1/config` and `/config` are caught.
    let rest: &[&str] = match segs.as_slice() {
        ["api", "v1", tail @ ..] => tail,
        all => all,
    };
    if matches!(rest, ["profiles", "custom", ..]) {
        return true;
    }
    matches!(
        rest.first().copied(),
        Some(
            "config"
                | "remote"
                | "integrations"
                | "settings"
                | "sys"
                | "diagnostics"
                | "discovery"
                | "alerts"
                | "automations"
                | "plugins"
                | "auth"
                | "offgrid"
        )
    )
}

/// Ephemeral in-memory live status pill sent in Pi heartbeats for the Multi-Site Switcher.
/// Never persisted to disk on the Relay (zero telemetry storage).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteLivePill {
    pub soc_pct: Option<f64>,
    pub pv_power_w: Option<f64>,
    pub load_power_w: Option<f64>,
    pub grid_power_w: Option<f64>,
    pub online_inverters: u32,
    pub read_only_mode: bool,
}

/// Multiplexed frame exchanged over the persistent outbound Pi <-> Relay WebSocket tunnel.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TunnelFrame {
    /// Sent by Relay immediately on connect with a random nonce to sign with the Pi's Ed25519 key.
    AuthChallenge { nonce: String },

    /// Sent by Pi signing `nonce` with its persistent Ed25519 device keypair.
    AuthResponse {
        site_id: String,
        site_name: String,
        device_public_key: String,
        claim_code: String,
        lan_hint: Option<String>,
        ssh_enabled: bool,
        version: String,
        signature_b64: String,
    },

    /// Sent by Relay once Ed25519 signature is verified.
    AuthOk {
        assigned_site_id: String,
        claimed: bool,
        offline_alert_after_s: u64,
    },

    /// Sent by Relay if authentication fails.
    AuthError { reason: String },

    /// Periodic Pi heartbeat carrying ephemeral summary pill for Multi-Site Switcher & RTT tracking.
    Heartbeat { ts_ms: i64, pill: SiteLivePill },

    /// Relay acknowledgement echoing `ts_ms` so the Pi can compute `tunnel_rtt_ms`.
    HeartbeatAck { ts_ms: i64 },

    /// Proxied REST HTTP request from authenticated Relay user to the Pi's local Axum server.
    HttpRequest {
        req_id: String,
        method: String,
        path_and_query: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        body_b64: String,
        actor_role: SiteRole,
    },

    /// HTTP response returned from the Pi back through the Relay to the client.
    HttpResponse {
        req_id: String,
        status: u16,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        body_b64: String,
    },

    /// Open a multiplexed WebSocket stream (e.g. `/api/v1/ws/stream`) to the local Pi daemon.
    WsOpen {
        stream_id: String,
        path_and_query: String,
        actor_role: SiteRole,
    },

    /// WebSocket text frame forwarded in either direction across the tunnel.
    WsData { stream_id: String, text: String },

    /// Close a multiplexed WebSocket stream.
    WsClose {
        stream_id: String,
        reason: Option<String>,
    },

    /// Open an E2EE raw TCP stream to the Pi's local SSH daemon (only when ssh_enabled on both sides).
    TcpOpen { stream_id: String, target_port: u16 },

    /// Raw opaque bytes forwarded for E2EE SSH (base64-encoded inside tunnel frame).
    TcpData { stream_id: String, data_b64: String },

    /// Close a multiplexed raw TCP stream.
    TcpClose {
        stream_id: String,
        reason: Option<String>,
    },
}

/// Pairing payload encoded inside the Pi's offline QR code for instant phone/portal claiming.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPayload {
    pub relay_url: String,
    pub claim_code: String,
    pub site_id: String,
    pub site_name: String,
    pub device_public_key: String,
    pub lan_hint: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_rbac_blocks_offgrid_and_custom_profiles_but_allows_public_reads() {
        for blocked in [
            "/api/v1/config",
            "/api/v1/offgrid/status",
            "/api/v1/profiles/custom",
            "/api/v1/profiles/custom/my_inv",
            "/api/v1/auth/totp/setup",
            "/api/v1/sys/ota/key",
            "/api/v1/plugins/spot-tariffs",
        ] {
            assert!(
                !SiteRole::Viewer.can_access_proxy_request("GET", blocked),
                "Viewer must be denied GET {blocked}"
            );
            assert!(
                SiteRole::Admin.can_access_proxy_request("GET", blocked),
                "Admin must be allowed GET {blocked}"
            );
        }

        for allowed in [
            "/api/v1/metrics",
            "/api/v1/history",
            "/api/v1/totals",
            "/api/v1/profiles",
        ] {
            assert!(
                SiteRole::Viewer.can_access_proxy_request("GET", allowed),
                "Viewer must be allowed GET {allowed}"
            );
            assert!(
                !SiteRole::Viewer.can_access_proxy_request("POST", allowed),
                "Viewer must be denied POST {allowed}"
            );
        }
    }
}
