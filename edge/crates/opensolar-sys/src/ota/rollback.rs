#[allow(unused_imports)]
use super::*;

/// 1-click UI / watchdog rollback to the previous versioned release slot.
/// Verifies the previous slot's ML-DSA-87 manifest signature against the configured signing key
/// AND verifies the on-disk slot payload SHA-256 before swapping the `current` symlink.
pub fn rollback_ota_version(
    data_dir: &Path,
    public_key_encoded: Option<&str>,
) -> Result<OtaActionResult> {
    let pk = public_key_encoded
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            anyhow!("OTA signing public key is not configured — cannot verify rollback target")
        })?;

    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;
    let prev = meta
        .previous_version
        .clone()
        .ok_or_else(|| anyhow!("No previous OTA version available to restore"))?;

    let parsed_prev = Version::parse(prev.trim())
        .with_context(|| format!("Previous OTA version '{prev}' is not valid SemVer"))?;
    let prev_clean = parsed_prev.to_string();

    let prev_dir = root.join(&prev_clean);
    if !prev_dir.exists() {
        anyhow::bail!(
            "Previous version directory {} not found",
            prev_dir.display()
        );
    }

    // Verify previous slot's signed manifest AND on-disk artifact hash before rolling back
    let prev_manifest_path = prev_dir.join("manifest.json");
    let manifest_raw = std::fs::read_to_string(&prev_manifest_path).with_context(|| {
        format!(
            "Previous OTA slot `{prev_clean}` is missing signed manifest.json — refusing unverified rollback"
        )
    })?;
    let prev_manifest: OtaReleaseManifest = serde_json::from_str(&manifest_raw)
        .context("Previous OTA slot manifest.json is malformed")?;
    if prev_manifest.version.trim() != prev_clean {
        anyhow::bail!(
            "Previous slot manifest version '{}' does not match slot '{}'",
            prev_manifest.version,
            prev_clean
        );
    }
    verify_ota_manifest_signature(&prev_manifest, pk)?;
    verify_slot_artifacts(&prev_dir, &prev_manifest)?;

    // Unique tmp link per call (F3) — same reason as in apply: the old
    // fixed `current.tmp` could be deleted mid-swap by a concurrent
    // apply/rollback from another process.
    #[cfg(unix)]
    {
        let tmp_link = root.join(format!(
            "current.tmp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let cur_link = root.join("current");
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&prev_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &cur_link)?;
    }

    let rolled_back_from = meta.active_version.clone();
    meta.active_version = prev_clean.clone();
    meta.previous_version = Some(rolled_back_from.clone());
    meta.pending_health_confirm = false;
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!("Verified & rolled back from {rolled_back_from} to {prev_clean}");
    save_meta(&root, &meta)?;

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature: true,
        verified_sha256: true,
        installed_bytes: 0,
        message: format!(
            "Verified ML-DSA-87 signature and SHA-256 digest and restored previous version {prev_clean} (rolled back from {rolled_back_from})."
        ),
    })
}
