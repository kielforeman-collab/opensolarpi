#[allow(unused_imports)]
use super::*;

/// Safely extracts a `.tar.gz` OTA bundle in pure Rust, defending against tar-slip,
/// absolute paths, symlinks/hardlinks, special device files, entry floods, and gzip bombs.
pub fn extract_tar_gz_safely(
    archive_bytes: &[u8],
    dest_dir: &Path,
    max_extract_bytes: usize,
    max_entries: usize,
) -> Result<usize> {
    extract_tar_gz_safely_reader(
        Cursor::new(archive_bytes),
        dest_dir,
        max_extract_bytes,
        max_entries,
    )
}
/// Phase 1.2 (audit 2.3): streaming extraction from any reader
/// (the staged artifact file) — entries are copied to disk in
/// chunks, never buffered whole. Same tar-slip/symlink/bomb guards.
pub fn extract_tar_gz_safely_reader<R: Read>(
    reader: R,
    dest_dir: &Path,
    max_extract_bytes: usize,
    max_entries: usize,
) -> Result<usize> {
    std::fs::create_dir_all(dest_dir)?;
    let gz = GzDecoder::new(reader);
    let mut archive = Archive::new(gz);

    let mut entry_count: usize = 0;
    let mut total_bytes: usize = 0;

    for entry_res in archive
        .entries()
        .context("Failed reading tar archive entries")?
    {
        entry_count += 1;
        if entry_count > max_entries {
            anyhow::bail!("OTA archive exceeds maximum entry count ({max_entries})");
        }

        let mut entry = entry_res.context("Corrupt tar entry in OTA archive")?;
        let entry_type = entry.header().entry_type();
        match entry_type {
            EntryType::Regular | EntryType::Directory => {}
            other => {
                anyhow::bail!(
                    "Refusing unsafe tar entry type {:?} (symlinks, hardlinks, and device nodes are forbidden)",
                    other
                );
            }
        }

        let raw_path = entry
            .path()
            .context("Invalid path in OTA tar archive")?
            .into_owned();
        let mut clean_rel = PathBuf::new();
        for comp in raw_path.components() {
            match comp {
                Component::Normal(part) => clean_rel.push(part),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => {
                    anyhow::bail!(
                        "Refusing absolute path in OTA archive: {}",
                        raw_path.display()
                    );
                }
                Component::ParentDir => {
                    anyhow::bail!(
                        "Refusing path traversal (`..`) in OTA archive: {}",
                        raw_path.display()
                    );
                }
            }
        }
        if clean_rel.as_os_str().is_empty() {
            if entry_type == EntryType::Directory {
                continue;
            }
            anyhow::bail!("Refusing empty file path in OTA archive");
        }

        let target_path = dest_dir.join(&clean_rel);
        if !target_path.starts_with(dest_dir) {
            anyhow::bail!(
                "Resolved OTA entry escaped destination directory: {}",
                raw_path.display()
            );
        }

        if entry_type == EntryType::Directory {
            std::fs::create_dir_all(&target_path)?;
            continue;
        }

        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let remaining = max_extract_bytes.saturating_sub(total_bytes);
        let mut out = std::fs::File::create(&target_path)?;
        let copied =
            std::io::copy(&mut entry.by_ref().take((remaining + 1) as u64), &mut out)? as usize;
        if copied > remaining {
            drop(out);
            let _ = std::fs::remove_file(&target_path);
            anyhow::bail!(
                "OTA archive extracted size exceeded maximum limit ({max_extract_bytes} bytes)"
            );
        }
        out.flush()?;
        total_bytes += copied;

        #[cfg(unix)]
        if let Ok(mode) = entry.header().mode() {
            use std::os::unix::fs::PermissionsExt;
            // Strip setuid/setgid/sticky bits from extracted files
            let safe_mode = mode & 0o755;
            if safe_mode != 0 {
                let _ = std::fs::set_permissions(
                    &target_path,
                    std::fs::Permissions::from_mode(safe_mode),
                );
            }
        }
    }

    Ok(total_bytes)
}
