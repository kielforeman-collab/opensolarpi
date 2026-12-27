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

#[cfg(test)]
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

#[cfg(test)]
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

// ---- Streaming v3 backup format (Phase 1.2, audit 2.3) ----
//
// Binary layout (all integers little-endian):
//   magic "OSPBAK3\0" | version u32 (=3) | salt[16] | nonce_prefix[8]
//   | created_at (u16 len + utf8) | site_id (u16 len + utf8)
//   | frames: { ct_len u32, ciphertext }*
//   | HMAC-SHA256 trailer[32] over everything before it
// Plaintext stream = framed entries { kind u8, len u64, bytes }*
// terminated by kind 0. Encryption is chunked ChaCha20-Poly1305:
// 64 KiB plaintext chunks, nonce = prefix || chunk_index u32,
// AAD = header || chunk_index || final_flag. Neither create nor
// restore ever holds the DB/envelope in RAM (the old v2 JSON+base64
// path peaked at ~9x DB size). v1/v2 JSON envelopes remain readable.

const BACKUP_V3_MAGIC: &[u8; 8] = b"OSPBAK3\0";
const BACKUP_V3_VERSION: u32 = 3;
const V3_CHUNK_PLAINTEXT: usize = 64 * 1024;
const ENTRY_CONFIG: u8 = 1;
const ENTRY_DB: u8 = 2;
const ENTRY_DEVICE_KEY: u8 = 3;
const ENTRY_END: u8 = 0;

enum SegmentSource {
    Bytes(std::io::Cursor<Vec<u8>>),
    File(std::fs::File),
}

impl std::io::Read for SegmentSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            SegmentSource::Bytes(c) => c.read(buf),
            SegmentSource::File(f) => f.read(buf),
        }
    }
}

/// Plaintext entry stream: header bytes + payload per entry, then
/// the end marker. Reads payloads incrementally (DB from disk).
struct EntryStream {
    segments: std::collections::VecDeque<(std::io::Cursor<Vec<u8>>, SegmentSource)>,
    end_sent: bool,
}

impl EntryStream {
    fn new(entries: Vec<(u8, u64, SegmentSource)>) -> Self {
        let segments = entries
            .into_iter()
            .map(|(kind, len, src)| {
                let mut hdr = Vec::with_capacity(9);
                hdr.push(kind);
                hdr.extend_from_slice(&len.to_le_bytes());
                (std::io::Cursor::new(hdr), src)
            })
            .collect();
        Self {
            segments,
            end_sent: false,
        }
    }
}

impl std::io::Read for EntryStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            match self.segments.front_mut() {
                Some((hdr, src)) => {
                    let n = hdr.read(buf)?;
                    if n > 0 {
                        return Ok(n);
                    }
                    let n = src.read(buf)?;
                    if n > 0 {
                        return Ok(n);
                    }
                    self.segments.pop_front();
                }
                None => {
                    if self.end_sent || buf.is_empty() {
                        return Ok(0);
                    }
                    self.end_sent = true;
                    buf[0] = ENTRY_END;
                    return Ok(1);
                }
            }
        }
    }
}

fn v3_chunk_nonce(prefix: &[u8; 8], index: u32) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(prefix);
    nonce[8..].copy_from_slice(&index.to_le_bytes());
    nonce
}

fn v3_aad(header: &[u8], index: u32, is_final: bool) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + 5);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&index.to_le_bytes());
    aad.push(u8::from(is_final));
    aad
}

