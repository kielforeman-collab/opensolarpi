use anyhow::Result;
use serde::{Deserialize, Serialize};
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

/// Standard OpenSolarPi BLE GATT provisioning service UUID (shared with Capacitor mobile app).
pub const OPENSOLAR_BLE_SERVICE_UUID: &str = "0000os01-736f-6c61-7270-696f70656e00";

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
    if req.ssid.trim().is_empty() {
        anyhow::bail!("Wi-Fi SSID cannot be empty");
    }

    let nmcli_out = Command::new("nmcli")
        .args([
            "device",
            "wifi",
            "connect",
            req.ssid.trim(),
            "password",
            &req.password,
        ])
        .output();

    if let Ok(out) = nmcli_out {
        if out.status.success() {
            return Ok(WifiProvisionResult {
                applied_live: true,
                ssid: req.ssid.clone(),
                message: format!(
                    "Connected to Wi-Fi SSID `{}` via NetworkManager. SoftAP will shut down automatically.",
                    req.ssid
                ),
            });
        }
    }

    // Store sanitized provisioning intent (without plaintext PSK in logs) for appliance boot helper
    let sys_dir = data_dir.join("sys");
    std::fs::create_dir_all(&sys_dir)?;
    let record = serde_json::json!({
        "ssid": req.ssid,
        "country": req.country.clone().unwrap_or_else(|| "US".into()),
        "configured_at": chrono::Utc::now().to_rfc3339(),
    });
    std::fs::write(
        sys_dir.join("wifi-provisioning.json"),
        serde_json::to_string_pretty(&record)?,
    )?;

    Ok(WifiProvisionResult {
        applied_live: false,
        ssid: req.ssid.clone(),
        message: format!(
            "Saved Wi-Fi provisioning profile for `{}` (nmcli unavailable in non-Pi host). On the Pi SD image, opensolar-softap applies this automatically.",
            req.ssid
        ),
    })
}
