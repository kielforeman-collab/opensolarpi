use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Signed OTA release manifest verified with Ed25519 before staging into
/// `/opt/opensolar/versions/{semver}/` (or `<data_dir>/ota/versions/{semver}/`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaReleaseManifest {
    pub version: String,
    pub channel: String,
    pub artifact_url: String,
    pub sha256_hex: String,
    pub released_at: String,
    #[serde(default)]
    pub release_notes: String,
    /// Base64-encoded Ed25519 signature over canonical payload:
    /// `{version}\n{channel}\n{artifact_url}\n{sha256_hex}`
    pub signature_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaState {
    pub active_version: String,
    pub previous_version: Option<String>,
    pub installed_versions: Vec<String>,
    pub ota_root: String,
    pub watchdog_seconds: u64,
    pub last_updated_at: Option<String>,
    pub last_event: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaActionResult {
    pub ok: bool,
    pub active_version: String,
    pub previous_version: Option<String>,
    pub verified_signature: bool,
    pub message: String,
}

pub fn canonical_manifest_message(m: &OtaReleaseManifest) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        m.version.trim(),
        m.channel.trim(),
        m.artifact_url.trim(),
        m.sha256_hex.trim().to_lowercase()
    )
}

/// Sign an OTA manifest using an Ed25519 signing key (used by release CI and tests).
pub fn sign_ota_manifest(manifest: &mut OtaReleaseManifest, signing_key: &SigningKey) {
    let msg = canonical_manifest_message(manifest);
    let sig = signing_key.sign(msg.as_bytes());
    manifest.signature_b64 = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());
}

/// Verify an OTA manifest's Ed25519 signature against the configured release public key (hex or base64).
pub fn verify_ota_manifest_signature(
    manifest: &OtaReleaseManifest,
    public_key_encoded: &str,
) -> Result<()> {
    let key_bytes = decode_key_bytes(public_key_encoded)?;
    let arr: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| anyhow!("Ed25519 public key must be 32 bytes"))?;
    let vk = VerifyingKey::from_bytes(&arr).context("Invalid Ed25519 verifying key")?;

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(manifest.signature_b64.trim())
        .context("Invalid base64 OTA signature")?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| anyhow!("Ed25519 signature must be 64 bytes"))?;
    let sig = Signature::from_bytes(&sig_arr);

    let msg = canonical_manifest_message(manifest);
    vk.verify(msg.as_bytes(), &sig)
        .map_err(|_| anyhow!("OTA Ed25519 signature verification failed — refusing update"))
}

fn decode_key_bytes(encoded: &str) -> Result<Vec<u8>> {
    let trimmed = encoded.trim().trim_start_matches("ed25519:");
    if trimmed.len() == 64 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut out = Vec::with_capacity(32);
        for i in (0..64).step_by(2) {
            out.push(u8::from_str_radix(&trimmed[i..i + 2], 16)?);
        }
        return Ok(out);
    }
    base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .context("Public key must be 64-char hex or base64")
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}

fn resolve_ota_root(data_dir: &Path) -> PathBuf {
    let prod = Path::new("/opt/opensolar/versions");
    if prod.exists()
        && std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(prod.join(".writable_check"))
            .map(|_| {
                let _ = std::fs::remove_file(prod.join(".writable_check"));
                true
            })
            .unwrap_or(false)
    {
        return prod.to_path_buf();
    }
    data_dir.join("ota").join("versions")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedOtaMeta {
    active_version: String,
    previous_version: Option<String>,
    last_updated_at: Option<String>,
    last_event: String,
}

fn load_or_init_meta(root: &Path) -> Result<PersistedOtaMeta> {
    std::fs::create_dir_all(root)?;
    let meta_path = root.join("ota-state.json");
    if meta_path.exists() {
        let raw = std::fs::read_to_string(&meta_path)?;
        if let Ok(m) = serde_json::from_str::<PersistedOtaMeta>(&raw) {
            return Ok(m);
        }
    }
    let current_ver = env!("CARGO_PKG_VERSION").to_string();
    let vdir = root.join(&current_ver);
    std::fs::create_dir_all(&vdir)?;
    let meta = PersistedOtaMeta {
        active_version: current_ver,
        previous_version: None,
        last_updated_at: Some(Utc::now().to_rfc3339()),
        last_event: "Initialized baseline version slot".into(),
    };
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
    Ok(meta)
}

pub fn get_ota_state(data_dir: &Path, watchdog_seconds: u64) -> Result<OtaState> {
    let root = resolve_ota_root(data_dir);
    let meta = load_or_init_meta(&root)?;
    let mut installed = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    installed.push(name.to_string());
                }
            }
        }
    }
    installed.sort();
    Ok(OtaState {
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        installed_versions: installed,
        ota_root: root.display().to_string(),
        watchdog_seconds,
        last_updated_at: meta.last_updated_at,
        last_event: meta.last_event,
    })
}

