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

/// Legacy v1 KDF (iterated SHA-256, 8192 rounds) — read-only compatibility for restoring
/// pre-hardening `.ospbak` archives. Never used to create new backups.
fn derive_keys_v1_legacy(passphrase: &str, salt: &[u8]) -> ([u8; 32], [u8; 32]) {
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
fn xor_keystream_v1_legacy(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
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
struct TempCleanupGuard {
    path: PathBuf,
}

impl TempCleanupGuard {
    fn new(path: PathBuf) -> Self {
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
fn create_private_staging_dir(parent: &Path, name: &str) -> Result<PathBuf> {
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

fn encrypt_bundle_v2(bundle: &BackupBundlePlaintext, passphrase: &str) -> Result<Vec<u8>> {
    let plaintext = serde_json::to_vec(bundle)?;
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce);

    let (enc_key, mac_key) = derive_keys_argon2id(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc_key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), plaintext.as_ref())
        .map_err(|_| anyhow!("Backup AEAD encryption failed"))?;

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
        created_at: bundle.created_at.clone(),
        salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
        ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ciphertext),
        hmac_sha256_b64: base64::engine::general_purpose::STANDARD.encode(&tag),
    };
    Ok(serde_json::to_vec_pretty(&envelope)?)
}

fn decrypt_envelope(raw: &[u8], passphrase: &str) -> Result<(BackupBundlePlaintext, u32)> {
    let env: EncryptedBackupEnvelope =
        serde_json::from_slice(raw).context("Invalid .ospbak envelope JSON")?;
    if env.magic != BACKUP_MAGIC {
        anyhow::bail!("Not a valid OpenSolarPi encrypted backup file");
    }

    let salt = base64::engine::general_purpose::STANDARD.decode(&env.salt_b64)?;
    let nonce_vec = base64::engine::general_purpose::STANDARD.decode(&env.nonce_b64)?;
    let ciphertext = base64::engine::general_purpose::STANDARD.decode(&env.ciphertext_b64)?;
    let expected_tag = base64::engine::general_purpose::STANDARD.decode(&env.hmac_sha256_b64)?;

    match env.version {
        2 => {
            let nonce_arr: [u8; 12] = nonce_vec.try_into().map_err(|_| {
                anyhow!("Invalid ChaCha20-Poly1305 nonce length (expected 12 bytes)")
            })?;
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
                .map_err(|_| {
                    anyhow!("Backup AEAD decryption failed — wrong passphrase or corrupted file")
                })?;
            let bundle: BackupBundlePlaintext = serde_json::from_slice(&plaintext)
                .context("Failed decoding decrypted backup payload")?;
            Ok((bundle, 2))
        }
        1 => {
            // Legacy v1 compatibility path (iterated SHA-256 KDF + HMAC-SHA256 + SHA-256-CTR)
            let nonce_arr: [u8; 16] = nonce_vec
                .try_into()
                .map_err(|_| anyhow!("Invalid legacy v1 backup nonce length (expected 16 bytes)"))?;
            let (enc_key, mac_key) = derive_keys_v1_legacy(passphrase, &salt);
            let mut mac = <HmacSha256 as Mac>::new_from_slice(&mac_key)?;
            mac.update(&salt);
            mac.update(&nonce_arr);
            mac.update(&ciphertext);
            mac.verify_slice(&expected_tag).map_err(|_| {
                anyhow!("Backup authentication failed — wrong passphrase or corrupted file")
            })?;
            let plaintext = xor_keystream_v1_legacy(&enc_key, &nonce_arr, &ciphertext);
            let bundle: BackupBundlePlaintext = serde_json::from_slice(&plaintext)
                .context("Failed decoding decrypted legacy v1 backup payload")?;
            Ok((bundle, 1))
        }
        other => anyhow::bail!(
            "Unsupported backup envelope version {other} (supported versions: 1, {BACKUP_ENVELOPE_VERSION})"
        ),
    }
}

/// Creates a 100% offline, authenticated & encrypted disaster-recovery snapshot (`.ospbak`)
/// containing a live `VACUUM INTO` SQLite backup, `AppConfig`, and the Ed25519 `device.key`.
///
/// Uses Argon2id KDF + ChaCha20-Poly1305 AEAD + outer HMAC-SHA256 (Encrypt-then-MAC),
/// requires a >= 12-character passphrase, stages the plaintext SQLite snapshot inside a private
/// `0700` directory with `0600` file permissions guarded by an RAII cleanup guard, and writes
/// the final `.ospbak` file with `0600` permissions.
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
    let _ = cleanup_stale_backup_temps(data_dir, &cfg.offgrid.backup);

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let nonce_suffix: u32 = rand::random();
    let staging_dir = create_private_staging_dir(
        &target_dir,
        &format!(".tmp-staging-{stamp}-{nonce_suffix:08x}"),
    )?;
    let _staging_guard = TempCleanupGuard::new(staging_dir.clone());
    let tmp_db = staging_dir.join(format!(".tmp-{stamp}.db"));
    storage.backup_to_file(&tmp_db)?;
    let db_bytes = std::fs::read(&tmp_db)?;
    drop(_staging_guard);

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

    let out_bytes = encrypt_bundle_v2(&bundle, passphrase)?;
    let out_path = target_dir.join(format!(
        "opensolar-{}-{stamp}.ospbak",
        cfg.site_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            })
            .collect::<String>()
    ));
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
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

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

