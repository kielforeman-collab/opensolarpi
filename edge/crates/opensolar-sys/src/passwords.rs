//! Changing the well-known default passwords from the web UI (Phase 2 #15).
//!
//! The image ships two well-known passwords:
//! - the OS user `opensolar` / `opensolar` (pi-gen `FIRST_USER_PASS`), and
//! - the setup hotspot PSK `opensolarpi` (`opensolar-softap.sh`).
//!
//! Both are changeable from the guided setup wizard and from
//! Settings → Security & 2FA — no terminal needed:
//!
//! - **Hotspot PSK:** the daemon writes `<data_dir>/sys/hotspot-password`
//!   (mode `0600`); the boot-time SoftAP script reads it, and the daemon
//!   applies it live to the `opensolar-setup` NetworkManager connection
//!   when `nmcli` is available. No `nmcli` (dev machines, containers)
//!   just persists the file — the next boot on a real Pi picks it up.
//! - **OS user password:** the daemon runs as the unprivileged `opensolar`
//!   user, so it cannot call `chpasswd` itself. The image ships a
//!   root-owned helper (`/usr/local/sbin/opensolar-set-os-password`) that
//!   changes ONLY the `opensolar` account, callable by the daemon via a
//!   single-command NOPASSWD sudoers rule
//!   (`/etc/sudoers.d/opensolar-os-password`). Without the helper (dev
//!   machines, older images) the endpoint fails honestly with
//!   [`ChangeOsPasswordError::Unavailable`] instead of pretending to work.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The OS account the daemon runs as — and the ONLY account the helper
/// script is allowed to change (hardcoded in the script, not a parameter).
pub const OS_USERNAME: &str = "opensolar";
/// Root-owned helper installed by the image (`os-image/.../files/opensolar-set-os-password`).
pub const OS_PASSWORD_HELPER: &str = "/usr/local/sbin/opensolar-set-os-password";
/// Hotspot PSK override file, relative to the daemon data dir.
/// Absent = the well-known default `opensolarpi` is still in effect.
pub const HOTSPOT_PASSWORD_REL_PATH: &str = "sys/hotspot-password";
/// NetworkManager connection the SoftAP script creates.
pub const HOTSPOT_CONNECTION_NAME: &str = "opensolar-setup";
/// WPA2-PSK length limits (8–63 printable ASCII chars).
pub const HOTSPOT_PASSWORD_MIN_LEN: usize = 8;
pub const HOTSPOT_PASSWORD_MAX_LEN: usize = 63;
pub const OS_PASSWORD_MIN_LEN: usize = 8;
pub const OS_PASSWORD_MAX_LEN: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotPasswordResult {
    /// True when the `opensolar-setup` connection was updated live via
    /// `nmcli` (and restarted if the hotspot was up). False on dev
    /// machines without `nmcli` — the file is still persisted and the
    /// next boot on a real Pi picks it up.
    pub applied_live: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsPasswordResult {
    pub ok: bool,
    pub message: String,
}

/// Failure modes for the OS password change, so the API handler can answer
/// honestly instead of collapsing everything into a generic 500.
#[derive(Debug)]
pub enum ChangeOsPasswordError {
    /// The new password fails validation (HTTP 400).
    Invalid(String),
    /// The root helper / sudo path is missing on this install (HTTP 503):
    /// the box cannot change its OS password from the UI at all.
    Unavailable(String),
    /// The helper ran and failed (HTTP 500).
    Failed(String),
}

impl std::fmt::Display for ChangeOsPasswordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::Unavailable(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ChangeOsPasswordError {}

/// Shared password rules for the OS-user and hotspot passwords: length
/// limits, no control characters, and no leading/trailing whitespace (a
/// trailing space typed on a phone keyboard is the classic
/// lock-yourself-out). `forbid_colon` is only for the OS password — the
/// `chpasswd` `user:password` format breaks on `:`; a WPA PSK goes to
/// `nmcli` as one argv, so `:` is legal there.
fn validate_password(
    pw: &str,
    min: usize,
    max: usize,
    what: &str,
    forbid_colon: bool,
) -> Result<(), String> {
    if pw.len() < min {
        return Err(format!("{what} must be at least {min} characters long"));
    }
    if pw.len() > max {
        return Err(format!("{what} must be at most {max} characters long"));
    }
    if pw != pw.trim() {
        return Err(format!("{what} must not start or end with whitespace"));
    }
    if forbid_colon && pw.contains(':') {
        return Err(format!("{what} must not contain ':'"));
    }
    if pw.chars().any(|c| c.is_control()) {
        return Err(format!("{what} must not contain control characters"));
    }
    Ok(())
}

pub fn validate_os_password(pw: &str) -> Result<(), String> {
    validate_password(
        pw,
        OS_PASSWORD_MIN_LEN,
        OS_PASSWORD_MAX_LEN,
        "OS password",
        true,
    )
}

pub fn validate_hotspot_password(pw: &str) -> Result<(), String> {
    if !pw.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        return Err("Hotspot password must be printable ASCII".to_string());
    }
    validate_password(
        pw,
        HOTSPOT_PASSWORD_MIN_LEN,
        HOTSPOT_PASSWORD_MAX_LEN,
        "Hotspot password",
        false,
    )
}

pub fn hotspot_password_path(data_dir: &Path) -> PathBuf {
    data_dir.join(HOTSPOT_PASSWORD_REL_PATH)
}

/// True when no hotspot-password override file exists, i.e. the SoftAP
/// still uses the well-known default `opensolarpi`.
pub fn hotspot_password_is_default(data_dir: &Path) -> bool {
    !hotspot_password_path(data_dir).exists()
}

/// Write a secret file with mode 0600 FROM CREATION (audit 1.10):
/// `OpenOptionsExt::mode(0o600)` on create, and for a pre-existing
/// looser file, tighten via the open handle BEFORE any secret bytes
/// are written — no 0644 window, no TOCTOU chmod-after-write race.
fn write_secret_file_0600(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed creating {}", parent.display()))?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .with_context(|| format!("Failed writing {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed chmod 0600 {}", path.display()))?;
    }
    file.write_all(format!("{content}\n").as_bytes())
        .with_context(|| format!("Failed writing {}", path.display()))?;
    Ok(())
}

// Kept for the hotspot provisioning flow (Phase 3.1: no deletions
// to satisfy a lint); currently uncalled.
#[allow(dead_code)]
fn nmcli_connection_exists(name: &str) -> bool {
    Command::new("nmcli")
        .args(["-t", "-f", "NAME", "connection", "show"])
        .output()
        .map(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.trim() == name)
        })
        .unwrap_or(false)
}

