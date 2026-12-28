use crate::OnboardingPayload;
use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hmac::{Hmac, KeyInit, Mac};
use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};
use rand::RngExt;
use sha2::Sha256;
use std::path::Path;

/// Persistent Ed25519 device identity stored under `<data_dir>/keys/device.key`.
#[derive(Clone)]
pub struct DeviceIdentity {
    signing_key: SigningKey,
    pub public_key_str: String,
}

impl DeviceIdentity {
    /// Load existing Ed25519 private key from disk, or generate and persist a new one on first boot.
    pub fn load_or_generate(key_path: &Path) -> Result<Self> {
        if key_path.exists() {
            let raw_b64 = std::fs::read_to_string(key_path)
                .with_context(|| format!("Failed reading device key {}", key_path.display()))?;
            let bytes = B64
                .decode(raw_b64.trim())
                .context("Invalid base64 in device.key")?;
            let arr: [u8; 32] = bytes
                .try_into()
                .map_err(|_| anyhow!("device.key must be exactly 32 bytes"))?;
            let signing_key = SigningKey::from_bytes(&arr);
            let public_key_str = format_public_key(&signing_key.verifying_key());
            return Ok(Self {
                signing_key,
                public_key_str,
            });
        }

        if let Some(parent) = key_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let signing_key = SigningKey::generate(&mut rand::rng());
        let encoded = B64.encode(signing_key.to_bytes());
        // Mode 0600 from creation (audit 1.10), tightened on the open
        // handle before key bytes land — no 0644 window.
        {
            use std::io::Write;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts
                .open(key_path)
                .with_context(|| format!("Failed writing device key {}", key_path.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))
                    .with_context(|| format!("Failed chmod 0600 {}", key_path.display()))?;
            }
            file.write_all(encoded.as_bytes())
                .with_context(|| format!("Failed writing device key {}", key_path.display()))?;
        }

        let public_key_str = format_public_key(&signing_key.verifying_key());
        tracing::info!("Generated new Ed25519 device identity: {}", public_key_str);
        Ok(Self {
            signing_key,
            public_key_str,
        })
    }

    /// Sign an arbitrary challenge payload (returns standard base64 Ed25519 signature).
    pub fn sign_b64(&self, message: &[u8]) -> String {
        let sig: Signature = self.signing_key.sign(message);
        B64.encode(sig.to_bytes())
    }

    /// Derive a 32-byte symmetric wrapping key from this device's Ed25519
    /// private key: `HMAC-SHA256(key = device private key, msg = label)`.
    ///
    /// Key-management choice (Phase 4 #22): the TOTP secret is encrypted at
    /// rest with a key derived from the on-device identity key
    /// (`<data_dir>/keys/device.key`, mode 0600, generated on first boot) —
    /// the same key material the Pi already trusts for pairing/identity, so
    /// no new secret file, passphrase, or TPM is introduced. A distinct
    /// `label` per use keeps wrapping keys domain-separated (the TOTP
    /// secret uses `"opensolarpi/totp-secret-wrap/v1"`).
    ///
    /// Honest limit: this protects a bare SQLite backup / database leak
    /// (the secret is no longer plaintext in the KV store), NOT a full
    /// filesystem compromise — anyone who can read `device.key` can derive
    /// the same wrapping key. That is the same trust boundary as the
    /// session secret and bootstrap token, which also live in
    /// `<data_dir>/keys/`. A passphrase-derived wrapping key would be
    /// stronger but strands headless first-boot setup; the `.ospbak`
    /// backup/restore path already carries `device_key_b64`, so a restore
    /// keeps previously encrypted secrets decryptable.
    pub fn derive_wrapping_key(&self, label: &str) -> [u8; 32] {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.signing_key.to_bytes())
            .expect("HMAC-SHA256 accepts any key length");
        mac.update(label.as_bytes());
        mac.finalize().into_bytes().into()
    }
}

pub fn format_public_key(vk: &VerifyingKey) -> String {
    format!("ed25519:{}", B64.encode(vk.to_bytes()))
}

/// Verify an Ed25519 signature given `ed25519:<base64>` public key and base64 signature.
pub fn verify_device_signature(
    public_key_str: &str,
    message: &[u8],
    signature_b64: &str,
) -> Result<()> {
    let pk_b64 = public_key_str
        .strip_prefix("ed25519:")
        .unwrap_or(public_key_str);
    let pk_bytes = B64.decode(pk_b64).context("Invalid public key base64")?;
    let pk_arr: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| anyhow!("Ed25519 public key must be 32 bytes"))?;
    let vk = VerifyingKey::from_bytes(&pk_arr).context("Invalid Ed25519 public key bytes")?;

    let sig_bytes = B64
        .decode(signature_b64)
        .context("Invalid signature base64")?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| anyhow!("Ed25519 signature must be 64 bytes"))?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig)
        .map_err(|_| anyhow!("Ed25519 signature verification failed"))
}

/// Generate a readable 8-char claim code (`OSP-XXXX-XXXX`, unambiguous Crockford-style alphabet).
pub fn generate_claim_code() -> String {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut rng = rand::rng();
    let mut part = |len: usize| -> String {
        (0..len)
            .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
            .collect()
    };
    format!("OSP-{}-{}", part(4), part(4))
}

/// Render an arbitrary payload as a self-contained SVG QR code at error
/// correction level H (~30% recoverable). H is what lets a centred emblem
/// (e.g. the UFP logo on the onboarding QR, overlaid by the UI) stay
/// scannable — the default M level (~15%) does not leave enough margin.
pub fn render_qr_svg(payload: &str) -> Result<String> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::H)
        .context("Failed generating QR matrix")?;
    let svg_str = code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(svg::Color("#111315"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build();
    Ok(svg_str)
}

/// Render the versioned onboarding payload link (`http://<ip>:<serving-port>/setup?...`) as an
/// SVG QR code at error correction level H.
pub fn render_onboarding_qr_svg(payload: &OnboardingPayload) -> Result<String> {
    render_qr_svg(&payload.to_uri())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_identity_sign_verify_and_qr_svg_work() {
        let tmp = std::env::temp_dir().join(format!("osp_id_{}.key", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        let id1 = DeviceIdentity::load_or_generate(&tmp).unwrap();
        let id2 = DeviceIdentity::load_or_generate(&tmp).unwrap();
        assert_eq!(id1.public_key_str, id2.public_key_str);
        assert!(id1.public_key_str.starts_with("ed25519:"));

        let sig = id1.sign_b64(b"challenge-nonce-123");
        verify_device_signature(&id2.public_key_str, b"challenge-nonce-123", &sig).unwrap();
        assert!(verify_device_signature(&id2.public_key_str, b"tampered", &sig).is_err());

        let code = generate_claim_code();
        assert!(code.starts_with("OSP-"));
        assert_eq!(code.len(), 13);

        let payload = OnboardingPayload::new(
            "opensolar.local".to_string(),
            Some("192.168.1.42".to_string()),
            "home-solar".to_string(),
            Some("Home".to_string()),
            id1.public_key_str.clone(),
            code,
            None,
        );
        let svg = render_onboarding_qr_svg(&payload).unwrap();
        assert!(svg.contains("<svg"));

        let _ = std::fs::remove_file(&tmp);
    }
}