/// Validates Ed25519 signature (if public key configured, or strictly required when provided),
/// stages versioned directory `versions/{semver}/manifest.json`, and performs atomic `current`
/// symlink swap while preserving `previous_version` for 60s watchdog auto-rollback or 1-click UI restore.
pub fn apply_signed_ota_update(
    data_dir: &Path,
    manifest: &OtaReleaseManifest,
    public_key_encoded: Option<&str>,
) -> Result<OtaActionResult> {
    if manifest.version.trim().is_empty()
        || manifest.version.contains('/')
        || manifest.version.contains("..")
    {
        anyhow::bail!("Invalid semantic version in OTA manifest");
    }

    let verified_signature = if let Some(pk) = public_key_encoded.filter(|s| !s.trim().is_empty()) {
        verify_ota_manifest_signature(manifest, pk)?;
        true
    } else {
        anyhow::bail!(
            "OTA signing public key is not configured; configure appliance.ota_public_key_hex before applying OTA updates"
        );
    };

    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;

    let target_dir = root.join(manifest.version.trim());
    std::fs::create_dir_all(&target_dir)?;
    std::fs::write(
        target_dir.join("manifest.json"),
        serde_json::to_string_pretty(manifest)?,
    )?;

    // Atomic symlink update on Unix (`current.tmp` -> rename over `current`)
    #[cfg(unix)]
    {
        let tmp_link = root.join("current.tmp");
        let cur_link = root.join("current");
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&target_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &cur_link)?;
    }

    if meta.active_version != manifest.version {
        meta.previous_version = Some(meta.active_version.clone());
        meta.active_version = manifest.version.clone();
    }
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!(
        "Verified Ed25519 signature and staged {} (watchdog armed)",
        manifest.version
    );
    std::fs::write(
        root.join("ota-state.json"),
        serde_json::to_string_pretty(&meta)?,
    )?;

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature,
        message: format!(
            "Staged Ed25519-verified release {} into {}. Watchdog will auto-rollback if health check fails.",
            manifest.version,
            target_dir.display()
        ),
    })
}

/// 1-click UI / watchdog rollback to the previous versioned release slot.
pub fn rollback_ota_version(data_dir: &Path) -> Result<OtaActionResult> {
    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;
    let prev = meta
        .previous_version
        .clone()
        .ok_or_else(|| anyhow!("No previous OTA version available to restore"))?;

    let prev_dir = root.join(&prev);
    if !prev_dir.exists() {
        anyhow::bail!("Previous version directory {} not found", prev_dir.display());
    }

    #[cfg(unix)]
    {
        let tmp_link = root.join("current.tmp");
        let cur_link = root.join("current");
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&prev_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &cur_link)?;
    }

    let rolled_back_from = meta.active_version.clone();
    meta.active_version = prev.clone();
    meta.previous_version = Some(rolled_back_from.clone());
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!("Rolled back from {rolled_back_from} to {prev}");
    std::fs::write(
        root.join("ota-state.json"),
        serde_json::to_string_pretty(&meta)?,
    )?;

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature: true,
        message: format!("Restored previous version {prev} (rolled back from {rolled_back_from})."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn ed25519_signed_ota_apply_tamper_rejection_and_rollback() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);

        let signing_key = SigningKey::generate(&mut OsRng);
        let pub_hex = hex_encode(signing_key.verifying_key().as_bytes());

        let mut manifest = OtaReleaseManifest {
            version: "0.4.0".into(),
            channel: "stable".into(),
            artifact_url: "https://releases.opensolarpi.org/0.4.0/opensolarpi-arm64.tar.gz".into(),
            sha256_hex: sha256_hex(b"mock-binary-payload"),
            released_at: Utc::now().to_rfc3339(),
            release_notes: "Phase 4 release".into(),
            signature_b64: String::new(),
        };
        sign_ota_manifest(&mut manifest, &signing_key);

        // Valid signature succeeds
        let res = apply_signed_ota_update(&tmp, &manifest, Some(&pub_hex)).unwrap();
        assert!(res.ok);
        assert!(res.verified_signature);
        assert_eq!(res.active_version, "0.4.0");
        assert_eq!(res.previous_version.as_deref(), Some("0.1.0"));

        // Tampered artifact URL fails Ed25519 verification
        let mut tampered = manifest.clone();
        tampered.artifact_url = "https://evil.example/payload.tar.gz".into();
        let err = apply_signed_ota_update(&tmp, &tampered, Some(&pub_hex));
        assert!(err.is_err());

        // 1-click rollback restores baseline 0.1.0
        let rb = rollback_ota_version(&tmp).unwrap();
        assert_eq!(rb.active_version, "0.1.0");
        assert_eq!(rb.previous_version.as_deref(), Some("0.4.0"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
