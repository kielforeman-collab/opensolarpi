#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertChannelConfig {
    pub id: String,
    pub name: String,
    pub kind: AlertChannelKind,
    pub endpoint: String,
    pub token_or_secret: Option<String>,
    pub enabled: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertChannelKind {
    Ntfy,
    Gotify,
    Telegram,
    Discord,
    Webhook,
}
/// Phase 4 Raspberry Pi OS appliance settings (HDMI mode, SoftAP/BLE onboarding, signed OTA).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdmiMode {
    /// Default headless mode: saves ~200mW and ~250MB RAM.
    #[default]
    Disabled,
    /// Standard Linux TTY / boot console on HDMI.
    Console,
    /// Fullscreen Chromium touchscreen kiosk displaying the OpenSolarPi PWA.
    Kiosk,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplianceConfig {
    pub hdmi_mode: HdmiMode,
    /// Phase 1 #1: when true (default), a Pi with no owner yet boots into
    /// the kiosk showing the first-run QR screen, regardless of
    /// `hdmi_mode`. Once the site is claimed the daemon falls back to the
    /// user's `hdmi_mode` preference. The Ecosystem & Pi HDMI toggle still
    /// owns `hdmi_mode`; this only governs the pre-claim override.
    pub kiosk_on_first_boot: bool,
    pub softap_ssid_prefix: String,
    pub ble_onboarding_enabled: bool,
    pub ota_channel: String,
    pub ota_manifest_url: String,
    /// Optional hex-encoded ML-DSA-87 (FIPS 204) release signing public key
    /// for OTA verification (5,184 hex chars = 2,592-byte key). Release
    /// builds bake the official key in as the default via the
    /// `OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX` build-time env var (see
    /// the `OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX` build env); dev builds default to None,
    /// so OTA apply fails closed until a key is configured.
    pub ota_mldsa87_public_key_hex: Option<String>,
    pub ota_watchdog_seconds: u64,
}
/// Build-time default for the OTA release signing key: release CI exports
/// `OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX` (read from
/// `deploy/ota-mldsa87-public-key.hex`) when building the Pi image / RPM /
/// Windows binaries, so shipped daemons trust official releases out of the
/// box. Unset in dev/test builds -> None -> OTA apply fails closed.

impl Default for ApplianceConfig {
    fn default() -> Self {
        Self {
            hdmi_mode: HdmiMode::Disabled,
            kiosk_on_first_boot: true,
            softap_ssid_prefix: "OpenSolarPi".into(),
            ble_onboarding_enabled: true,
            ota_channel: "stable".into(),
            ota_manifest_url:
                // The releases.opensolarpi.org domain does not exist; the signed
                // manifest is published as a GitHub release asset on every tag.
                "https://github.com/kielforeman-collab/opensolarpi/releases/latest/download/manifest.json"
                    .into(),
            ota_mldsa87_public_key_hex: option_env!("OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            ota_watchdog_seconds: 60,
        }
    }
}
