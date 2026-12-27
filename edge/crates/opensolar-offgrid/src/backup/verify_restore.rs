#[allow(unused_imports)]
use super::*;

/// Verify a streaming v3 backup: decrypt chunk-by-chunk into a
/// private staging file, verify AEAD + outer HMAC, parse entries.
pub(super) fn verify_backup_v3(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let staging = create_private_staging_dir(
        parent,
        &format!(".tmp-staging-verify-{:08x}", rand::random::<u32>()),
    )?;
    let _guard = TempCleanupGuard::new(staging.clone());
    let plain_path = staging.join("plain.bin");
    let mut plain = create_file_0600(&plain_path)?;
    let header = decrypt_backup_v3(path, passphrase, &mut plain)?;
    let entries = parse_v3_entries(&mut plain)?;
    let db_len = entries
        .db
        .map(|(_, len)| len)
        .ok_or_else(|| anyhow!("Backup has no database entry — corrupted file"))?;
    let mut files_included = vec![
        format!("opensolarpi.db ({db_len} bytes)"),
        format!("app_config.json (site={})", header.site_id),
    ];
    if entries.device_key.is_some() {
        files_included.push("keys/device.key".into());
    }
    Ok(BackupActionResult {
        ok: true,
        path: path.display().to_string(),
        size_bytes: std::fs::metadata(path)?.len(),
        sha256_hex: sha256_file_hex(path)?,
        files_included,
        message: format!(
            "Verified v3 streaming (HMAC-SHA256 + chunked ChaCha20-Poly1305) & decrypted snapshot from {} ({db_len} SQLite bytes intact).",
            header.created_at
        ),
    })
}
/// Restore a streaming v3 backup. Plaintext lands in a 0700 staging
/// dir and is fully authenticated (per-chunk AEAD + outer HMAC)
/// before any restored file is renamed into place.
pub(super) fn restore_backup_v3(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    let parent = backup_path.parent().unwrap_or_else(|| Path::new("."));
    let staging = create_private_staging_dir(
        parent,
        &format!(".tmp-staging-restore-{:08x}", rand::random::<u32>()),
    )?;
    let _guard = TempCleanupGuard::new(staging.clone());
    let plain_path = staging.join("plain.bin");
    let mut plain = create_file_0600(&plain_path)?;
    let header = decrypt_backup_v3(backup_path, passphrase, &mut plain)?;
    let entries = parse_v3_entries(&mut plain)?;
    let db_entry = entries
        .db
        .ok_or_else(|| anyhow!("Backup has no database entry — corrupted file"))?;
    // SQLite header check before committing anything.
    let head = read_entry_bytes(&mut plain, (db_entry.0, db_entry.1.min(16)))?;
    if head != b"SQLite format 3\0" {
        anyhow::bail!("Decrypted database payload is not a valid SQLite 3 database");
    }
    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_entry.1),
        "restored-config.json".into(),
    ];
    if entries.device_key.is_some() {
        files_included.push("keys/device.key".into());
    }
    if !dry_run {
        std::fs::create_dir_all(restore_target_dir)?;
        let db_out = restore_target_dir.join("opensolarpi.db");
        let tmp_out = restore_target_dir.join(".opensolarpi.db.restoring");
        let _tmp_guard = TempCleanupGuard::new(tmp_out.clone());
        copy_entry_to_file(&mut plain, db_entry, &tmp_out)?;
        std::fs::rename(&tmp_out, &db_out)?;
        if let Some(cfg_entry) = entries.config {
            copy_entry_to_file(
                &mut plain,
                cfg_entry,
                &restore_target_dir.join("restored-config.json"),
            )?;
        }
        if let Some(key_entry) = entries.device_key {
            let keys_dir = restore_target_dir.join("keys");
            std::fs::create_dir_all(&keys_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&keys_dir, std::fs::Permissions::from_mode(0o700));
            }
            copy_entry_to_file(&mut plain, key_entry, &keys_dir.join("device.key"))?;
        }
    }
    let message = if dry_run {
        format!(
            "[DRY-RUN] Verified v3 backup from {} (site `{}`) ready to restore {} SQLite bytes into {}.",
            header.created_at,
            header.site_id,
            db_entry.1,
            restore_target_dir.display()
        )
    } else {
        format!(
            "Restored v3 snapshot from {} (site `{}`) into {} (mode 0600). Restart opensolarpi to activate restored database.",
            header.created_at,
            header.site_id,
            restore_target_dir.display()
        )
    };
    Ok(BackupActionResult {
        ok: true,
        path: restore_target_dir.display().to_string(),
        size_bytes: std::fs::metadata(backup_path)?.len(),
        sha256_hex: sha256_file_hex(backup_path)?,
        files_included,
        message,
    })
}
/// Verifies integrity (v2 Argon2id+ChaCha20-Poly1305+HMAC, or legacy v1 HMAC+SHA-256-CTR)
/// and decrypts an `.ospbak` snapshot.
pub fn verify_encrypted_backup(path: &Path, passphrase: &str) -> Result<BackupActionResult> {
    if is_v3_backup(path) {
        return verify_backup_v3(path, passphrase);
    }
    let raw = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
    let (bundle, env_ver) = decrypt_envelope(&raw, passphrase)?;
    let db_bytes = base64::engine::general_purpose::STANDARD.decode(&bundle.sqlite_db_b64)?;

    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_bytes.len()),
        format!("app_config.json (site={})", bundle.site_id),
    ];
    if bundle.device_key_b64.is_some() {
        files_included.push("keys/device.key".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let scheme = if env_ver == 1 {
        "legacy v1 (HMAC-SHA256 + SHA-256-CTR — re-encrypt on restore recommended)"
    } else {
        "v2 (HMAC-SHA256 + ChaCha20-Poly1305)"
    };
    Ok(BackupActionResult {
        ok: true,
        path: path.display().to_string(),
        size_bytes: raw.len() as u64,
        sha256_hex,
        files_included,
        message: format!(
            "Verified {scheme} & decrypted snapshot from {} ({} SQLite bytes intact).",
            bundle.created_at,
            db_bytes.len()
        ),
    })
}
/// 1-click disaster recovery restore: verifies MAC/AEAD (v2 or legacy v1 fallback), validates
/// the SQLite header, and restores `opensolarpi.db`, `restored-config.json`, and `keys/device.key`
/// (all mode `0600`). When restoring a legacy v1 backup with a >= 12-char passphrase, atomically
/// re-encrypts the archive in-place to v2 (Argon2id + ChaCha20-Poly1305, mode `0600`).
pub fn restore_encrypted_backup(
    backup_path: &Path,
    passphrase: &str,
    restore_target_dir: &Path,
    dry_run: bool,
) -> Result<BackupActionResult> {
    if is_v3_backup(backup_path) {
        return restore_backup_v3(backup_path, passphrase, restore_target_dir, dry_run);
    }
    let raw = std::fs::read(backup_path)
        .with_context(|| format!("Cannot read {}", backup_path.display()))?;
    let (bundle, env_ver) = decrypt_envelope(&raw, passphrase)?;
    let db_bytes = base64::engine::general_purpose::STANDARD.decode(&bundle.sqlite_db_b64)?;

    if !db_bytes.starts_with(b"SQLite format 3\0") {
        anyhow::bail!("Decrypted database payload is not a valid SQLite 3 database");
    }

    let mut files_included = vec![
        format!("opensolarpi.db ({} bytes)", db_bytes.len()),
        "restored-config.json".into(),
    ];

    let mut migrated_to_v2 = false;
    if !dry_run {
        std::fs::create_dir_all(restore_target_dir)?;
        let db_out = restore_target_dir.join("opensolarpi.db");
        let tmp_out = restore_target_dir.join(".opensolarpi.db.restoring");
        let _tmp_guard = TempCleanupGuard::new(tmp_out.clone());
        write_file_0600(&tmp_out, &db_bytes)?;
        std::fs::rename(&tmp_out, &db_out)?;

        write_file_0600(
            &restore_target_dir.join("restored-config.json"),
            bundle.config_json.as_bytes(),
        )?;

        if let Some(key_b64) = &bundle.device_key_b64 {
            let key_bytes = base64::engine::general_purpose::STANDARD.decode(key_b64)?;
            let keys_dir = restore_target_dir.join("keys");
            std::fs::create_dir_all(&keys_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&keys_dir, std::fs::Permissions::from_mode(0o700));
            }
            write_file_0600(&keys_dir.join("device.key"), &key_bytes)?;
            files_included.push("keys/device.key".into());
        }

        // Migrate legacy v1 archive to streaming v3 when passphrase is strong enough
        if env_ver == 1 && passphrase.len() >= MIN_BACKUP_PASSPHRASE_LEN {
            let tmp_v3 = backup_path.with_extension("ospbak.v3tmp");
            let _v3_guard = TempCleanupGuard::new(tmp_v3.clone());
            let migrated = (|| -> Result<()> {
                let config_json = bundle.config_json.clone().into_bytes();
                let mut entries: Vec<(u8, u64, SegmentSource)> = vec![
                    (
                        ENTRY_CONFIG,
                        config_json.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(config_json)),
                    ),
                    (
                        ENTRY_DB,
                        db_bytes.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(db_bytes.clone())),
                    ),
                ];
                if let Some(key_b64) = &bundle.device_key_b64 {
                    let key_bytes = base64::engine::general_purpose::STANDARD.decode(key_b64)?;
                    entries.push((
                        ENTRY_DEVICE_KEY,
                        key_bytes.len() as u64,
                        SegmentSource::Bytes(std::io::Cursor::new(key_bytes)),
                    ));
                }
                let mut out = create_file_0600(&tmp_v3)?;
                let mut stream = EntryStream::new(entries);
                write_backup_v3(
                    &mut out,
                    passphrase,
                    &bundle.created_at,
                    &bundle.site_id,
                    &mut stream,
                )?;
                std::fs::rename(&tmp_v3, backup_path)?;
                Ok(())
            })();
            migrated_to_v2 = migrated.is_ok();
        }
    } else if bundle.device_key_b64.is_some() {
        files_included.push("keys/device.key".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw);
    let sha256_hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let migration_note = if migrated_to_v2 {
        " Legacy v1 archive migrated in-place to streaming v3 (Argon2id + chunked ChaCha20-Poly1305)."
    } else if env_ver == 1 {
        " Legacy v1 archive restored (create a new backup with a 12+ character passphrase to upgrade to v3)."
    } else {
        ""
    };

    let message = if dry_run {
        format!(
            "[DRY-RUN] Verified v{env_ver} backup from {} (site `{}`) ready to restore {} SQLite bytes into {}.",
            bundle.created_at,
            bundle.site_id,
            db_bytes.len(),
            restore_target_dir.display()
        )
    } else {
        format!(
            "Restored v{env_ver} snapshot from {} (site `{}`) into {} (mode 0600).{migration_note} Restart opensolarpi to activate restored database.",
            bundle.created_at,
            bundle.site_id,
            restore_target_dir.display()
        )
    };

    Ok(BackupActionResult {
        ok: true,
        path: restore_target_dir.display().to_string(),
        size_bytes: raw.len() as u64,
        sha256_hex,
        files_included,
        message,
    })
}
