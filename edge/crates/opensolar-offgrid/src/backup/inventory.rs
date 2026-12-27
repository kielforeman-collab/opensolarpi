#[allow(unused_imports)]
use super::*;

pub fn resolve_backup_dir(data_dir: &Path, cfg: &OfflineBackupConfig) -> PathBuf {
    if let Some(custom) = cfg.target_dir.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(custom.trim());
        let forbidden = [
            "/etc", "/usr", "/bin", "/sbin", "/boot", "/proc", "/sys", "/dev",
        ];
        if p.is_absolute()
            && !forbidden.iter().any(|f| p.starts_with(f))
            && (p.exists() || std::fs::create_dir_all(&p).is_ok())
        {
            return p;
        }
    }
    data_dir.join("backups")
}
/// Domain-separation label for the device-derived backup-download
/// passphrase. Distinct from the TOTP wrapping label
/// (`opensolarpi/totp-secret-wrap/v1`) — same trust boundary: anyone
/// who can read `<data_dir>/keys/device.key` can derive it, exactly
/// like the TOTP wrap key. That is the same boundary as the session
/// secret, which also lives in `<data_dir>/keys/`.
pub const BACKUP_DOWNLOAD_PASSPHRASE_LABEL: &str = "opensolarpi/backup-download/v1";
/// Passphrase for backups created by the auth-gated download endpoint
/// (GET /api/v1/offgrid/backup/download): the hex of the HMAC-derived
/// wrapping key for the download label. Stable per device and never
/// shown to the user — the download needs no passphrase prompt, and a
/// downloaded `.ospbak` restores with a blank passphrase (see
/// `resolve_backup_passphrase`). 64 hex chars, well above the 12-char
/// minimum in `create_encrypted_backup`.
pub fn device_download_passphrase(data_dir: &Path) -> Result<String> {
    let identity = opensolar_core::DeviceIdentity::load_or_generate(
        &data_dir.join("keys").join("device.key"),
    )?;
    let key = identity.derive_wrapping_key(BACKUP_DOWNLOAD_PASSPHRASE_LABEL);
    Ok(key.iter().map(|b| format!("{b:02x}")).collect())
}
/// Resolves the passphrase for verify/restore: a blank passphrase
/// means "a backup downloaded from this Pi" — the device-derived
/// download key. A non-blank passphrase is used as given (backups
/// created with an explicit passphrase still need that passphrase).
pub fn resolve_backup_passphrase(passphrase: &str, data_dir: &Path) -> Result<String> {
    if passphrase.trim().is_empty() {
        device_download_passphrase(data_dir)
    } else {
        Ok(passphrase.to_string())
    }
}
pub fn list_backups(data_dir: &Path, cfg: &OfflineBackupConfig) -> BackupInventory {
    let dir = resolve_backup_dir(data_dir, cfg);
    let mut backups = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".ospbak") {
                if let Ok(meta) = entry.metadata() {
                    let created = meta
                        .modified()
                        .ok()
                        .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339())
                        .unwrap_or_default();
                    backups.push(BackupFileInfo {
                        filename: name,
                        path: path.display().to_string(),
                        size_bytes: meta.len(),
                        created_at: created,
                        encrypted: true,
                    });
                }
            }
        }
    }
    backups.sort_by(|a, b| b.filename.cmp(&a.filename));
    BackupInventory {
        target_dir: dir.display().to_string(),
        keep_last: cfg.keep_last,
        backups,
    }
}
