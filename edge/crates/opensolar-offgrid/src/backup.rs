use anyhow::{anyhow, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::Utc;
use hmac::{Hmac, Mac};
use opensolar_core::{AppConfig, OfflineBackupConfig};
use opensolar_storage::Storage;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

type HmacSha256 = Hmac<Sha256>;

const BACKUP_MAGIC: &str = "OPENSOLARPI-ENC-BACKUP";
const BACKUP_ENVELOPE_VERSION: u32 = 2;
pub const MIN_BACKUP_PASSPHRASE_LEN: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupFileInfo {
    pub filename: String,
    pub path: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupInventory {
    pub target_dir: String,
    pub keep_last: usize,
    pub backups: Vec<BackupFileInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupActionResult {
    pub ok: bool,
    pub path: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub files_included: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupBundlePlaintext {
    version: u32,
    created_at: String,
    site_id: String,
    config_json: String,
    sqlite_db_b64: String,
    device_key_b64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedBackupEnvelope {
    magic: String,
    version: u32,
    created_at: String,
    salt_b64: String,
    nonce_b64: String,
    ciphertext_b64: String,
    hmac_sha256_b64: String,
}

pub fn resolve_backup_dir(data_dir: &Path, cfg: &OfflineBackupConfig) -> PathBuf {
    if let Some(custom) = cfg.target_dir.as_deref().filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(custom.trim());
        if p.exists() || std::fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    data_dir.join("backups")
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

/// Derives a 32-byte ChaCha20-Poly1305 encryption key and a 32-byte outer HMAC-SHA256 key
/// from `passphrase` and random `salt` using OWASP Argon2id (19 MiB, t=2, p=1 — fits Pi Zero 2 W).
fn derive_keys_argon2id(passphrase: &str, salt: &[u8]) -> Result<([u8; 32], [u8; 32])> {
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

fn compute_envelope_mac(
    mac_key: &[u8; 32],
    version: u32,
    salt: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(mac_key)?;
    mac.update(BACKUP_MAGIC.as_bytes());
    mac.update(&version.to_le_bytes());
    mac.update(salt);
    mac.update(nonce);
    mac.update(ciphertext);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn verify_envelope_mac(
    mac_key: &[u8; 32],
    version: u32,
    salt: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    expected_tag: &[u8],
) -> Result<()> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(mac_key)?;
    mac.update(BACKUP_MAGIC.as_bytes());
    mac.update(&version.to_le_bytes());
    mac.update(salt);
    mac.update(nonce);
    mac.update(ciphertext);
    mac.verify_slice(expected_tag)
        .map_err(|_| anyhow!("Backup authentication failed — wrong passphrase or corrupted file"))
}

/// Writes `bytes` to `path` with mode `0600` (owner read/write only) from creation on Unix.
fn write_file_0600(path: &Path, bytes: &[u8]) -> Result<()> {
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

fn decrypt_envelope(raw: &[u8], passphrase: &str) -> Result<BackupBundlePlaintext> {
    let env: EncryptedBackupEnvelope =
        serde_json::from_slice(raw).context("Invalid .ospbak envelope JSON")?;
    if env.magic != BACKUP_MAGIC {
        anyhow::bail!("Not a valid OpenSolarPi encrypted backup file");
    }
    if env.version != BACKUP_ENVELOPE_VERSION {
        anyhow::bail!(
            "Unsupported backup envelope version {} (expected version {})",
            env.version,
            BACKUP_ENVELOPE_VERSION
        );
    }

    let salt = base64::engine::general_purpose::STANDARD.decode(&env.salt_b64)?;
    let nonce_vec = base64::engine::general_purpose::STANDARD.decode(&env.nonce_b64)?;
    let nonce_arr: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| anyhow!("Invalid ChaCha20-Poly1305 nonce length (expected 12 bytes)"))?;
    let ciphertext = base64::engine::general_purpose::STANDARD.decode(&env.ciphertext_b64)?;
    let expected_tag = base64::engine::general_purpose::STANDARD.decode(&env.hmac_sha256_b64)?;

    let (enc_key, mac_key) = derive_keys_argon2id(passphrase, &salt)?;
    // Encrypt-then-MAC: verify outer HMAC-SHA256 BEFORE decrypting ciphertext
    verify_envelope_mac(
        &mac_key,
        env.version,
        &salt,
        &nonce_arr,
        &ciphertext,
        &expected_tag,
    )?;

    let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc_key));
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&nonce_arr), ciphertext.as_ref())
        .map_err(|_| anyhow!("Backup AEAD decryption failed — wrong passphrase or corrupted file"))?;
    let bundle: BackupBundlePlaintext =
        serde_json::from_slice(&plaintext).context("Failed decoding decrypted backup payload")?;
    Ok(bundle)
}

/// Creates a 100% offline, authenticated & encrypted disaster-recovery snapshot (`.ospbak`)
/// containing a live `VACUUM INTO` SQLite backup, `AppConfig`, and the Ed25519 `device.key`.
///
/// Uses Argon2id KDF + ChaCha20-Poly1305 AEAD + outer HMAC-SHA256 (Encrypt-then-MAC),
/// requires a >= 12-character passphrase, and writes the `.ospbak` file with `0600` permissions.
pub fn create_encrypted_backup(
    storage: &Storage,
    data_dir: &Path,
    cfg: &AppConfig,
    passphrase: &str,
) -> Result<BackupActionResult> {
    if passphrase.len() < MIN_BACKUP_PASSPHRASE_LEN {
        anyhow::bail!(
            "Backup passphrase must be at least {MIN_BACKUP_PASSPHRASE_LEN} characters long"
        );
    }

    let target_dir = resolve_backup_dir(data_dir, &cfg.offgrid.backup);
    std::fs::create_dir_all(&target_dir)?;

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let tmp_db = target_dir.join(format!(".tmp-{stamp}.db"));
    storage.backup_to_file(&tmp_db)?;
    let db_bytes = std::fs::read(&tmp_db)?;
    let _ = std::fs::remove_file(&tmp_db);

    let mut files_included = vec![
        "opensolarpi.db (VACUUM INTO)".to_string(),
        "app_config.json".to_string(),
    ];
    let key_path = data_dir.join("keys").join("device.key");
    let device_key_b64 = if key_path.exists() {
        files_included.push("keys/device.key".into());
        Some(base64::engine::general_purpose::STANDARD.encode(std::fs::read(&key_path)?))
    } else {
        None
    };

    let bundle = BackupBundlePlaintext {
        version: BACKUP_ENVELOPE_VERSION,
        created_at: now.to_rfc3339(),
        site_id: cfg.site_id.clone(),
        config_json: serde_json::to_string_pretty(cfg)?,
        sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db_bytes),
        device_key_b64,
    };
    let plaintext = serde_json::to_vec(&bundle)?;

    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce);

    let (enc_key, mac_key) = derive_keys_argon2id(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc_key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_ref())
        .map_err(|_| anyhow!("Backup AEAD encryption failed"))?;

    // Encrypt-then-MAC: outer HMAC-SHA256 covers magic, version, salt, nonce, and AEAD ciphertext
    let tag = compute_envelope_mac(
        &mac_key,
        BACKUP_ENVELOPE_VERSION,
        &salt,
        &nonce,
        &ciphertext,
    )?;

    let envelope = EncryptedBackupEnvelope {
        magic: BACKUP_MAGIC.into(),
        version: BACKUP_ENVELOPE_VERSION,
        created_at: now.to_rfc3339(),
        salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
        ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ciphertext),
        hmac_sha256_b64: base64::engine::general_purpose::STANDARD.encode(&tag),
    };

    let out_bytes = serde_json::to_vec_pretty(&envelope)?;
    let out_path = target_dir.join(format!("opensolar-{}-{stamp}.ospbak", cfg.site_id));
    write_file_0600(&out_path, &out_bytes)?;

    // Prune older snapshots beyond `keep_last`
    let inv = list_backups(data_dir, &cfg.offgrid.backup);
    if inv.backups.len() > cfg.offgrid.backup.keep_last.max(1) {
        for old in &inv.backups[cfg.offgrid.backup.keep_last.max(1)..] {
            let _ = std::fs::remove_file(&old.path);
        }
    }

    let mut hasher = Sha256::new();
    hasher.update(&out_bytes);
    let sha256_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    Ok(BackupActionResult {
        ok: true,
        path: out_path.display().to_string(),
        size_bytes: out_bytes.len() as u64,
        sha256_hex,
        files_included,
        message: format!(
            "Created Argon2id + ChaCha20-Poly1305 encrypted backup ({} bytes, mode 0600) at {}",
            out_bytes.len(),
            out_path.display()
        ),
    })
}

