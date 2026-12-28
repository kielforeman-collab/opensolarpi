#[allow(unused_imports)]
use super::*;

// --- TOTP (RFC 6238) helpers, mirroring the Relay's implementation so the
// two sides stay behaviour-identical (6 digits, 30s step, ±1 step skew). ---

pub(super) type HmacSha1 = Hmac<Sha1>;
/// Generate a Base32 RFC 4648 TOTP secret (20 random bytes -> 32 Base32 chars).
pub(crate) fn generate_totp_secret() -> String {
    let mut raw = [0u8; 20];
    rand::rng().fill_bytes(&mut raw);
    base32_encode(&raw)
}
/// Encrypt a secret for storage at rest: AES-256-GCM (CNSA 2.0
/// highest category) under the independent random wrap key, fresh
/// 12-byte nonce per encryption. Stored as
/// `v2.aes-256-gcm.<base64(nonce || ciphertext)>` — version and
/// algorithm explicit in the envelope (crypto agility). Used for the
/// TOTP secret and the GUI-saved Google client secret.
pub(super) fn encrypt_secret_at_rest(wrap_key: &[u8; 32], secret: &str) -> Result<String> {
    use aes_gcm::aead::{Aead, KeyInit};
    let cipher = aes_gcm::Aes256Gcm::new(&aes_gcm::Key::<aes_gcm::Aes256Gcm>::from(*wrap_key));
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(&aes_gcm::Nonce::from(nonce_bytes), secret.as_bytes())
        .map_err(|_| anyhow!("Secret encryption failed"))?;
    let mut blob = nonce_bytes.to_vec();
    blob.extend_from_slice(&ciphertext);
    Ok(format!("v2.{CNSA_SYMMETRIC_ALG}.{}", B64.encode(blob)))
}
pub(super) fn encrypt_totp_secret(wrap_key: &[u8; 32], secret: &str) -> Result<String> {
    encrypt_secret_at_rest(wrap_key, secret)
}
/// Decrypt a v2 `encrypt_secret_at_rest` envelope.
pub(super) fn decrypt_secret_at_rest(wrap_key: &[u8; 32], stored: &str) -> Result<String> {
    let b64 = stored
        .strip_prefix("v2.aes-256-gcm.")
        .ok_or_else(|| anyhow!("Unknown encrypted secret format"))?;
    use aes_gcm::aead::{Aead, KeyInit};
    let blob = B64
        .decode(b64)
        .context("Invalid base64 in encrypted secret")?;
    if blob.len() < 12 + 16 {
        return Err(anyhow!("Encrypted secret too short"));
    }
    let (nonce_bytes, ciphertext) = blob.split_at(12);
    let cipher = aes_gcm::Aes256Gcm::new(&aes_gcm::Key::<aes_gcm::Aes256Gcm>::from(*wrap_key));
    let plaintext = cipher
        .decrypt(
            &aes_gcm::Nonce::try_from(nonce_bytes).expect("12-byte nonce checked above"),
            ciphertext,
        )
        .map_err(|_| anyhow!("Secret decryption failed — wrong wrapping key or corrupted value"))?;
    String::from_utf8(plaintext).context("Decrypted secret is not valid UTF-8")
}
/// Decrypt a stored TOTP secret. v2 envelopes use AES-256-GCM under the
/// independent wrap key; legacy v1 envelopes (XChaCha20-Poly1305 under
/// the Ed25519-derived key) still decrypt so load-time migration can
/// re-wrap them — v1 is never written anymore.
pub(super) fn decrypt_totp_secret(
    wrap_key: &[u8; 32],
    legacy_wrap_key: &[u8; 32],
    stored: &str,
) -> Result<String> {
    if let Some(b64) = stored.strip_prefix("v2.aes-256-gcm.") {
        use aes_gcm::aead::{Aead, KeyInit};
        let blob = B64
            .decode(b64)
            .context("Invalid base64 in encrypted TOTP secret")?;
        if blob.len() < 12 + 16 {
            return Err(anyhow!("Encrypted TOTP secret too short"));
        }
        let (nonce_bytes, ciphertext) = blob.split_at(12);
        let cipher = aes_gcm::Aes256Gcm::new(&aes_gcm::Key::<aes_gcm::Aes256Gcm>::from(*wrap_key));
        let plaintext = cipher
            .decrypt(
                &aes_gcm::Nonce::try_from(nonce_bytes).expect("12-byte nonce checked above"),
                ciphertext,
            )
            .map_err(|_| {
                anyhow!("TOTP secret decryption failed — wrong wrapping key or corrupted value")
            })?;
        return String::from_utf8(plaintext).context("Decrypted TOTP secret is not valid UTF-8");
    }
    let b64 = stored
        .strip_prefix("v1.")
        .ok_or_else(|| anyhow!("Unknown encrypted TOTP secret format"))?;
    let blob = B64
        .decode(b64)
        .context("Invalid base64 in encrypted TOTP secret")?;
    if blob.len() < 24 + 16 {
        return Err(anyhow!("Encrypted TOTP secret too short"));
    }
    let (nonce_bytes, ciphertext) = blob.split_at(24);
    let cipher =
        <XChaCha20Poly1305 as chacha20poly1305::aead::KeyInit>::new(&Key::from(*legacy_wrap_key));
    let plaintext = cipher
        .decrypt(
            &XNonce::try_from(nonce_bytes).expect("24-byte nonce checked above"),
            ciphertext,
        )
        .map_err(|_| {
            anyhow!("TOTP secret decryption failed — wrong wrapping key or corrupted value")
        })?;
    String::from_utf8(plaintext).context("Decrypted TOTP secret is not valid UTF-8")
}
/// Generate one fresh set of recovery codes: 12 random Crockford-alphabet
/// characters each (60 bits of entropy), returned both as the display form
/// (`XXXX-XXXX-XXXX`) and as hash-only records for persistence.
pub(super) fn generate_recovery_code_set() -> (Vec<String>, Vec<RecoveryCodeRecord>) {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut rng = rand::rng();
    let now = Utc::now().timestamp();
    let mut raw_codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    let mut records = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let chars: String = (0..12)
            .map(|_| {
                let idx = (rng.next_u32() as usize) % ALPHABET.len();
                ALPHABET[idx] as char
            })
            .collect();
        let display = format!("{}-{}-{}", &chars[0..4], &chars[4..8], &chars[8..12]);
        records.push(RecoveryCodeRecord {
            id: Uuid::new_v4().to_string(),
            hash: hash_recovery_code(&chars),
            hash_alg: CNSA_HASH_ALG.to_string(),
            suffix: chars[8..12].to_string(),
            created_at: now,
            used_at: None,
        });
        raw_codes.push(display);
    }
    (raw_codes, records)
}
pub(super) fn totp_otpauth_uri(secret_b32: &str) -> String {
    format!("otpauth://totp/OpenSolarPi:admin?secret={secret_b32}&issuer=OpenSolarPi&digits=6&period=30")
}
/// Render the otpauth URI as a self-contained SVG QR code (same rendering as
/// the Pi onboarding QR in `opensolar-core`), for scanning with Google
/// Authenticator or any TOTP app.
pub(super) fn render_totp_qr_svg(uri: &str) -> Result<String> {
    let code = QrCode::new(uri.as_bytes()).context("Failed generating TOTP QR matrix")?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#111315"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}
/// Compute 6-digit RFC 6238 TOTP code for a given 30-second step.
pub(crate) fn totp_code_for_step(secret_b32: &str, step: u64) -> Result<String> {
    let key = base32_decode(secret_b32)?;
    let mut mac = HmacSha1::new_from_slice(&key)?;
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 0x0f) as usize;
    let bin_code = (((hash[offset] & 0x7f) as u32) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | (hash[offset + 3] as u32);
    Ok(format!("{:06}", bin_code % 1_000_000))
}
pub(super) fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
/// Verify a 6-digit TOTP code allowing ±1 time step (30s clock skew tolerance)
/// using constant-time byte comparison across all candidate windows, returning
/// the matched 30-second step for replay protection.
pub(crate) fn verify_totp_step(secret_b32: &str, code: &str) -> Option<u64> {
    let cleaned = code.trim();
    if cleaned.len() != 6 || !cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now_step = (Utc::now().timestamp().max(0) as u64) / 30;
    let mut matched_step: Option<u64> = None;
    for delta in [-1i64, 0, 1] {
        let step = (now_step as i64 + delta).max(0) as u64;
        if let Ok(expected) = totp_code_for_step(secret_b32, step) {
            if constant_time_str_eq(&expected, cleaned) {
                matched_step = Some(step);
            }
        }
    }
    matched_step
}
pub(super) fn base32_encode(data: &[u8]) -> String {
    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for &b in data {
        bits = (bits << 8) | (b as u32);
        bit_count += 8;
        while bit_count >= 5 {
            bit_count -= 5;
            out.push(ALPH[((bits >> bit_count) & 0x1F) as usize] as char);
        }
    }
    if bit_count > 0 {
        out.push(ALPH[((bits << (5 - bit_count)) & 0x1F) as usize] as char);
    }
    out
}
pub(super) fn base32_decode(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut bit_count = 0u8;
    for ch in s.trim().bytes() {
        if ch == b'=' || ch == b' ' || ch == b'-' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            b'A'..=b'Z' => ch.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return Err(anyhow!("Invalid base32 character")),
        };
        bits = (bits << 5) | (val as u32);
        bit_count += 5;
        if bit_count >= 8 {
            bit_count -= 8;
            out.push(((bits >> bit_count) & 0xFF) as u8);
        }
    }
    Ok(out)
}
pub(super) fn constant_time_eq(key: &[u8], a: &[u8], b: &[u8]) -> bool {
    let Ok(mut mac_a) = HmacSha256::new_from_slice(key) else {
        return false;
    };
    mac_a.update(a);
    let digest_a = mac_a.finalize().into_bytes();

    let Ok(mut mac_b) = HmacSha256::new_from_slice(key) else {
        return false;
    };
    mac_b.update(b);
    mac_b.verify_slice(&digest_a).is_ok() && a.len() == b.len()
}