/// Stream-encrypt `plaintext` as a v3 backup into `out` (already
/// created 0600 by the caller). Returns (bytes_written, sha256_hex)
/// computed while writing.
fn write_backup_v3(
    out: &mut std::fs::File,
    passphrase: &str,
    created_at: &str,
    site_id: &str,
    plaintext: &mut dyn std::io::Read,
) -> Result<(u64, String)> {
    use chacha20poly1305::aead::Payload;
    let mut salt = [0u8; 16];
    let mut nonce_prefix = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_prefix);
    let (enc_key, mac_key) = derive_keys_argon2id(passphrase, &salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc_key));

    let mut header = Vec::new();
    header.extend_from_slice(BACKUP_V3_MAGIC);
    header.extend_from_slice(&BACKUP_V3_VERSION.to_le_bytes());
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce_prefix);
    for meta in [created_at, site_id] {
        let bytes = meta.as_bytes();
        header.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
        header.extend_from_slice(bytes);
    }

    let mut mac = <HmacSha256 as Mac>::new_from_slice(&mac_key)?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let emit = |out: &mut std::fs::File,
                    mac: &mut HmacSha256,
                    hasher: &mut Sha256,
                    written: &mut u64,
                    bytes: &[u8]|
     -> Result<()> {
        out.write_all(bytes)?;
        mac.update(bytes);
        hasher.update(bytes);
        *written += bytes.len() as u64;
        Ok(())
    };
    emit(out, &mut mac, &mut hasher, &mut written, &header)?;

    // Double-buffered chunking so the final chunk is flagged in AAD.
    let read_chunk = |src: &mut dyn std::io::Read| -> Result<Vec<u8>> {
        let mut buf = vec![0u8; V3_CHUNK_PLAINTEXT];
        let mut filled = 0;
        while filled < buf.len() {
            let n = src.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        buf.truncate(filled);
        Ok(buf)
    };
    let mut current = read_chunk(plaintext)?;
    let mut index: u32 = 0;
    loop {
        let next = read_chunk(plaintext)?;
        let is_final = next.is_empty();
        let nonce = v3_chunk_nonce(&nonce_prefix, index);
        let aad = v3_aad(&header, index, is_final);
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &current,
                    aad: &aad,
                },
            )
            .map_err(|_| anyhow!("Backup AEAD encryption failed"))?;
        emit(
            out,
            &mut mac,
            &mut hasher,
            &mut written,
            &(ct.len() as u32).to_le_bytes(),
        )?;
        emit(out, &mut mac, &mut hasher, &mut written, &ct)?;
        index = index
            .checked_add(1)
            .ok_or_else(|| anyhow!("Backup too large (chunk counter overflow)"))?;
        if is_final {
            break;
        }
        current = next;
    }

    let tag = mac.finalize().into_bytes();
    out.write_all(&tag)?;
    hasher.update(&tag);
    written += tag.len() as u64;
    out.flush()?;
    out.sync_all()?;
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((written, sha256_hex))
}

struct V3Header {
    header_bytes: Vec<u8>,
    salt: [u8; 16],
    nonce_prefix: [u8; 8],
    created_at: String,
    site_id: String,
}

fn read_v3_header(file: &mut std::fs::File) -> Result<V3Header> {
    use std::io::Read as _;
    let mut fixed = [0u8; 8 + 4 + 16 + 8];
    file.read_exact(&mut fixed)
        .context("Truncated v3 backup header")?;
    if &fixed[..8] != BACKUP_V3_MAGIC {
        anyhow::bail!("Not a valid OpenSolarPi encrypted backup file");
    }
    let version = u32::from_le_bytes(fixed[8..12].try_into().unwrap());
    if version != BACKUP_V3_VERSION {
        anyhow::bail!("Unsupported backup version {version} (supported: 1, 2, 3)");
    }
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&fixed[12..28]);
    let mut nonce_prefix = [0u8; 8];
    nonce_prefix.copy_from_slice(&fixed[28..36]);
    let mut header_bytes = fixed.to_vec();
    let mut metas = Vec::new();
    for _ in 0..2 {
        let mut len_buf = [0u8; 2];
        file.read_exact(&mut len_buf)
            .context("Truncated v3 backup header")?;
        let len = u16::from_le_bytes(len_buf) as usize;
        if len > 4096 {
            anyhow::bail!("Invalid v3 backup header metadata length");
        }
        let mut buf = vec![0u8; len];
        file.read_exact(&mut buf)
            .context("Truncated v3 backup header")?;
        header_bytes.extend_from_slice(&len_buf);
        header_bytes.extend_from_slice(&buf);
        metas.push(String::from_utf8_lossy(&buf).to_string());
    }
    Ok(V3Header {
        header_bytes,
        salt,
        nonce_prefix,
        created_at: metas.remove(0),
        site_id: metas.remove(0),
    })
}