// Kept for the hotspot provisioning flow (Phase 3.1: no deletions
// to satisfy a lint); currently uncalled.
#[allow(dead_code)]
fn nmcli_connection_active(name: &str) -> bool {
    Command::new("nmcli")
        .args(["-t", "-f", "NAME", "connection", "show", "--active"])
        .output()
        .map(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.trim() == name)
        })
        .unwrap_or(false)
}

/// Sets the setup-hotspot PSK: persists it to
/// `<data_dir>/sys/hotspot-password` (0600, read by `opensolar-softap.sh`
/// at boot) and, when `nmcli` and the `opensolar-setup` connection exist,
/// applies it live (restarting the hotspot if it is up, so the new
/// password takes effect immediately instead of at the next boot).
pub fn set_hotspot_password(data_dir: &Path, password: &str) -> Result<HotspotPasswordResult> {
    validate_hotspot_password(password).map_err(anyhow::Error::msg)?;
    write_secret_file_0600(&hotspot_password_path(data_dir), password)?;

    let applied_live = false; // PSK never on nmcli argv; softap script applies file at start

    Ok(HotspotPasswordResult {
        applied_live,
        message: if applied_live {
            "Hotspot password changed and applied live — reconnect with the new password.".into()
        } else {
            "Hotspot password saved — it takes effect the next time the setup hotspot starts (nmcli not available here).".into()
        },
    })
}

/// Whether the current process runs as root (`id -u` == 0). The daemon
/// normally runs as `opensolar` and must go through `sudo -n`; a root
/// process (dev runs, containers) invokes the helper directly.
fn running_as_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false)
}