/// Verifies integrity (v2 Argon2id+ChaCha20-Poly1305+HMAC, or legacy v1 HMAC+SHA-256-CTR)
/// and decrypts an `.ospbak` snapshot.
pub fn verify_encrypted_backup(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    let raw = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let (bundle, env_ver) = decrypt_envelope(&raw, passphrase)?;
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
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let scheme = if env_ver == 1 {
        "legacy v1 (HMAC-SHA256 + SHA-256-CTR — re-encrypt on restore recommended)"
    } else {
        "v2 (HMAC-SHA256 + ChaCha20-Poly1305)"
    };
    Ok(BackupActionResult {
        ok: true,
        path: path.display().to_string(),
        size_bytes: raw.len() as u64,
        sha256_hex,
        files_included,
        message: format!(
            "Verified {scheme} & decrypted snapshot from {} ({} SQLite bytes intact).",
            bundle.created_at,
            db_bytes.len()
        ),
    })
}

/// 1-click disaster recovery restore: verifies MAC/AEAD (v2 or legacy v1 fallback), validates
/// the SQLite header, and restores `opensolarpi.db`, `restored-config.json`, and `keys/device.key`
/// (all mode `0600`). When restoring a legacy v1 backup with a >= 12-char passphrase, atomically
/// re-encrypts the archive in-place to v2 (Argon2id + ChaCha20-Poly1305, mode `0600`).
pub fn restore_encrypted_backup(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    let raw = std::fs::read(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let (mut bundle, env_ver) = decrypt_envelope(&raw, passphrase)?;
    let db_bytes = base64::engine::general_purpose::STANDARD.decode(&bundle.sqlite_db_b64)?;

    if !db_bytes.starts_with(b"SQLite format 3\0") {
        anyhow::bail!("Decrypted database payload is not a valid SQLite 3 database");
    }

    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_bytes.len()),
        "restored-config.json".into(),
    ];

    let mut migrated_to_v2 = false;
    if !dry_run {
        std::fs::create_dir_all(restore_target_dir)?;
        let db_out = restore_target_dir.join("opensolarpi.db");
        let tmp_out = restore_target_dir.join(".opensolarpi.db.restoring");
        let _tmp_guard = TempCleanupGuard::new(tmp_out.clone());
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

        // Migrate legacy v1 archive to v2 (Argon2id + ChaCha20-Poly1305) when passphrase is strong enough
        if env_ver == 1 && passphrase.len() >= MIN_BACKUP_PASSPHRASE_LEN {
            bundle.version = BACKUP_ENVELOPE_VERSION;
            if let Ok(v2_bytes) = encrypt_bundle_v2(&bundle, passphrase) {
                let tmp_v2 = backup_path.with_extension("ospbak.v2tmp");
                let _v2_guard = TempCleanupGuard::new(tmp_v2.clone());
                if write_file_0600(&tmp_v2, &v2_bytes).is_ok()
                    && std::fs::rename(&tmp_v2, backup_path).is_ok()
                {
                    migrated_to_v2 = true;
                }
            }
        }
    } else if bundle.device_key_b64.is_some() {
        files_included.push("keys/device.key".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let migration_note = if migrated_to_v2 {
        " Legacy v1 archive migrated in-place to v2 (Argon2id + ChaCha20-Poly1305)."
    } else if env_ver == 1 {
        " Legacy v1 archive restored (create a new backup with a 12+ character passphrase to upgrade to v2)."
    } else {
        ""
    };

    let message = if dry_run {
        format!(
            "[DRY-RUN] Verified v{env_ver} backup from {} (site `{}`) ready to restore {} SQLite bytes into {}.",
            bundle.created_at,
            bundle.site_id,
            db_bytes.len(),
            restore_target_dir.display()
        )
    } else {
        format!(
            "Restored v{env_ver} snapshot from {} (site `{}`) into {} (mode 0600).{migration_note} Restart opensolarpi to activate restored database.",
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
        let restored =
            restore_encrypted_backup(&bak_path, "cabin-secret-passphrase-42", &restore_dir, false)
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

    #[test]
    fn device_download_passphrase_is_stable_and_restores_with_blank() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_bak_dl_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Stable per device: same data_dir derives the same passphrase.
        let p1 = device_download_passphrase(&tmp).unwrap();
        let p2 = device_download_passphrase(&tmp).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(p1.len(), 64, "hex of a 32-byte wrapping key");
        assert!(
            p1.len() >= 12,
            "download passphrase must clear the 12-char minimum"
        );
        // Blank resolves to the device key; anything else passes through.
        assert_eq!(resolve_backup_passphrase("", &tmp).unwrap(), p1);
        assert_eq!(
            resolve_backup_passphrase("  ", &tmp).unwrap(),
            p1,
            "whitespace-only also means the device key"
        );
        assert_eq!(
            resolve_backup_passphrase("my-own-passphrase", &tmp).unwrap(),
            "my-own-passphrase"
        );

        // A backup created with the device key verifies + restores with a blank passphrase.
        let storage = Storage::open(&tmp.join("test.db")).unwrap();
        let cfg = AppConfig::default();
        storage.save_config(&cfg).unwrap();
        let created = create_encrypted_backup(&storage, &tmp, &cfg, &p1).unwrap();
        let bak_path = PathBuf::from(&created.path);
        let blank = resolve_backup_passphrase("", &tmp).unwrap();
        assert!(verify_encrypted_backup(&bak_path, &blank).is_ok());
        assert!(restore_encrypted_backup(&bak_path, &blank, &tmp.join("restored"), true).is_ok());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn restores_legacy_v1_backup_and_enforces_0600_temp_cleanup() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_bak_v1_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let storage = Storage::open(&tmp.join("test.db")).unwrap();
        let cfg = AppConfig::default();
        storage.save_config(&cfg).unwrap();

        // 1. Verify Storage::backup_to_file produces a 0600 temp DB inside a 0700 staging dir
        let staging = create_private_staging_dir(&tmp, ".tmp-staging-permcheck").unwrap();
        let temp_db = staging.join(".tmp-permcheck.db");
        storage.backup_to_file(&temp_db).unwrap();
        let db_bytes = std::fs::read(&temp_db).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(&staging).unwrap().permissions().mode() & 0o777;
            let file_mode = std::fs::metadata(&temp_db).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700, "Temp staging dir must be 0700");
            assert_eq!(file_mode, 0o600, "Temp plaintext DB must be 0600");
        }
        drop(TempCleanupGuard::new(staging.clone()));
        assert!(
            !staging.exists(),
            "TempCleanupGuard must remove staging dir on drop"
        );

        // 2. Synthesize an authentic legacy v1 `.ospbak` envelope (iterated SHA-256 + SHA-256-CTR + HMAC)
        let bundle = BackupBundlePlaintext {
            version: 1,
            created_at: Utc::now().to_rfc3339(),
            site_id: cfg.site_id.clone(),
            config_json: serde_json::to_string_pretty(&cfg).unwrap(),
            sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db_bytes),
            device_key_b64: Some(
                base64::engine::general_purpose::STANDARD.encode(b"legacy-v1-device-key"),
            ),
        };
        let pt = serde_json::to_vec(&bundle).unwrap();
        let salt = [0x42u8; 16];
        let nonce = [0x11u8; 16];
        let legacy_pass = "legacy-v1-strong-passphrase";
        let (enc_k, mac_k) = derive_keys_v1_legacy(legacy_pass, &salt);
        let ct = xor_keystream_v1_legacy(&enc_k, &nonce, &pt);
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&mac_k).unwrap();
        mac.update(&salt);
        mac.update(&nonce);
        mac.update(&ct);
        let tag = mac.finalize().into_bytes();

        let v1_env = EncryptedBackupEnvelope {
            magic: BACKUP_MAGIC.into(),
            version: 1,
            created_at: bundle.created_at.clone(),
            salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
            nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
            ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ct),
            hmac_sha256_b64: base64::engine::general_purpose::STANDARD.encode(tag),
        };
        let v1_path = tmp.join("legacy-v1.ospbak");
        std::fs::write(&v1_path, serde_json::to_vec_pretty(&v1_env).unwrap()).unwrap();

        // Wrong passphrase still fails v1 verification
        assert!(verify_encrypted_backup(&v1_path, "wrong-passphrase").is_err());

        // Verify + restore of legacy v1 archive succeeds and migrates archive in-place to v2
        let ver = verify_encrypted_backup(&v1_path, legacy_pass).unwrap();
        assert!(ver.ok);
        assert!(ver.message.contains("legacy v1"));

        let restore_dir = tmp.join("restored_v1");
        let res = restore_encrypted_backup(&v1_path, legacy_pass, &restore_dir, false).unwrap();
        assert!(res.ok);
        assert!(restore_dir.join("opensolarpi.db").exists());
        assert_eq!(
            std::fs::read(restore_dir.join("keys").join("device.key")).unwrap(),
            b"legacy-v1-device-key"
        );
        // Archive should now be migrated to v2 (Argon2id + ChaCha20-Poly1305)
        let migrated_env: EncryptedBackupEnvelope =
            serde_json::from_slice(&std::fs::read(&v1_path).unwrap()).unwrap();
        assert_eq!(migrated_env.version, 2);
        assert!(verify_encrypted_backup(&v1_path, legacy_pass).is_ok());

        // 3. Failed backup (e.g., unreadable/missing device.key via directory at keys/device.key) leaves zero temp DBs
        let fail_dir = tmp.join("fail_data");
        std::fs::create_dir_all(fail_dir.join("keys").join("device.key")).unwrap(); // dir instead of file -> read error after VACUUM INTO
        assert!(
            create_encrypted_backup(&storage, &fail_dir, &cfg, "valid-passphrase-1234").is_err()
        );
        let backup_dir = resolve_backup_dir(&fail_dir, &cfg.offgrid.backup);
        let leftovers: Vec<_> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with(".tmp-")
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "Failed backup must leave zero .tmp-* files/dirs behind, found {:?}",
            leftovers
        );

        // 4. Startup stale temp cleanup removes simulated crash leftovers
        std::fs::write(backup_dir.join(".tmp-crash-leftover.db"), b"plaintext").unwrap();
        assert_eq!(
            cleanup_stale_backup_temps(&fail_dir, &cfg.offgrid.backup),
            1
        );
        assert!(!backup_dir.join(".tmp-crash-leftover.db").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