/// Decrypt a v3 backup, streaming plaintext into `plain_out` (a 0600
/// staging file). Every chunk is AEAD-verified and the outer HMAC
/// trailer is verified before returning Ok — callers must not commit
/// any restored file until this succeeds. Returns header metadata.
fn decrypt_backup_v3(
    backup_path: &Path,
    passphrase: &str,
    plain_out: &mut std::fs::File,
) -> Result<V3Header> {
    use chacha20poly1305::aead::Payload;
    use std::io::{Read as _, Seek, SeekFrom};
    let mut file = std::fs::File::open(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let file_len = file.metadata()?.len();
    let header = read_v3_header(&mut file)?;
    let header_len = header.header_bytes.len() as u64;
    if file_len < header_len + 4 + 16 + 32 {
        anyhow::bail!("Truncated v3 backup file");
    }
    let frames_end = file_len - 32;
    let (enc_key, mac_key) = derive_keys_argon2id(passphrase, &header.salt)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&enc_key));
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&mac_key)?;
    mac.update(&header.header_bytes);

    let mut offset = header_len;
    let mut index: u32 = 0;
    while offset < frames_end {
        let mut len_buf = [0u8; 4];
        file.read_exact(&mut len_buf)
            .context("Truncated v3 backup frame")?;
        mac.update(&len_buf);
        let ct_len = u32::from_le_bytes(len_buf) as usize;
        if ct_len < 16 || ct_len > V3_CHUNK_PLAINTEXT + 16 {
            anyhow::bail!("Invalid v3 backup chunk length {ct_len} — corrupted file");
        }
        if offset + 4 + ct_len as u64 > frames_end {
            anyhow::bail!("Truncated v3 backup chunk — corrupted file");
        }
        let mut ct = vec![0u8; ct_len];
        file.read_exact(&mut ct)
            .context("Truncated v3 backup chunk")?;
        mac.update(&ct);
        offset += 4 + ct_len as u64;
        let is_final = offset == frames_end;
        let nonce = v3_chunk_nonce(&header.nonce_prefix, index);
        let aad = v3_aad(&header.header_bytes, index, is_final);
        let pt = cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| {
                anyhow!("Backup AEAD decryption failed — wrong passphrase or corrupted file")
            })?;
        plain_out.write_all(&pt)?;
        index = index
            .checked_add(1)
            .ok_or_else(|| anyhow!("Backup chunk counter overflow"))?;
    }
    if index == 0 {
        anyhow::bail!("Empty v3 backup payload — corrupted file");
    }
    let mut tag = [0u8; 32];
    file.seek(SeekFrom::Start(frames_end))?;
    file.read_exact(&mut tag)?;
    mac.verify_slice(&tag).map_err(|_| {
        anyhow!("Backup authentication failed — wrong passphrase or corrupted file")
    })?;
    plain_out.flush()?;
    plain_out.sync_all()?;
    Ok(header)
}

/// Parsed entry locations inside a decrypted v3 plaintext staging file.
struct V3Entries {
    config: Option<(u64, u64)>, // (offset, len)
    db: Option<(u64, u64)>,
    device_key: Option<(u64, u64)>,
}

fn parse_v3_entries(plain: &mut std::fs::File) -> Result<V3Entries> {
    use std::io::{Read as _, Seek, SeekFrom};
    let total = plain.metadata()?.len();
    let mut entries = V3Entries {
        config: None,
        db: None,
        device_key: None,
    };
    let mut offset: u64 = 0;
    loop {
        plain.seek(SeekFrom::Start(offset))?;
        let mut kind = [0u8; 1];
        plain
            .read_exact(&mut kind)
            .context("Truncated backup entry stream")?;
        offset += 1;
        if kind[0] == ENTRY_END {
            break;
        }
        let mut len_buf = [0u8; 8];
        plain
            .read_exact(&mut len_buf)
            .context("Truncated backup entry header")?;
        offset += 8;
        let len = u64::from_le_bytes(len_buf);
        // Per-entry sanity caps: config/key are small; DB bounded by file.
        let cap = match kind[0] {
            ENTRY_CONFIG => 16 * 1024 * 1024,
            ENTRY_DEVICE_KEY => 64 * 1024,
            ENTRY_DB => total,
            other => anyhow::bail!("Unknown backup entry kind {other} — corrupted file"),
        };
        if len > cap || offset + len > total {
            anyhow::bail!("Invalid backup entry length — corrupted file");
        }
        let slot = match kind[0] {
            ENTRY_CONFIG => &mut entries.config,
            ENTRY_DB => &mut entries.db,
            _ => &mut entries.device_key,
        };
        if slot.is_some() {
            anyhow::bail!("Duplicate backup entry — corrupted file");
        }
        *slot = Some((offset, len));
        offset += len;
    }
    if offset != total {
        anyhow::bail!("Trailing bytes in backup entry stream — corrupted file");
    }
    Ok(entries)
}

