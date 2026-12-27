#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MqttConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub topic_prefix: String,
    pub ha_discovery: bool,
    pub allow_setting_writes: bool,
    pub use_tls: bool,
}
impl Default for MqttConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".into(),
            port: 1883,
            username: None,
            password: None,
            topic_prefix: "opensolar".into(),
            ha_discovery: true,
            allow_setting_writes: false,
            use_tls: false,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    pub mode: RemoteMode,
    pub device_public_key: String,
    pub claim_code: String,
    pub lan_hint: Option<String>,
    pub tailscale_enabled: bool,
    pub tailscale_login_server: Option<String>,
    /// Phase 1: true once a phone has completed the first-boot claim
    /// handshake (`POST /api/v1/setup/claim`). The first-run QR screen
    /// disappears once this is set; re-pair goes through the authenticated
    /// rotate endpoint instead.
    pub claimed: bool,
    /// Unix expiry of the current claim code / onboarding QR. While
    /// unclaimed the daemon rotates the code every 10 minutes
    /// (Dec 11 2026 first-boot decision); 0 = no expiry recorded yet
    /// (older configs — the next setup-state read rotates).
    pub claim_expires_at_unix: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMode {
    LocalOnly,
    Tailscale,
}
impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            mode: RemoteMode::LocalOnly,
            device_public_key: "ed25519:uninitialized".into(),
            claim_code: String::new(),
            lan_hint: Some("http://opensolar.local:8080".into()),
            tailscale_enabled: false,
            tailscale_login_server: None,
            claimed: false,
            claim_expires_at_unix: 0,
        }
    }
}
