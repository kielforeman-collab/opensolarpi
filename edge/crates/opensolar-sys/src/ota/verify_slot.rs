#[allow(unused_imports)]
use super::*;

/// Verifies on-disk slot payload integrity against the signed manifest's `sha256_hex`.
pub(super) fn verify_slot_artifacts(slot_dir: &Path, manifest: &OtaReleaseManifest) -> Result<()> {
    let expected_sha = manifest.sha256_hex.trim().to_lowercase();
    if manifest.artifact_url.ends_with(".tar.gz") || manifest.artifact_url.ends_with(".tgz") {
        let archive_path = slot_dir.join("artifact.tar.gz");
        // Phase 1.2: stream-hash the archive; never read it whole.
        let actual_sha = sha256_file_hex(&archive_path).with_context(|| {
            format!(
                "Rollback slot {} is missing verified artifact.tar.gz — refusing rollback",
                slot_dir.display()
            )
        })?;
        if actual_sha != expected_sha {
            anyhow::bail!(
                "Rollback slot artifact.tar.gz SHA-256 mismatch (expected {expected_sha}, got {actual_sha})"
            );
        }
        // Re-verify every extracted regular file on disk against the signed archive contents.
        let gz = GzDecoder::new(std::fs::File::open(&archive_path)?);
        let mut archive = Archive::new(gz);
        for entry_res in archive
            .entries()
            .context("Failed reading rollback archive entries")?
        {
            let mut entry = entry_res.context("Corrupt tar entry in rollback archive")?;
            if entry.header().entry_type() != EntryType::Regular {
                continue;
            }
            let raw_path = entry
                .path()
                .context("Invalid path in rollback archive")?
                .into_owned();
            let mut clean_rel = PathBuf::new();
            for comp in raw_path.components() {
                match comp {
                    Component::Normal(part) => clean_rel.push(part),
                    Component::CurDir => {}
                    Component::RootDir | Component::Prefix(_) | Component::ParentDir => {
                        anyhow::bail!(
                            "Refusing unsafe path '{}' in rollback archive",
                            raw_path.display()
                        );
                    }
                }
            }
            // Stream-hash both sides (Phase 1.2).
            let mut entry_hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                entry_hasher.update(&buf[..n]);
            }
            let disk_path = slot_dir.join(&clean_rel);
            let disk_sha = sha256_file_hex(&disk_path).with_context(|| {
                format!(
                    "Rollback slot missing extracted file '{}'",
                    disk_path.display()
                )
            })?;
            if disk_sha != hex_encode(&entry_hasher.finalize()) {
                anyhow::bail!(
                    "Rollback slot file '{}' failed integrity check against signed archive",
                    clean_rel.display()
                );
            }
        }
        Ok(())
    } else {
        let bin_path = slot_dir.join("opensolarpi");
        let actual_sha = sha256_file_hex(&bin_path).with_context(|| {
            format!(
                "Rollback slot {} is missing opensolarpi binary — refusing rollback",
                slot_dir.display()
            )
        })?;
        if actual_sha != expected_sha {
            anyhow::bail!(
                "Rollback slot binary SHA-256 mismatch (expected {expected_sha}, got {actual_sha})"
            );
        }
        Ok(())
    }
}
