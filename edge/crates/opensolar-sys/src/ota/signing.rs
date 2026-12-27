#[allow(unused_imports)]
use super::*;

pub fn canonical_manifest_message(m: &OtaReleaseManifest) -> String {
    if m.arch.trim().is_empty() {
        format!(
            "{}\n{}\n{}\n{}",
            m.version.trim(),
            m.channel.trim(),
            m.artifact_url.trim(),
            m.sha256_hex.trim().to_lowercase()
        )
    } else {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            m.version.trim(),
            m.channel.trim(),
            m.artifact_url.trim(),
            m.sha256_hex.trim().to_lowercase(),
            m.arch.trim()
        )
    }
}
/// Sign an OTA manifest using an ML-DSA-87 signing key (used by release CI
/// and tests). The signature is deterministic (FIPS 204, empty context).
pub fn sign_ota_manifest(manifest: &mut OtaReleaseManifest, signing_key: &OtaSigningKey) {
    let msg = canonical_manifest_message(manifest);
    let sig = signing_key.sign(msg.as_bytes());
    manifest.signature_b64 = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());
}
/// Generate a fresh ML-DSA-87 release-signing keypair. Returns the signing
/// key and the hex-encoded public key. The signing key's 32-byte seed
/// (`signing_key.to_seed()`) is the private key material: it must be stored
/// as a CI secret, never committed or logged.
pub fn generate_mldsa87_keypair() -> (OtaSigningKey, String) {
    let sk = OtaSigningKey::generate();
    let pk_hex = mldsa87_public_key_hex(&sk);
    (sk, pk_hex)
}
/// Hex-encoded ML-DSA-87 public key for a signing key (5,184 chars).
pub fn mldsa87_public_key_hex(signing_key: &OtaSigningKey) -> String {
    hex_encode(signing_key.verifying_key().to_bytes().as_slice())
}
/// Rebuild an ML-DSA-87 signing key from its 32-byte seed, given as 64 hex
/// chars. Used by release CI (`oscli ota sign-manifest`), which takes the
/// seed from the `OTA_MLDSA87_SIGNING_KEY` secret.
pub fn mldsa87_signing_key_from_seed_hex(seed_hex: &str) -> Result<OtaSigningKey> {
    let seed_bytes = hex_decode(seed_hex.trim())
        .context("ML-DSA-87 seed must be 64 hex characters (32-byte seed)")?;
    let seed = ml_dsa::Seed::try_from(seed_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 seed must be 32 bytes"))?;
    Ok(OtaSigningKey::from_seed(&seed))
}
/// Detached ML-DSA-87 signature of raw bytes, base64-encoded. Used for the
/// release tarball's `.sig` file (the daemon verifies the signed manifest,
/// not this file — the `.sig` lets anyone verify the tarball itself).
pub fn sign_bytes_detached(signing_key: &OtaSigningKey, bytes: &[u8]) -> String {
    let sig = signing_key.sign(bytes);
    base64::engine::general_purpose::STANDARD.encode(sig.to_bytes())
}
/// Verify a detached ML-DSA-87 signature over raw bytes against the
/// configured release public key (hex or base64).
pub fn verify_bytes_detached(
    public_key_encoded: &str,
    bytes: &[u8],
    signature_b64: &str,
) -> Result<()> {
    let key_bytes = decode_key_bytes(public_key_encoded)?;
    let vk = OtaVerifyingKey::new_from_slice(&key_bytes)
        .map_err(|_| anyhow!("ML-DSA-87 public key must be 2592 bytes"))?;
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .context("Invalid base64 detached signature")?;
    let sig = OtaSignature::try_from(sig_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 signature must be 4627 bytes"))?;
    vk.verify(bytes, &sig)
        .map_err(|_| anyhow!("Detached ML-DSA-87 signature verification failed"))
}
/// Verify an OTA manifest's ML-DSA-87 signature against the configured
/// release public key (5,184-char hex or base64 of the 2,592-byte key).
pub fn verify_ota_manifest_signature(
    manifest: &OtaReleaseManifest,
    public_key_encoded: &str,
) -> Result<()> {
    let key_bytes = decode_key_bytes(public_key_encoded)?;
    let vk = OtaVerifyingKey::new_from_slice(&key_bytes)
        .map_err(|_| anyhow!("ML-DSA-87 public key must be 2592 bytes"))?;

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(manifest.signature_b64.trim())
        .context("Invalid base64 OTA signature")?;
    let sig = OtaSignature::try_from(sig_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 signature must be 4627 bytes"))?;

    let msg = canonical_manifest_message(manifest);
    vk.verify(msg.as_bytes(), &sig)
        .map_err(|_| anyhow!("OTA ML-DSA-87 signature verification failed — refusing update"))
}
/// Decode a configured ML-DSA-87 release public key: 5,184-char hex
/// (canonical, as stored in config) or base64 of the 2,592-byte key.
/// An optional `mldsa87:` prefix is accepted and stripped.
pub(super) fn decode_key_bytes(encoded: &str) -> Result<Vec<u8>> {
    let trimmed = encoded.trim().trim_start_matches("mldsa87:");
    if trimmed.len() == MLDSA87_PUBLIC_KEY_HEX_CHARS
        && trimmed.chars().all(|c| c.is_ascii_hexdigit())
    {
        return hex_decode(trimmed);
    }
    base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .context("Public key must be 5184-char hex or base64")
}
pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
/// Decode a hex string into bytes (odd length or non-hex input errors).
pub fn hex_decode(hex: &str) -> Result<Vec<u8>> {
    let hex = hex.trim();
    if !hex.len().is_multiple_of(2) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("Invalid hex string (must be even-length hex)");
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        out.push(u8::from_str_radix(&hex[i..i + 2], 16)?);
    }
    Ok(out)
}
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}
