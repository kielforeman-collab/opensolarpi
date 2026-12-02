use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Signed OTA release manifest verified with Ed25519 before downloading, SHA-256 verifying,
/// extracting/installing into `/opt/opensolar/versions/{semver}/`, and atomically swapping `current`.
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
    pub pending_health_confirm: bool,
    pub last_updated_at: Option<String>,
    pub last_event: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaActionResult {
    pub ok: bool,
    pub active_version: String,
    pub previous_version: Option<String>,
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub installed_bytes: usize,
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
    #[serde(default)]
    pending_health_confirm: bool,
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
        pending_health_confirm: false,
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
        pending_health_confirm: meta.pending_health_confirm,
        last_updated_at: meta.last_updated_at,
        last_event: meta.last_event,
    })
}

/// Fetches the OTA artifact from `https://`, `http://`, or offline `file://` path.
async fn fetch_artifact_bytes(url: &str) -> Result<Vec<u8>> {
    if let Some(local_path) = url.strip_prefix("file://") {
        let bytes = std::fs::read(local_path)
            .with_context(|| format!("Failed reading local OTA artifact `{local_path}`"))?;
        return Ok(bytes);
    }
    if !url.starts_with("https://") && !url.starts_with("http://") {
        anyhow::bail!("OTA artifact_url must start with https://, http://, or file://");
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("Failed downloading OTA artifact from {url}"))?;
    if !resp.status().is_success() {
        anyhow::bail!("OTA download failed with HTTP {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}

/// Full signed OTA install flow:
/// 1. Verify Ed25519 signature over canonical manifest fields
/// 2. Download actual artifact bytes (`https://`, `http://`, or air-gapped `file://`)
/// 3. Verify exact SHA-256 digest of downloaded bytes against `manifest.sha256_hex`
/// 4. Extract `.tar.gz` bundle or write executable `opensolarpi` binary into `versions/{semver}/`
/// 5. Atomically swap `versions/current` symlink and arm `pending_health_confirm` watchdog flag
pub async fn apply_signed_ota_update(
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

    let pk = public_key_encoded
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "OTA signing public key is not configured; configure appliance.ota_public_key_hex before applying OTA updates"
            )
        })?;
    verify_ota_manifest_signature(manifest, pk)?;

    // Download & strictly verify SHA-256 before touching disk slots
    let artifact_bytes = fetch_artifact_bytes(&manifest.artifact_url).await?;
    let actual_sha = sha256_hex(&artifact_bytes);
    let expected_sha = manifest.sha256_hex.trim().to_lowercase();
    if actual_sha != expected_sha {
        anyhow::bail!(
            "OTA artifact SHA-256 mismatch (expected {expected_sha}, got {actual_sha}) — refusing install"
        );
    }

    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;

    let target_dir = root.join(manifest.version.trim());
    std::fs::create_dir_all(&target_dir)?;

    if manifest.artifact_url.ends_with(".tar.gz") || manifest.artifact_url.ends_with(".tgz") {
        let archive_path = target_dir.join("release.tar.gz");
        std::fs::write(&archive_path, &artifact_bytes)?;
        let st = Command::new("tar")
            .args(["-xzf"])
            .arg(&archive_path)
            .arg("-C")
            .arg(&target_dir)
            .status()
            .context("Failed executing `tar` to extract OTA release archive")?;
        if !st.success() {
            anyhow::bail!("`tar -xzf` failed extracting OTA archive");
        }
        let _ = std::fs::remove_file(&archive_path);
    } else {
        let bin_path = target_dir.join("opensolarpi");
        std::fs::write(&bin_path, &artifact_bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755));
        }
    }

    std::fs::write(
        target_dir.join("manifest.json"),
        serde_json::to_string_pretty(manifest)?,
    )?;

    // Atomic symlink swap (`current.tmp` -> rename over `current`)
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
    meta.pending_health_confirm = true;
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!(
        "Verified Ed25519 + SHA-256 ({} bytes) and installed {} (pending boot health confirm)",
        artifact_bytes.len(),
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
        verified_signature: true,
        verified_sha256: true,
        installed_bytes: artifact_bytes.len(),
        message: format!(
            "Downloaded, verified Ed25519 + SHA-256 ({} bytes), and installed release {} into {}. Restart service to boot new version.",
            artifact_bytes.len(),
            manifest.version,
            target_dir.display()
        ),
    })
}

/// Called by the daemon after binding & passing startup checks to confirm an OTA boot succeeded.
pub fn confirm_ota_boot_health(data_dir: &Path) -> Result<()> {
    let root = resolve_ota_root(data_dir);
    let meta_path = root.join("ota-state.json");
    if !meta_path.exists() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&meta_path)?;
    let mut meta: PersistedOtaMeta = serde_json::from_str(&raw)?;
    if meta.pending_health_confirm {
        meta.pending_health_confirm = false;
        meta.last_updated_at = Some(Utc::now().to_rfc3339());
        meta.last_event = format!("Health watchdog confirmed boot of {}", meta.active_version);
        std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
    }
    Ok(())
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
    meta.pending_health_confirm = false;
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
        verified_sha256: true,
        installed_bytes: 0,
        message: format!("Restored previous version {prev} (rolled back from {rolled_back_from})."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[tokio::test]
    async fn ed25519_signed_ota_downloads_verifies_sha256_installs_binary_and_rolls_back() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Create a real local artifact file (simulating air-gapped USB or release server download)
        let payload = b"#!/bin/sh\necho opensolarpi-0.4.0\n";
        let artifact_file = tmp.join("opensolarpi-0.4.0-arm64");
        std::fs::write(&artifact_file, payload).unwrap();

        let signing_key = SigningKey::generate(&mut OsRng);
        let pub_hex = hex_encode(signing_key.verifying_key().as_bytes());

        let mut manifest = OtaReleaseManifest {
            version: "0.4.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", artifact_file.display()),
            sha256_hex: sha256_hex(payload),
            released_at: Utc::now().to_rfc3339(),
            release_notes: "Real OTA binary test".into(),
            signature_b64: String::new(),
        };
        sign_ota_manifest(&mut manifest, &signing_key);

        // 1. Valid signature + valid SHA-256 downloads & installs binary into versions/current/opensolarpi
        let res = apply_signed_ota_update(&tmp, &manifest, Some(&pub_hex))
            .await
            .unwrap();
        assert!(res.ok);
        assert!(res.verified_signature);
        assert!(res.verified_sha256);
        assert_eq!(res.installed_bytes, payload.len());
        assert!(tmp.join("ota/versions/current/opensolarpi").exists());

        // 2. Boot confirmation clears pending_health_confirm
        confirm_ota_boot_health(&tmp).unwrap();
        assert!(!get_ota_state(&tmp, 60).unwrap().pending_health_confirm);

        // 3. Corrupted artifact fails SHA-256 check even with valid signature on manifest
        std::fs::write(&artifact_file, b"corrupted-bytes").unwrap();
        let sha_err = apply_signed_ota_update(&tmp, &manifest, Some(&pub_hex)).await;
        assert!(sha_err.is_err());

        // 4. Tampered artifact URL fails Ed25519 signature check
        let mut tampered = manifest.clone();
        tampered.artifact_url = "https://evil.example/payload.tar.gz".into();
        let sig_err = apply_signed_ota_update(&tmp, &tampered, Some(&pub_hex)).await;
        assert!(sig_err.is_err());

        // 5. 1-click rollback restores baseline version
        let rb = rollback_ota_version(&tmp).unwrap();
        assert_eq!(rb.active_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(rb.previous_version.as_deref(), Some("0.4.0"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
