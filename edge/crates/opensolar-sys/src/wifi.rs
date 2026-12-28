use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiProvisioningStatus {
    pub softap_ssid: String,
    pub softap_active: bool,
    pub ble_service_uuid: String,
    pub ble_onboarding_enabled: bool,
    pub active_ssid: Option<String>,
    pub lan_ip: Option<String>,
    pub mdns_service: String,
    pub volatile_journald: bool,
    /// True when no hotspot-password override file exists, i.e. the SoftAP
    /// still uses the well-known default `opensolarpi` (Phase 2 #15).
    /// `detect_wifi_status` cannot see the data dir, so it reports
    /// `false`; the API handler overwrites it with the real value.
    #[serde(default)]
    pub hotspot_password_is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiProvisionRequest {
    pub ssid: String,
    pub password: String,
    #[serde(default)]
    pub country: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiProvisionResult {
    pub applied_live: bool,
    pub ssid: String,
    pub message: String,
}

/// Standard OpenSolarPi BLE GATT provisioning service UUID (shared
/// with Capacitor mobile app). Valid hex (audit-verification
/// §3.7#7: the old "0000os01-..." contained non-hex `o`/`s` and no
/// BLE stack would accept it): "opensolarpi" in ASCII hex plus a
/// counter suffix — service `...690000000000`, Wi-Fi characteristic
/// `...690000000001` (mobile `OPENSOLAR_BLE_WIFI_CHAR_UUID`).
pub const OPENSOLAR_BLE_SERVICE_UUID: &str = "6f70656e-736f-6c61-7270-690000000000";

pub fn detect_wifi_status(softap_prefix: &str, ble_enabled: bool) -> WifiProvisioningStatus {
    let suffix = std::fs::read_to_string("/etc/machine-id")
        .ok()
        .map(|s| s.trim().chars().take(4).collect::<String>().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "PI64".into());
    let softap_ssid = format!("{softap_prefix}-{suffix}");

    let active_ssid = Command::new("iwgetid")
        .arg("-r")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let lan_ip = Command::new("hostname")
        .arg("-I")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()
                .map(ToString::to_string)
        });

    let softap_active = active_ssid.as_deref() == Some(softap_ssid.as_str());
    let volatile_journald = Path::new("/etc/systemd/journald.conf.d/opensolar-volatile.conf")
        .exists()
        || std::fs::read_to_string("/etc/systemd/journald.conf")
            .map(|c| c.contains("Storage=volatile"))
            .unwrap_or(false);

    WifiProvisioningStatus {
        softap_ssid,
        softap_active,
        ble_service_uuid: OPENSOLAR_BLE_SERVICE_UUID.into(),
        ble_onboarding_enabled: ble_enabled,
        active_ssid,
        lan_ip,
        mdns_service: "_opensolar._tcp.local (port 8080) + _https._tcp (port 443, Caddy)".into(),
        volatile_journald,
        // Real value is filled in by the API handler, which knows the
        // data dir; `false` here means "unknown", never "changed".
        hotspot_password_is_default: false,
    }
}

/// Provisions Wi-Fi credentials via NetworkManager (`nmcli`) or writes a fallback profile under
/// `<data_dir>/sys/wifi-provisioning.json` when running in dev/container environments.
pub fn provision_wifi(data_dir: &Path, req: &WifiProvisionRequest) -> Result<WifiProvisionResult> {
    if req.ssid.trim().is_empty()
        || req.ssid.trim().starts_with('-')
        || req.password.starts_with('-')
        || req.ssid.chars().any(|c| c.is_control())
    {
        anyhow::bail!("Wi-Fi SSID cannot be empty");
    }

    // Never put the PSK on nmcli argv (visible in /proc). Persist 0600 for the boot helper.
    // Store provisioning intent provisioning intent (without plaintext PSK in logs) for appliance boot helper
    let sys_dir = data_dir.join("sys");
    std::fs::create_dir_all(&sys_dir)?;
    let record = serde_json::json!({
        "ssid": req.ssid,
        "password": req.password,
        "country": req.country.clone().unwrap_or_else(|| "US".into()),
        "configured_at": chrono::Utc::now().to_rfc3339(),
    });
    let prov_path = sys_dir.join("wifi-provisioning.json");
    // Mode 0600 from creation (audit 1.10), tightened on the open
    // handle before the PSK bytes land — no 0644 window.
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&prov_path)
        .with_context(|| format!("Failed writing {}", prov_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(serde_json::to_string_pretty(&record)?.as_bytes())?;

    Ok(WifiProvisionResult {
        applied_live: false,
        ssid: req.ssid.clone(),
        message: format!(
            "Saved Wi-Fi provisioning profile for `{}` (0600, PSK never on argv). Applies on next boot/helper run.",
            req.ssid
        ),
    })
}