fn copy_entry_to_file(plain: &mut std::fs::File, entry: (u64, u64), dest: &Path) -> Result<()> {
    use std::io::{Read as _, Seek, SeekFrom};
    plain.seek(SeekFrom::Start(entry.0))?;
    let mut out = create_file_0600(dest)?;
    let mut remaining = entry.1;
    let mut buf = [0u8; 64 * 1024];
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        let n = plain.read(&mut buf[..want])?;
        if n == 0 {
            anyhow::bail!("Truncated backup entry payload");
        }
        out.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    out.flush()?;
    out.sync_all()?;
    Ok(())
}

fn read_entry_bytes(plain: &mut std::fs::File, entry: (u64, u64)) -> Result<Vec<u8>> {
    use std::io::{Read as _, Seek, SeekFrom};
    plain.seek(SeekFrom::Start(entry.0))?;
    let mut buf = vec![0u8; entry.1 as usize];
    plain.read_exact(&mut buf)?;
    Ok(buf)
}

/// Create/truncate `path` mode 0600 and return the open file.
fn create_file_0600(path: &Path) -> Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("Failed creating 0600 file {}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(f)
    }
    #[cfg(not(unix))]
    {
        Ok(std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?)
    }
}

fn sha256_file_hex(path: &Path) -> Result<String> {
    use std::io::Read as _;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn is_v3_backup(path: &Path) -> bool {
    use std::io::Read as _;
    let mut magic = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map(|_| &magic == BACKUP_V3_MAGIC)
        .unwrap_or(false)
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

    // Phase 1.2 (audit 2.3): stream the DB file straight into the
    // chunked-AEAD v3 writer — no whole-DB read, no base64, no
    // whole-envelope buffer (old v2 peaked at ~9x DB size in RAM).
    let mut files_included = vec![
        "opensolarpi.db (VACUUM INTO)".to_string(),
        "app_config.json".to_string(),
    ];
    let config_json = serde_json::to_string_pretty(cfg)?.into_bytes();
    let db_file = std::fs::File::open(&tmp_db)?;
    let db_len = db_file.metadata()?.len();
    let mut entries: Vec<(u8, u64, SegmentSource)> = vec![
        (
            ENTRY_CONFIG,
            config_json.len() as u64,
            SegmentSource::Bytes(std::io::Cursor::new(config_json)),
        ),
        (ENTRY_DB, db_len, SegmentSource::File(db_file)),
    ];
    let key_path = data_dir.join("keys").join("device.key");
    if key_path.exists() {
        if !key_path.is_file() {
            anyhow::bail!("device.key exists but is not a regular file");
        }
        let key_file = std::fs::File::open(&key_path)?;
        let key_len = key_file.metadata()?.len();
        files_included.push("keys/device.key".into());
        entries.push((ENTRY_DEVICE_KEY, key_len, SegmentSource::File(key_file)));
    }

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
    // Write to a temp sibling, fsync, rename — a power cut mid-backup
    // never leaves a truncated .ospbak under the final name.
    let tmp_out = target_dir.join(format!(".tmp-backup-{stamp}-{nonce_suffix:08x}.ospbak"));
    let _tmp_out_guard = TempCleanupGuard::new(tmp_out.clone());
    let (size_bytes, sha256_hex) = {
        let mut out = create_file_0600(&tmp_out)?;
        let mut stream = EntryStream::new(entries);
        write_backup_v3(
            &mut out,
            passphrase,
            &now.to_rfc3339(),
            &cfg.site_id,
            &mut stream,
        )?
    };
    std::fs::rename(&tmp_out, &out_path)?;
    drop(_staging_guard);

    // Prune older snapshots beyond `keep_last`
    let inv = list_backups(data_dir, &cfg.offgrid.backup);
    if inv.backups.len() > cfg.offgrid.backup.keep_last.max(1) {
        for old in &inv.backups[cfg.offgrid.backup.keep_last.max(1)..] {
            let _ = std::fs::remove_file(&old.path);
        }
    }

    Ok(BackupActionResult {
        ok: true,
        path: out_path.display().to_string(),
        size_bytes,
        sha256_hex,
        files_included,
        message: format!(
            "Created Argon2id + ChaCha20-Poly1305 streaming v3 encrypted backup ({size_bytes} bytes, mode 0600) at {}",
            out_path.display()
        ),
    })
}

/// Verify a streaming v3 backup: decrypt chunk-by-chunk into a
/// private staging file, verify AEAD + outer HMAC, parse entries.
fn verify_backup_v3(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let staging = create_private_staging_dir(
        parent,
        &format!(".tmp-staging-verify-{:08x}", rand::random::<u32>()),
    )?;
    let _guard = TempCleanupGuard::new(staging.clone());
    let plain_path = staging.join("plain.bin");
    let mut plain = create_file_0600(&plain_path)?;
    let header = decrypt_backup_v3(path, passphrase, &mut plain)?;
    let entries = parse_v3_entries(&mut plain)?;
    let db_len = entries
        .db
        .map(|(_, len)| len)
        .ok_or_else(|| anyhow!("Backup has no database entry — corrupted file"))?;
    let mut files_included = vec![
        format!("opensolarpi.db ({db_len} bytes)"),
        format!("app_config.json (site={})", header.site_id),
    ];
    if entries.device_key.is_some() {
        files_included.push("keys/device.key".into());
    }
    Ok(BackupActionResult {
        ok: true,
        path: path.display().to_string(),
        size_bytes: std::fs::metadata(path)?.len(),
        sha256_hex: sha256_file_hex(path)?,
        files_included,
        message: format!(
            "Verified v3 streaming (HMAC-SHA256 + chunked ChaCha20-Poly1305) & decrypted snapshot from {} ({db_len} SQLite bytes intact).",
            header.created_at
        ),
    })
}

/// Restore a streaming v3 backup. Plaintext lands in a 0700 staging
/// dir and is fully authenticated (per-chunk AEAD + outer HMAC)
/// before any restored file is renamed into place.
fn restore_backup_v3(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    let parent = backup_path.parent().unwrap_or_else(|| Path::new("."));
    let staging = create_private_staging_dir(
        parent,
        &format!(".tmp-staging-restore-{:08x}", rand::random::<u32>()),
    )?;
    let _guard = TempCleanupGuard::new(staging.clone());
    let plain_path = staging.join("plain.bin");
    let mut plain = create_file_0600(&plain_path)?;
    let header = decrypt_backup_v3(backup_path, passphrase, &mut plain)?;
    let entries = parse_v3_entries(&mut plain)?;
    let db_entry = entries
        .db
        .ok_or_else(|| anyhow!("Backup has no database entry — corrupted file"))?;
    // SQLite header check before committing anything.
    let head = read_entry_bytes(&mut plain, (db_entry.0, db_entry.1.min(16)))?;
    if head != b"SQLite format 3\0" {
        anyhow::bail!("Decrypted database payload is not a valid SQLite 3 database");
    }
    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_entry.1),
        "restored-config.json".into(),
    ];
    if entries.device_key.is_some() {
        files_included.push("keys/device.key".into());
    }
    if !dry_run {
        std::fs::create_dir_all(restore_target_dir)?;
        let db_out = restore_target_dir.join("opensolarpi.db");
        let tmp_out = restore_target_dir.join(".opensolarpi.db.restoring");
        let _tmp_guard = TempCleanupGuard::new(tmp_out.clone());
        copy_entry_to_file(&mut plain, db_entry, &tmp_out)?;
        std::fs::rename(&tmp_out, &db_out)?;
        if let Some(cfg_entry) = entries.config {
            copy_entry_to_file(
                &mut plain,
                cfg_entry,
                &restore_target_dir.join("restored-config.json"),
            )?;
        }
        if let Some(key_entry) = entries.device_key {
            let keys_dir = restore_target_dir.join("keys");
            std::fs::create_dir_all(&keys_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&keys_dir, std::fs::Permissions::from_mode(0o700));
            }
            copy_entry_to_file(&mut plain, key_entry, &keys_dir.join("device.key"))?;
        }
    }
    let message = if dry_run {
        format!(
            "[DRY-RUN] Verified v3 backup from {} (site `{}`) ready to restore {} SQLite bytes into {}.",
            header.created_at,
            header.site_id,
            db_entry.1,
            restore_target_dir.display()
        )
    } else {
        format!(
            "Restored v3 snapshot from {} (site `{}`) into {} (mode 0600). Restart opensolarpi to activate restored database.",
            header.created_at,
            header.site_id,
            restore_target_dir.display()
        )
    };
    Ok(BackupActionResult {
        ok: true,
        path: restore_target_dir.display().to_string(),
        size_bytes: std::fs::metadata(backup_path)?.len(),
        sha256_hex: sha256_file_hex(backup_path)?,
        files_included,
        message,
    })
}

