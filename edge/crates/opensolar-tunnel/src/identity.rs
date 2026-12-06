use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use opensolar_core::PairingPayload;
use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};
use rand::rngs::OsRng;
use rand::Rng;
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
        let signing_key = SigningKey::generate(&mut OsRng);
        let encoded = B64.encode(signing_key.to_bytes());
        std::fs::write(key_path, encoded)
            .with_context(|| format!("Failed writing device key {}", key_path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600));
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
    let mut rng = OsRng;
    let mut part = |len: usize| -> String {
        (0..len)
            .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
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

/// Render an offline self-contained SVG QR code encoding the Pi pairing payload JSON.
/// Uses error correction level H (see [`render_qr_svg`]) so the first-run
/// screen can overlay a centred emblem on the pairing QR.
pub fn render_pairing_qr_svg(payload: &PairingPayload) -> Result<String> {
    let json = serde_json::to_string(payload)?;
    render_qr_svg(&json)
}

/// Render the versioned onboarding payload URI (`osp://onboard?...`) as an
/// SVG QR code at error correction level H.
pub fn render_onboarding_qr_svg(payload: &opensolar_core::OnboardingPayload) -> Result<String> {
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

        let svg = render_pairing_qr_svg(&PairingPayload {
            relay_url: "https://relay.opensolarpi.org".into(),
            claim_code: code,
            site_id: "home-solar".into(),
            site_name: "Home".into(),
            device_public_key: id1.public_key_str,
            lan_hint: Some("http://opensolar.local:8080".into()),
        })
        .unwrap();
        assert!(svg.contains("<svg"));

        let _ = std::fs::remove_file(&tmp);
    }
}
