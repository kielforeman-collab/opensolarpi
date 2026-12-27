use anyhow::Result;
use opensolar_core::HdmiMode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HdmiStatus {
    pub active_mode: HdmiMode,
    pub mode_file: String,
    pub is_raspberry_pi: bool,
    pub estimated_power_savings_mw: u32,
    pub estimated_ram_savings_mb: u32,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HdmiSwitchResult {
    pub mode: HdmiMode,
    pub applied_live: bool,
    pub commands_attempted: Vec<String>,
    pub message: String,
}

fn resolve_mode_file(data_dir: &Path) -> PathBuf {
    let sys_etc = Path::new("/etc/opensolar/hdmi-mode");
    if sys_etc.parent().map(|p| p.exists()).unwrap_or(false)
        && std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(sys_etc)
            .is_ok()
    {
        return sys_etc.to_path_buf();
    }
    data_dir.join("sys").join("hdmi-mode")
}

pub fn is_raspberry_pi() -> bool {
    std::fs::read_to_string("/proc/device-tree/model")
        .map(|s| s.to_lowercase().contains("raspberry pi"))
        .unwrap_or(false)
}

pub fn read_hdmi_status(data_dir: &Path, configured_mode: HdmiMode) -> HdmiStatus {
    let mode_file = resolve_mode_file(data_dir);
    let active_mode = std::fs::read_to_string(&mode_file)
        .ok()
        .and_then(|s| match s.trim() {
            "disabled" => Some(HdmiMode::Disabled),
            "console" => Some(HdmiMode::Console),
            "kiosk" => Some(HdmiMode::Kiosk),
            _ => None,
        })
        .unwrap_or(configured_mode);

    let (power_mw, ram_mb, note) = match active_mode {
        HdmiMode::Disabled => (
            200,
            250,
            "Headless mode active — HDMI blanked & kiosk stopped to minimize Pi power and RAM."
                .into(),
        ),
        HdmiMode::Console => (
            0,
            220,
            "Linux TTY / boot diagnostics console active on HDMI output.".into(),
        ),
        HdmiMode::Kiosk => (
            0,
            0,
            "Fullscreen Chromium touchscreen kiosk active (http://127.0.0.1:8080).".into(),
        ),
    };

    HdmiStatus {
        active_mode,
        mode_file: mode_file.display().to_string(),
        is_raspberry_pi: is_raspberry_pi(),
        estimated_power_savings_mw: power_mw,
        estimated_ram_savings_mb: ram_mb,
        note,
    }
}

/// Phase 1 #1 — first-boot kiosk reconciliation.
///
/// Effective HDMI target:
/// - unclaimed + `kiosk_on_first_boot` → `Kiosk` (the first-run QR screen),
///   regardless of the user's stored `hdmi_mode` preference;
/// - otherwise → the user's `hdmi_mode` preference.
///
/// Applies the target only when the live mode file disagrees (idempotent
/// across reboots), and only on a Raspberry Pi — on dev machines this is a
/// no-op so local development never touches HDMI state. Returns the switch
/// result when a change was applied, `None` when already at target (or not
/// a Pi); callers log the error.
pub fn reconcile_first_boot_hdmi(
    data_dir: &Path,
    configured_mode: HdmiMode,
    kiosk_on_first_boot: bool,
    unclaimed: bool,
) -> Result<Option<HdmiSwitchResult>> {
    if !is_raspberry_pi() {
        return Ok(None);
    }
    let target = if unclaimed && kiosk_on_first_boot {
        HdmiMode::Kiosk
    } else {
        configured_mode
    };
    let current = read_hdmi_status(data_dir, configured_mode).active_mode;
    if current == target {
        return Ok(None);
    }
    Ok(Some(apply_hdmi_mode(data_dir, target)?))
}

/// Switches HDMI output mode (`disabled`, `console`, `kiosk`) and persists the mode marker
/// used by `opensolar-kiosk.service` on boot. Safely degrades on non-Pi / container hosts.
pub fn apply_hdmi_mode(data_dir: &Path, mode: HdmiMode) -> Result<HdmiSwitchResult> {
    let mode_file = resolve_mode_file(data_dir);
    if let Some(parent) = mode_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let label = match mode {
        HdmiMode::Disabled => "disabled",
        HdmiMode::Console => "console",
        HdmiMode::Kiosk => "kiosk",
    };
    std::fs::write(&mode_file, format!("{label}\n"))?;

    let mut attempted = Vec::new();
    let mut applied_live = false;

    if is_raspberry_pi() {
        match mode {
            HdmiMode::Disabled => {
                attempted.push("systemctl stop opensolar-kiosk.service".into());
                let _ = Command::new("systemctl")
                    .args(["stop", "opensolar-kiosk.service"])
                    .status();
                attempted.push("vcgencmd display_power 0".into());
                if let Ok(st) = Command::new("vcgencmd")
                    .args(["display_power", "0"])
                    .status()
                {
                    applied_live = st.success();
                }
            }
            HdmiMode::Console => {
                attempted.push("systemctl stop opensolar-kiosk.service".into());
                let _ = Command::new("systemctl")
                    .args(["stop", "opensolar-kiosk.service"])
                    .status();
                attempted.push("vcgencmd display_power 1".into());
                if let Ok(st) = Command::new("vcgencmd")
                    .args(["display_power", "1"])
                    .status()
                {
                    applied_live = st.success();
                }
            }
            HdmiMode::Kiosk => {
                attempted.push("vcgencmd display_power 1".into());
                let _ = Command::new("vcgencmd")
                    .args(["display_power", "1"])
                    .status();
                attempted.push("systemctl enable --now opensolar-kiosk.service".into());
                if let Ok(st) = Command::new("systemctl")
                    .args(["enable", "--now", "opensolar-kiosk.service"])
                    .status()
                {
                    applied_live = st.success();
                }
            }
        }
    }

    let message = if applied_live {
        format!("Switched Raspberry Pi HDMI output to `{label}`.")
    } else {
        format!(
            "Saved HDMI mode `{label}` to {}. On Raspberry Pi OS image this controls vcgencmd & opensolar-kiosk.service.",
            mode_file.display()
        )
    };

    Ok(HdmiSwitchResult {
        mode,
        applied_live,
        commands_attempted: attempted,
        message,
    })
}