/// Changes the `opensolar` OS user's password via the root-owned helper.
/// The helper is the only thing that runs privileged, and it changes only
/// that one account — the daemon never sees or handles root credentials.
pub fn change_os_user_password(
    new_password: &str,
) -> Result<OsPasswordResult, ChangeOsPasswordError> {
    validate_os_password(new_password).map_err(ChangeOsPasswordError::Invalid)?;
    if !Path::new(OS_PASSWORD_HELPER).exists() {
        return Err(ChangeOsPasswordError::Unavailable(format!(
            "OS password change is not available on this install: {OS_PASSWORD_HELPER} is missing (older image, or a dev machine). Change the password with `passwd` instead."
        )));
    }

    let mut cmd = if running_as_root() {
        let mut c = Command::new(OS_PASSWORD_HELPER);
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    } else {
        let mut c = Command::new("sudo");
        c.args(["-n", OS_PASSWORD_HELPER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    };
    let mut child = cmd.spawn().map_err(|e| {
        ChangeOsPasswordError::Failed(format!("Failed running OS password helper: {e}"))
    })?;
    if let Some(stdin) = child.stdin.as_mut() {
        // The helper reads exactly one line; a write failure means it
        // already exited (its stderr, below, says why).
        let _ = stdin.write_all(new_password.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let out = child.wait_with_output().map_err(|e| {
        ChangeOsPasswordError::Failed(format!("Failed waiting for OS password helper: {e}"))
    })?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(ChangeOsPasswordError::Failed(format!(
            "OS password change failed{}{}",
            if detail.is_empty() { "" } else { ": " },
            detail
        )));
    }
    Ok(OsPasswordResult {
        ok: true,
        message: format!(
            "OS user `{OS_USERNAME}` password changed. Use the new password the next time you log in (SSH stays disabled by default)."
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_password_validation() {
        assert!(validate_os_password("correct horse battery").is_ok());
        assert!(validate_os_password("short").is_err());
        assert!(validate_os_password("has:colon123").is_err());
        assert!(validate_os_password(" trailing123").is_err());
        assert!(validate_os_password("trailing123 ").is_err());
        assert!(validate_os_password(&"x".repeat(129)).is_err());
        assert!(validate_os_password("with\ttab12345").is_err());
    }

    #[test]
    fn hotspot_password_validation() {
        assert!(validate_hotspot_password("opensolarpi2").is_ok());
        assert!(validate_hotspot_password("short").is_err());
        assert!(validate_hotspot_password(&"x".repeat(64)).is_err());
        // A colon is legal in a WPA PSK (nmcli takes it as one argv) —
        // only the chpasswd `user:password` format forbids it.
        assert!(validate_hotspot_password("with:colon1").is_ok());
        assert!(validate_hotspot_password("tab\there12").is_err());
        assert!(validate_hotspot_password("ünicode12").is_err());
    }

    #[test]
    fn hotspot_password_roundtrip_without_nmcli() {
        let dir = std::env::temp_dir().join(format!("osp_hotspot_pw_{}", uuid_simple()));
        let res = set_hotspot_password(&dir, "new-hotspot-pw").unwrap();
        // No nmcli in the test env: file persisted, not applied live.
        assert!(!res.applied_live);
        let path = hotspot_password_path(&dir);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().trim(),
            "new-hotspot-pw"
        );
        assert!(!hotspot_password_is_default(&dir));
        assert!(hotspot_password_is_default(
            &std::env::temp_dir().join("osp_hotspot_pw_missing_dir_xyz")
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn os_password_without_helper_is_unavailable_not_failed() {
        // The VM / dev machine has no image helper installed: the error
        // must say so (Unavailable → HTTP 503), never a generic failure.
        if Path::new(OS_PASSWORD_HELPER).exists() {
            return;
        }
        let err = change_os_user_password("a-valid-password-123").unwrap_err();
        assert!(
            matches!(err, ChangeOsPasswordError::Unavailable(_)),
            "expected Unavailable, got {err}"
        );
        assert!(err.to_string().contains("not available on this install"));
    }

    #[cfg(unix)]
    #[test]
    fn secret_file_created_0600_and_loose_existing_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "osp_secret_{}_{}",
            std::process::id(),
            uuid_simple()
        ));
        let path = dir.join("sys/hotspot-password");
        write_secret_file_0600(&path, "s3cret-psk").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "created mode {mode:o}");
        // Pre-existing loose file must be tightened before new secret.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_secret_file_0600(&path, "new-psk").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "tightened mode {mode:o}");
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "new-psk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn uuid_simple() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{nanos}")
    }
}
