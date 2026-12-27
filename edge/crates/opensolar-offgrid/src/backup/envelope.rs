#[allow(unused_imports)]
use super::*;

#[cfg(test)]
pub(super) fn encrypt_bundle_v2(
    bundle: &BackupBundlePlaintext,
    passphrase: &str,
) -> Result<Vec<u8>> {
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
pub(super) fn decrypt_envelope(
    raw: &[u8],
    passphrase: &str,
) -> Result<(BackupBundlePlaintext, u32)> {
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

pub(super) const BACKUP_V3_MAGIC: &[u8; 8] = b"OSPBAK3\0";
