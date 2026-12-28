#[allow(unused_imports)]
use super::*;

/// Full signed OTA install flow with default strict options (`https://` only, 256 MiB cap).
pub async fn apply_signed_ota_update(
    data_dir: &Path,
    manifest: &OtaReleaseManifest,
    public_key_encoded: Option<&str>,
) -> Result<OtaActionResult> {
    apply_signed_ota_update_with_options(
        data_dir,
        manifest,
        public_key_encoded,
        &OtaApplyOptions::default(),
    )
    .await
}
/// Full signed OTA install flow with explicit options:
/// 1. Parse `manifest.version` strictly as SemVer
/// 2. Verify ML-DSA-87 signature ONLY against configured public key (fail closed if unset)
/// 3. Download artifact (`https://` only unless `allow_offline_file` is enabled) with byte cap
/// 4. Verify exact SHA-256 digest against `manifest.sha256_hex`
/// 5. Stage safely into temporary dir (Rust tar extraction with tar-slip/symlink/size guards)
/// 6. Atomically promote slot and swap `versions/current` symlink with `pending_health_confirm`
pub async fn apply_signed_ota_update_with_options(
    data_dir: &Path,
    manifest: &OtaReleaseManifest,
    public_key_encoded: Option<&str>,
    opts: &OtaApplyOptions,
) -> Result<OtaActionResult> {
    let parsed_ver = Version::parse(manifest.version.trim()).with_context(|| {
        format!(
            "Invalid SemVer version '{}' in OTA manifest",
            manifest.version
        )
    })?;
    let ver_str = parsed_ver.to_string();

    let pk = public_key_encoded
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "OTA signing public key is not configured; configure appliance.ota_mldsa87_public_key_hex before applying OTA updates"
            )
        })?;
    if manifest.channel.trim() != "stable" {
        anyhow::bail!("OTA channel '{}' refused (stable only)", manifest.channel);
    }
    if !manifest.arch.trim().is_empty() && manifest.arch.trim() != std::env::consts::ARCH {
        anyhow::bail!(
            "OTA arch '{}' does not match {}",
            manifest.arch,
            std::env::consts::ARCH
        );
    }
    verify_ota_manifest_signature(manifest, pk)?;
    // Meta load (create_dir_all + possible fsyncing save) and
    // staging setup run on the blocking pool, not the async worker
    // (audit-verification §3.7#7). Downgrade/replay check included.
    let (root, meta, staging_dir) = {
        let data_dir = data_dir.to_path_buf();
        let ver_str = ver_str.clone();
        tokio::task::spawn_blocking(move || -> Result<_> {
            let root = resolve_ota_root(&data_dir);
            let meta = load_or_init_meta(&root)?;
            if let Ok(active) = Version::parse(meta.active_version.trim()) {
                if parsed_ver <= active {
                    anyhow::bail!(
                        "OTA downgrade/replay refused: {} <= active {}",
                        parsed_ver,
                        active
                    );
                }
            }
            let staging_dir = root.join(format!(
                ".staging-{ver_str}-{}",
                Utc::now().timestamp_nanos_opt().unwrap_or(0)
            ));
            let _ = std::fs::remove_dir_all(&staging_dir);
            std::fs::create_dir_all(&staging_dir)?;
            Ok((root, meta, staging_dir))
        })
        .await
        .unwrap_or_else(|e| Err(anyhow!("OTA staging task failed: {e}")))?
    };

    // Phase 1.2 (audit 2.3): stream the artifact to a staging file
    // while hashing; strictly verify SHA-256 before installing.
    // Extraction runs on the blocking pool (tar/gzip + fsyncs).
    let artifact_part = staging_dir.join(".artifact.part");
    let (artifact_len, actual_sha) =
        match fetch_artifact_to_file(&manifest.artifact_url, opts, &artifact_part).await {
            Ok(v) => v,
            Err(e) => {
                let _ = tokio::fs::remove_dir_all(&staging_dir).await;
                return Err(e);
            }
        };
    let expected_sha = manifest.sha256_hex.trim().to_lowercase();
    if actual_sha != expected_sha {
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        anyhow::bail!(
            "OTA artifact SHA-256 mismatch (expected {expected_sha}, got {actual_sha}) — refusing install"
        );
    }

    let install_res: Result<()> = {
        let staging_dir = staging_dir.clone();
        let artifact_part = artifact_part.clone();
        let manifest = manifest.clone();
        let opts = opts.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if manifest.artifact_url.ends_with(".tar.gz") || manifest.artifact_url.ends_with(".tgz")
            {
                let f = std::fs::File::open(&artifact_part)?;
                extract_tar_gz_safely_reader(
                    f,
                    &staging_dir,
                    opts.max_extract_bytes,
                    opts.max_entries,
                )?;
                // Persist the verified archive alongside extracted
                // files so rollback can verify both the signed
                // SHA-256 digest and every extracted file on disk.
                std::fs::rename(&artifact_part, staging_dir.join("artifact.tar.gz"))?;
            } else {
                let bin_path = staging_dir.join("opensolarpi");
                std::fs::rename(&artifact_part, &bin_path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ =
                        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755));
                }
            }
            opensolar_core::atomic_write_file(
                &staging_dir.join("manifest.json"),
                serde_json::to_string_pretty(&manifest)?.as_bytes(),
                false,
            )?;
            Ok(())
        })
        .await
        .unwrap_or_else(|e| Err(anyhow!("OTA install task failed: {e}")))
    };

    if let Err(e) = install_res {
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        return Err(e);
    }

    let target_dir = root.join(&ver_str);
    // Promote + symlink swap + fsyncing save_meta on the blocking
    // pool (§3.7#7). The target-exists refusal cleans the staging
    // dir instead of leaking it (§3.7#7).
    let meta = {
        let root = root.clone();
        let staging_dir = staging_dir.clone();
        let target_dir = target_dir.clone();
        let ver_str = ver_str.clone();
        tokio::task::spawn_blocking(move || -> Result<PersistedOtaMeta> {
            let mut meta = meta;
            if target_dir.exists() {
                let _ = std::fs::remove_dir_all(&staging_dir);
                anyhow::bail!(
                    "OTA slot {} already exists — refusing to delete/replace",
                    ver_str
                );
            }
            std::fs::rename(&staging_dir, &target_dir)?;

            // Atomic symlink swap (`current.tmp-<pid>-<nanos>` -> rename over
            // `current`). The tmp name is unique per call (F3): the old fixed
            // `current.tmp` let a concurrent apply/rollback — e.g. via oscli,
            // outside the daemon's mutex — delete the other's link mid-swap.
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
                std::os::unix::fs::symlink(&target_dir, &tmp_link)?;
                std::fs::rename(&tmp_link, &cur_link)?;
            }

            if meta.active_version != ver_str {
                meta.previous_version = Some(meta.active_version.clone());
                meta.active_version = ver_str.clone();
            }
            meta.pending_health_confirm = true;
            meta.last_updated_at = Some(Utc::now().to_rfc3339());
            meta.last_event = format!(
                "Verified ML-DSA-87 + SHA-256 ({} bytes) and installed {} (pending boot health confirm)",
                artifact_len, ver_str
            );
            save_meta(&root, &meta)?;
            Ok(meta)
        })
        .await
        .unwrap_or_else(|e| Err(anyhow!("OTA promote task failed: {e}")))?
    };

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature: true,
        verified_sha256: true,
        installed_bytes: artifact_len as usize,
        message: format!(
            "Downloaded, verified ML-DSA-87 + SHA-256 ({} bytes), and installed release {} into {}. Restart service to boot new version.",
            artifact_len,
            ver_str,
            target_dir.display()
        ),
    })
}
