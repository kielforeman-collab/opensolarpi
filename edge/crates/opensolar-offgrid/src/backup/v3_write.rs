#[allow(unused_imports)]
use super::*;

pub(super) const BACKUP_V3_VERSION: u32 = 3;
pub(super) const V3_CHUNK_PLAINTEXT: usize = 64 * 1024;
pub(super) const ENTRY_CONFIG: u8 = 1;
pub(super) const ENTRY_DB: u8 = 2;
pub(super) const ENTRY_DEVICE_KEY: u8 = 3;
pub(super) const ENTRY_END: u8 = 0;
pub(super) enum SegmentSource {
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
pub(super) struct EntryStream {
    pub(super) segments: std::collections::VecDeque<(std::io::Cursor<Vec<u8>>, SegmentSource)>,
    pub(super) end_sent: bool,
}
impl EntryStream {
    pub(super) fn new(entries: Vec<(u8, u64, SegmentSource)>) -> Self {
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
pub(super) fn v3_chunk_nonce(prefix: &[u8; 8], index: u32) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(prefix);
    nonce[8..].copy_from_slice(&index.to_le_bytes());
    nonce
}
pub(super) fn v3_aad(header: &[u8], index: u32, is_final: bool) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + 5);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&index.to_le_bytes());
    aad.push(u8::from(is_final));
    aad
}
/// Stream-encrypt `plaintext` as a v3 backup into `out` (already
/// created 0600 by the caller). Returns (bytes_written, sha256_hex)
/// computed while writing.
pub(super) fn write_backup_v3(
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