/// Verifies integrity (outer HMAC-SHA256 + ChaCha20-Poly1305 AEAD) and decrypts an `.ospbak` snapshot.
pub fn verify_encrypted_backup(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    let raw = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let bundle = decrypt_envelope(&raw, passphrase)?;
    let db_bytes = base64::engine::general_purpose::STANDARD.decode(&bundle.sqlite_db_b64)?;

    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_bytes.len()),
        format!("app_config.json (site={})", bundle.site_id),
    ];
    if bundle.device_key_b64.is_some() {
        files_included.push("keys/device.key".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha256_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    Ok(BackupActionResult {
        ok: true,
        path: path.display().to_string(),
        size_bytes: raw.len() as u64,
        sha256_hex,
        files_included,
        message: format!(
            "Verified HMAC-SHA256 + ChaCha20-Poly1305 & decrypted snapshot from {} ({} SQLite bytes intact).",
            bundle.created_at,
            db_bytes.len()
        ),
    })
}

/// 1-click disaster recovery restore: verifies HMAC-SHA256 + AEAD, validates the SQLite header,
/// and restores `opensolarpi.db`, `restored-config.json`, and `keys/device.key` (all mode `0600`).
pub fn restore_encrypted_backup(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    let raw = std::fs::read(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let bundle = decrypt_envelope(&raw, passphrase)?;
    let db_bytes = base64::engine::general_purpose::STANDARD.decode(&bundle.sqlite_db_b64)?;

    if !db_bytes.starts_with(b"SQLite format 3\0") {
        anyhow::bail!("Decrypted database payload is not a valid SQLite 3 database");
    }

    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_bytes.len()),
        "restored-config.json".into(),
    ];

    if !dry_run {
        std::fs::create_dir_all(restore_target_dir)?;
        let db_out = restore_target_dir.join("opensolarpi.db");
        let tmp_out = restore_target_dir.join(".opensolarpi.db.restoring");
        write_file_0600(&tmp_out, &db_bytes)?;
        std::fs::rename(&tmp_out, &db_out)?;

        write_file_0600(
            &restore_target_dir.join("restored-config.json"),
            bundle.config_json.as_bytes(),
        )?;

        if let Some(key_b64) = &bundle.device_key_b64 {
            let key_bytes = base64::engine::general_purpose::STANDARD.decode(key_b64)?;
            let keys_dir = restore_target_dir.join("keys");
            std::fs::create_dir_all(&keys_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&keys_dir, std::fs::Permissions::from_mode(0o700));
            }
            write_file_0600(&keys_dir.join("device.key"), &key_bytes)?;
            files_included.push("keys/device.key".into());
        }
    } else if bundle.device_key_b64.is_some() {
        files_included.push("keys/device.key".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha256_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let message = if dry_run {
        format!(
            "[DRY-RUN] Verified backup from {} (site `{}`) ready to restore {} SQLite bytes into {}.",
            bundle.created_at,
            bundle.site_id,
            db_bytes.len(),
            restore_target_dir.display()
        )
    } else {
        format!(
            "Restored snapshot from {} (site `{}`) into {} (mode 0600). Restart opensolarpi to activate restored database.",
            bundle.created_at,
            bundle.site_id,
            restore_target_dir.display()
        )
    };

    Ok(BackupActionResult {
        ok: true,
        path: restore_target_dir.display().to_string(),
        size_bytes: raw.len() as u64,
        sha256_hex,
        files_included,
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_offline_backup_roundtrips_and_rejects_wrong_passphrase() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_bak_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let keys_dir = tmp.join("keys");
        std::fs::create_dir_all(&keys_dir).unwrap();
        write_file_0600(&keys_dir.join("device.key"), b"test-ed25519-key-material").unwrap();

        let storage = Storage::open(&tmp.join("test.db")).unwrap();
        let cfg = AppConfig::default();
        storage.save_config(&cfg).unwrap();

        // 4-char passphrase (and 11-char passphrase) MUST be rejected
        assert!(
            create_encrypted_backup(&storage, &tmp, &cfg, "1234").is_err(),
            "4-char passphrase must be rejected"
        );
        assert!(
            create_encrypted_backup(&storage, &tmp, &cfg, "11-char-pw!").is_err(),
            "11-char passphrase must be rejected"
        );

        let created =
            create_encrypted_backup(&storage, &tmp, &cfg, "cabin-secret-passphrase-42").unwrap();
        assert!(created.ok);
        let bak_path = PathBuf::from(&created.path);
        assert!(bak_path.exists());

        // Backup file MUST have 0600 permissions on Unix
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&bak_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "Backup file must be 0600, got {:o}", mode);
        }

        // Valid passphrase verifies cleanly
        let verified = verify_encrypted_backup(&bak_path, "cabin-secret-passphrase-42").unwrap();
        assert!(verified.ok);

        // Wrong passphrase fails verification
        assert!(verify_encrypted_backup(&bak_path, "wrong-passphrase-999").is_err());

        // Restore writes restored device.key with 0600 permissions
        let restore_dir = tmp.join("restored");
        let restored = restore_encrypted_backup(
            &bak_path,
            "cabin-secret-passphrase-42",
            &restore_dir,
            false,
        )
        .unwrap();
        assert!(restored.ok);
        let restored_key = restore_dir.join("keys").join("device.key");
        assert!(restored_key.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let key_mode = std::fs::metadata(&restored_key)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                key_mode, 0o600,
                "Restored device.key must be 0600, got {:o}",
                key_mode
            );
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
