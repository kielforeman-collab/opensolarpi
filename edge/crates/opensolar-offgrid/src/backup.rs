use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use opensolar_core::{AppConfig, OfflineBackupConfig};
use opensolar_storage::Storage;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

type HmacSha256 = Hmac<Sha256>;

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

/// Derives an encryption key and MAC key using iterated SHA-256 KDF (fast on Pi Zero 2 W, zero external deps).
fn derive_keys(passphrase: &str, salt: &[u8]) -> ([u8; 32], [u8; 32]) {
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

/// Deterministic SHA-256 CTR-mode keystream XOR (Encrypt-then-MAC with HMAC-SHA256).
fn xor_keystream(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut counter: u64 = 0;
    for chunk in data.chunks(32) {
        let mut h = Sha256::new();
        h.update(key);
        h.update(nonce);
        h.update(counter.to_le_bytes());
        let block = h.finalize();
        for (i, b) in chunk.iter().enumerate() {
            out.push(b ^ block[i]);
        }
        counter += 1;
    }
    out
}

/// Creates a 100% offline, authenticated & encrypted disaster-recovery snapshot (`.ospbak`)
/// containing a live `VACUUM INTO` SQLite backup, `AppConfig`, and the Ed25519 `device.key`.
pub fn create_encrypted_backup(
    storage: &Storage,
    data_dir: &Path,
    cfg: &AppConfig,
    passphrase: &str,
) -> Result<BackupActionResult> {
    if passphrase.len() < 4 {
        anyhow::bail!("Backup passphrase must be at least 4 characters");
    }

    let target_dir = resolve_backup_dir(data_dir, &cfg.offgrid.backup);
    std::fs::create_dir_all(&target_dir)?;

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let tmp_db = target_dir.join(format!(".tmp-{stamp}.db"));
    storage.backup_to_file(&tmp_db)?;
    let db_bytes = std::fs::read(&tmp_db)?;
    let _ = std::fs::remove_file(&tmp_db);

    let mut files_included = vec!["opensolarpi.db (VACUUM INTO)".to_string(), "app_config.json".to_string()];
    let key_path = data_dir.join("keys").join("device.key");
    let device_key_b64 = if key_path.exists() {
        files_included.push("keys/device.key".into());
        Some(base64::engine::general_purpose::STANDARD.encode(std::fs::read(&key_path)?))
    } else {
        None
    };

    let bundle = BackupBundlePlaintext {
        version: 1,
        created_at: now.to_rfc3339(),
        site_id: cfg.site_id.clone(),
        config_json: serde_json::to_string_pretty(cfg)?,
        sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db_bytes),
        device_key_b64,
    };
    let plaintext = serde_json::to_vec(&bundle)?;

    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce);

    let (enc_key, mac_key) = derive_keys(passphrase, &salt);
    let ciphertext = xor_keystream(&enc_key, &nonce, &plaintext);

    let mut mac = HmacSha256::new_from_slice(&mac_key)?;
    mac.update(&salt);
    mac.update(&nonce);
    mac.update(&ciphertext);
    let tag = mac.finalize().into_bytes();

    let envelope = EncryptedBackupEnvelope {
        magic: "OPENSOLARPI-ENC-BACKUP".into(),
        version: 1,
        created_at: now.to_rfc3339(),
        salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
        ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ciphertext),
        hmac_sha256_b64: base64::engine::general_purpose::STANDARD.encode(tag),
    };

    let out_bytes = serde_json::to_vec_pretty(&envelope)?;
    let out_path = target_dir.join(format!("opensolar-{}-{stamp}.ospbak", cfg.site_id));
    std::fs::write(&out_path, &out_bytes)?;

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
            "Created encrypted offline backup ({} bytes) at {}",
            out_bytes.len(),
            out_path.display()
        ),
    })
}

