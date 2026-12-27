#[allow(unused_imports)]
use super::*;

pub(super) struct V3Header {
    pub(super) header_bytes: Vec<u8>,
    pub(super) salt: [u8; 16],
    pub(super) nonce_prefix: [u8; 8],
    pub(super) created_at: String,
    pub(super) site_id: String,
}
pub(super) fn read_v3_header(file: &mut std::fs::File) -> Result<V3Header> {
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
pub(super) fn decrypt_backup_v3(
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
        if !(16..=V3_CHUNK_PLAINTEXT + 16).contains(&ct_len) {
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
pub(super) struct V3Entries {
    pub(super) config: Option<(u64, u64)>, // (offset, len)
    pub(super) db: Option<(u64, u64)>,
    pub(super) device_key: Option<(u64, u64)>,
}
pub(super) fn parse_v3_entries(plain: &mut std::fs::File) -> Result<V3Entries> {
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
pub(super) fn copy_entry_to_file(
    plain: &mut std::fs::File,
    entry: (u64, u64),
    dest: &Path,
) -> Result<()> {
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
pub(super) fn read_entry_bytes(plain: &mut std::fs::File, entry: (u64, u64)) -> Result<Vec<u8>> {
    use std::io::{Read as _, Seek, SeekFrom};
    plain.seek(SeekFrom::Start(entry.0))?;
    let mut buf = vec![0u8; entry.1 as usize];
    plain.read_exact(&mut buf)?;
    Ok(buf)
}
/// Create/truncate `path` mode 0600 and return the open file.
pub(super) fn create_file_0600(path: &Path) -> Result<std::fs::File> {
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
pub(super) fn sha256_file_hex(path: &Path) -> Result<String> {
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
pub(super) fn is_v3_backup(path: &Path) -> bool {
    use std::io::Read as _;
    let mut magic = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .map(|_| &magic == BACKUP_V3_MAGIC)
        .unwrap_or(false)
}
