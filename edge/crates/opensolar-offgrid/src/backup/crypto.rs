#[allow(unused_imports)]
use super::*;

/// Derives a 32-byte ChaCha20-Poly1305 encryption key and a 32-byte outer HMAC-SHA256 key
/// from `passphrase` and random `salt` using OWASP Argon2id (19 MiB, t=2, p=1 — fits Pi Zero 2 W).
pub(super) fn derive_keys_argon2id(passphrase: &str, salt: &[u8]) -> Result<([u8; 32], [u8; 32])> {
    let params = Params::new(19_456, 2, 1, Some(64))
        .map_err(|e| anyhow!("Invalid Argon2id parameters: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut derived = [0u8; 64];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut derived)
        .map_err(|e| anyhow!("Argon2id key derivation failed: {e}"))?;
    let mut enc_key = [0u8; 32];
    let mut mac_key = [0u8; 32];
    enc_key.copy_from_slice(&derived[..32]);
    mac_key.copy_from_slice(&derived[32..64]);
    Ok((enc_key, mac_key))
}
#[cfg(test)]
pub(super) fn compute_envelope_mac(
    mac_key: &[u8; 32],
    version: u32,
    salt: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    let mut mac = <HmacSha256 as HmacKeyInit>::new_from_slice(mac_key)?;
    mac.update(BACKUP_MAGIC.as_bytes());
    mac.update(&version.to_le_bytes());
    mac.update(salt);
    mac.update(nonce);
    mac.update(ciphertext);
    Ok(mac.finalize().into_bytes().to_vec())
}
pub(super) fn verify_envelope_mac(
    mac_key: &[u8; 32],
    version: u32,
    salt: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    expected_tag: &[u8],
) -> Result<()> {
    let mut mac = <HmacSha256 as HmacKeyInit>::new_from_slice(mac_key)?;
    mac.update(BACKUP_MAGIC.as_bytes());
    mac.update(&version.to_le_bytes());
    mac.update(salt);
    mac.update(nonce);
    mac.update(ciphertext);
    mac.verify_slice(expected_tag)
        .map_err(|_| anyhow!("Backup authentication failed — wrong passphrase or corrupted file"))
}
/// Writes `bytes` to `path` with mode `0600` (owner read/write only) from creation on Unix.
pub(super) fn write_file_0600(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("Failed creating 0600 file {}", path.display()))?;
        f.write_all(bytes)?;
        f.flush()?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)?;
    }
    Ok(())
}
/// Legacy v1 KDF (iterated SHA-256, 8192 rounds) — read-only compatibility for restoring
/// pre-hardening `.ospbak` archives. Never used to create new backups.
pub(super) fn derive_keys_v1_legacy(passphrase: &str, salt: &[u8]) -> ([u8; 32], [u8; 32]) {
    let mut state = {
        let mut h = Sha256::new();
        h.update(b"opensolarpi-offline-backup-v1");
        h.update(salt);
        h.update(passphrase.as_bytes());
        h.finalize()
    };
    for _ in 0..8192 {
        let mut h = Sha256::new();
        h.update(state);
        h.update(salt);
        state = h.finalize();
    }
    let mut enc_h = Sha256::new();
    enc_h.update(b"enc");
    enc_h.update(state);
    let enc_key: [u8; 32] = enc_h.finalize().into();

    let mut mac_h = Sha256::new();
    mac_h.update(b"mac");
    mac_h.update(state);
    let mac_key: [u8; 32] = mac_h.finalize().into();

    (enc_key, mac_key)
}
/// Legacy v1 SHA-256-CTR keystream XOR — read-only compatibility for v1 `.ospbak` restore.
pub(super) fn xor_keystream_v1_legacy(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (counter, chunk) in (0_u64..).zip(data.chunks(32)) {
        let mut h = Sha256::new();
        h.update(key);
        h.update(nonce);
        h.update(counter.to_le_bytes());
        let block = h.finalize();
        for (i, b) in chunk.iter().enumerate() {
            out.push(b ^ block[i]);
        }
    }
    out
}
/// RAII guard that removes a temporary backup staging directory or file on scope exit or panic.
pub(super) struct TempCleanupGuard {
    pub(super) path: PathBuf,
}
impl TempCleanupGuard {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path }
    }
}
impl Drop for TempCleanupGuard {
    fn drop(&mut self) {
        if self.path.is_dir() {
            let _ = std::fs::remove_dir_all(&self.path);
        } else {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
/// Create a private owner-only (`0700`) staging directory so no non-owner user can access
/// plaintext SQLite snapshots even during `VACUUM INTO`.
pub(super) fn create_private_staging_dir(parent: &Path, name: &str) -> Result<PathBuf> {
    let dir = parent.join(name);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("Failed creating 0700 staging dir {}", dir.display()))?;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}
/// Removes any leftover plaintext temporary SQLite staging files/directories from prior crashes
/// (`.tmp-*.db`, `.tmp-staging-*`). Safe to call on startup and before each backup.
pub fn cleanup_stale_backup_temps(data_dir: &Path, cfg: &OfflineBackupConfig) -> usize {
    let target_dir = resolve_backup_dir(data_dir, cfg);
    let mut removed = 0usize;
    let Ok(entries) = std::fs::read_dir(&target_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if (name.starts_with(".tmp-") && name.ends_with(".db")) || name.starts_with(".tmp-staging-")
        {
            let p = entry.path();
            let ok = if p.is_dir() {
                std::fs::remove_dir_all(&p).is_ok()
            } else {
                std::fs::remove_file(&p).is_ok()
            };
            if ok {
                removed += 1;
            }
        }
    }
    removed
}