/// Verifies integrity (v2 Argon2id+ChaCha20-Poly1305+HMAC, or legacy v1 HMAC+SHA-256-CTR)
/// and decrypts an `.ospbak` snapshot.
pub fn verify_encrypted_backup(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    if is_v3_backup(path) {
        return verify_backup_v3(path, passphrase);
    }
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
    if is_v3_backup(backup_path) {
        return restore_backup_v3(backup_path, passphrase, restore_target_dir, dry_run);
    }
    let raw = std::fs::read(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let (bundle, env_ver) = decrypt_envelope(&raw, passphrase)?;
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

        // Migrate legacy v1 archive to streaming v3 when passphrase is strong enough
        if env_ver == 1 && passphrase.len() >= MIN_BACKUP_PASSPHRASE_LEN {
            let tmp_v3 = backup_path.with_extension("ospbak.v3tmp");
            let _v3_guard = TempCleanupGuard::new(tmp_v3.clone());
            let migrated = (|| -> Result<()> {
                let config_json = bundle.config_json.clone().into_bytes();
                let mut entries: Vec<(u8, u64, SegmentSource)> = vec![
                    (
                        ENTRY_CONFIG,
                        config_json.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(config_json)),
                    ),
                    (
                        ENTRY_DB,
                        db_bytes.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(db_bytes.clone())),
                    ),
                ];
                if let Some(key_b64) = &bundle.device_key_b64 {
                    let key_bytes = base64::engine::general_purpose::STANDARD.decode(key_b64)?;
                    entries.push((
                        ENTRY_DEVICE_KEY,
                        key_bytes.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(key_bytes)),
                    ));
                }
                let mut out = create_file_0600(&tmp_v3)?;
                let mut stream = EntryStream::new(entries);
                write_backup_v3(
                    &mut out,
                    passphrase,
                    &bundle.created_at,
                    &bundle.site_id,
                    &mut stream,
                )?;
                std::fs::rename(&tmp_v3, backup_path)?;
                Ok(())
            })();
            migrated_to_v2 = migrated.is_ok();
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
        " Legacy v1 archive migrated in-place to streaming v3 (Argon2id + chunked ChaCha20-Poly1305)."
    } else if env_ver == 1 {
        " Legacy v1 archive restored (create a new backup with a 12+ character passphrase to upgrade to v3)."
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
        // Archive should now be migrated to streaming v3
        assert!(is_v3_backup(&v1_path), "v1 archive must migrate to v3");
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

    #[test]
    fn v3_streaming_backup_multi_chunk_corrupt_and_truncated() {
        // Phase 1.2: >64 KiB payload spans multiple AEAD chunks;
        // corruption in any chunk and truncation must fail closed.
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_bak_v3_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 3 MiB deterministic pseudo-DB with a real SQLite header.
        let mut db = Vec::with_capacity(3 * 1024 * 1024);
        db.extend_from_slice(b"SQLite format 3\0");
        let mut x: u32 = 0x1234_5678;
        while db.len() < 3 * 1024 * 1024 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            db.extend_from_slice(&x.to_le_bytes());
        }
        let config = b"{\"site_id\":\"v3-test\"}".to_vec();
        let entries: Vec<(u8, u64, SegmentSource)> = vec![
            (
                ENTRY_CONFIG,
                config.len() as u64,
                SegmentSource::Bytes(std::io::Cursor::new(config)),
            ),
            (
                ENTRY_DB,
                db.len() as u64,
                SegmentSource::Bytes(std::io::Cursor::new(db.clone())),
            ),
        ];
        let bak = tmp.join("big.ospbak");
        {
            let mut out = create_file_0600(&bak).unwrap();
            let mut stream = EntryStream::new(entries);
            let (size, _sha) = write_backup_v3(
                &mut out,
                "v3-streaming-passphrase",
                "2026-12-27T00:00:00Z",
                "v3-test",
                &mut stream,
            )
            .unwrap();
            assert!(size > 3 * 1024 * 1024);
        }
        assert!(is_v3_backup(&bak));
        assert!(verify_encrypted_backup(&bak, "v3-streaming-passphrase").is_ok());
        assert!(verify_encrypted_backup(&bak, "wrong-passphrase-999").is_err());

        let restore_dir = tmp.join("restored");
        restore_encrypted_backup(&bak, "v3-streaming-passphrase", &restore_dir, false).unwrap();
        assert_eq!(
            std::fs::read(restore_dir.join("opensolarpi.db")).unwrap(),
            db,
            "multi-chunk DB must roundtrip byte-for-byte"
        );

        // Corrupt one byte deep in the chunk stream -> AEAD/HMAC fail.
        let mut raw = std::fs::read(&bak).unwrap();
        let mid = raw.len() / 2;
        raw[mid] ^= 0xFF;
        let corrupt = tmp.join("corrupt.ospbak");
        std::fs::write(&corrupt, &raw).unwrap();
        assert!(
            verify_encrypted_backup(&corrupt, "v3-streaming-passphrase").is_err(),
            "corrupted chunk must fail verification"
        );
        assert!(
            restore_encrypted_backup(
                &corrupt,
                "v3-streaming-passphrase",
                &tmp.join("restored_corrupt"),
                false
            )
            .is_err(),
            "corrupted chunk must fail restore"
        );
        assert!(
            !tmp.join("restored_corrupt").join("opensolarpi.db").exists(),
            "failed restore must not commit a database"
        );

        // Truncated file -> fail closed.
        let truncated = tmp.join("truncated.ospbak");
        std::fs::write(&truncated, &raw[..raw.len() - 1000]).unwrap();
        assert!(verify_encrypted_backup(&truncated, "v3-streaming-passphrase").is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn restores_legacy_v2_json_envelope() {
        // v2 (JSON + base64) backups created before Phase 1.2 must
        // still verify/restore; new backups are streaming v3.
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_bak_v2_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let cfg = AppConfig::default();
        let mut db = b"SQLite format 3\0".to_vec();
        db.extend_from_slice(&[7u8; 4096]);
        let bundle = BackupBundlePlaintext {
            version: 2,
            created_at: Utc::now().to_rfc3339(),
            site_id: cfg.site_id.clone(),
            config_json: serde_json::to_string_pretty(&cfg).unwrap(),
            sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db),
            device_key_b64: None,
        };
        let bytes = encrypt_bundle_v2(&bundle, "v2-compat-passphrase").unwrap();
        let path = tmp.join("legacy-v2.ospbak");
        std::fs::write(&path, &bytes).unwrap();
        assert!(!is_v3_backup(&path));
        assert!(verify_encrypted_backup(&path, "v2-compat-passphrase").is_ok());
        let restore_dir = tmp.join("restored");
        restore_encrypted_backup(&path, "v2-compat-passphrase", &restore_dir, false).unwrap();
        assert_eq!(
            std::fs::read(restore_dir.join("opensolarpi.db")).unwrap(),
            db
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