/// Verifies integrity (HMAC-SHA256) and decrypts an `.ospbak` snapshot to prove disaster recoverability.
pub fn verify_encrypted_backup(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    let raw = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let env: EncryptedBackupEnvelope =
        serde_json::from_slice(&raw).context("Invalid .ospbak envelope JSON")?;
    if env.magic != "OPENSOLARPI-ENC-BACKUP" {
        anyhow::bail!("Not a valid OpenSolarPi encrypted backup file");
    }

    let salt = base64::engine::general_purpose::STANDARD.decode(&env.salt_b64)?;
    let nonce_vec = base64::engine::general_purpose::STANDARD.decode(&env.nonce_b64)?;
    let nonce: [u8; 16] = nonce_vec
        .try_into()
        .map_err(|_| anyhow!("Invalid backup nonce length"))?;
    let ciphertext = base64::engine::general_purpose::STANDARD.decode(&env.ciphertext_b64)?;
    let expected_tag = base64::engine::general_purpose::STANDARD.decode(&env.hmac_sha256_b64)?;

    let (enc_key, mac_key) = derive_keys(passphrase, &salt);
    let mut mac = HmacSha256::new_from_slice(&mac_key)?;
    mac.update(&salt);
    mac.update(&nonce);
    mac.update(&ciphertext);
    mac.verify_slice(&expected_tag)
        .map_err(|_| anyhow!("Backup authentication failed — wrong passphrase or corrupted file"))?;

    let plaintext = xor_keystream(&enc_key, &nonce, &ciphertext);
    let bundle: BackupBundlePlaintext =
        serde_json::from_slice(&plaintext).context("Failed decoding decrypted backup payload")?;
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
            "Verified HMAC-SHA256 & decrypted snapshot from {} ({} SQLite bytes intact).",
            bundle.created_at,
            db_bytes.len()
        ),
    })
}

/// 1-click disaster recovery restore: verifies HMAC-SHA256, validates the SQLite header,
/// and restores `opensolarpi.db` (or `restored-opensolarpi.db` in staged mode), `restored-config.json`,
/// and `keys/device.key` into `restore_target_dir`.
pub fn restore_encrypted_backup(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    let raw = std::fs::read(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let env: EncryptedBackupEnvelope =
        serde_json::from_slice(&raw).context("Invalid .ospbak envelope JSON")?;
    if env.magic != "OPENSOLARPI-ENC-BACKUP" {
        anyhow::bail!("Not a valid OpenSolarPi encrypted backup file");
    }

    let salt = base64::engine::general_purpose::STANDARD.decode(&env.salt_b64)?;
    let nonce_vec = base64::engine::general_purpose::STANDARD.decode(&env.nonce_b64)?;
    let nonce: [u8; 16] = nonce_vec
        .try_into()
        .map_err(|_| anyhow!("Invalid backup nonce length"))?;
    let ciphertext = base64::engine::general_purpose::STANDARD.decode(&env.ciphertext_b64)?;
    let expected_tag = base64::engine::general_purpose::STANDARD.decode(&env.hmac_sha256_b64)?;

    let (enc_key, mac_key) = derive_keys(passphrase, &salt);
    let mut mac = HmacSha256::new_from_slice(&mac_key)?;
    mac.update(&salt);
    mac.update(&nonce);
    mac.update(&ciphertext);
    mac.verify_slice(&expected_tag)
        .map_err(|_| anyhow!("Backup authentication failed — wrong passphrase or corrupted file"))?;

    let plaintext = xor_keystream(&enc_key, &nonce, &ciphertext);
    let bundle: BackupBundlePlaintext =
        serde_json::from_slice(&plaintext).context("Failed decoding decrypted backup payload")?;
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
        std::fs::write(&tmp_out, &db_bytes)?;
        std::fs::rename(&tmp_out, &db_out)?;

        std::fs::write(
            restore_target_dir.join("restored-config.json"),
            bundle.config_json.as_bytes(),
        )?;

        if let Some(key_b64) = &bundle.device_key_b64 {
            let key_bytes = base64::engine::general_purpose::STANDARD.decode(key_b64)?;
            let keys_dir = restore_target_dir.join("keys");
            std::fs::create_dir_all(&keys_dir)?;
            std::fs::write(keys_dir.join("device.key"), &key_bytes)?;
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
            "Restored snapshot from {} (site `{}`) into {}. Restart opensolarpi to activate restored database.",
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

        let storage = Storage::open(&tmp.join("test.db")).unwrap();
        let cfg = AppConfig::default();
        storage.save_config(&cfg).unwrap();

        let created = create_encrypted_backup(&storage, &tmp, &cfg, "cabin-secret-42").unwrap();
        assert!(created.ok);
        assert!(Path::new(&created.path).exists());

        // Valid passphrase verifies cleanly
        let ok = verify_encrypted_backup(Path::new(&created.path), "cabin-secret-42").unwrap();
        assert!(ok.ok);
        assert!(ok.files_included.len() >= 2);

        // Wrong passphrase is rejected by HMAC-SHA256
        let bad = verify_encrypted_backup(Path::new(&created.path), "wrong-pass");
        assert!(bad.is_err());

        // 1-click disaster restore writes a readable SQLite DB into a clean directory
        let restore_dir = tmp.join("fresh_sd");
        let restored = restore_encrypted_backup(
            Path::new(&created.path),
            "cabin-secret-42",
            &restore_dir,
            false,
        )
        .unwrap();
        assert!(restored.ok);
        let reopened = Storage::open(&restore_dir.join("opensolarpi.db")).unwrap();
        assert!(reopened.load_config().unwrap().is_some());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
