#[allow(unused_imports)]
use super::*;

/// Creates a 100% offline, authenticated & encrypted disaster-recovery snapshot (`.ospbak`)
/// containing a live `VACUUM INTO` SQLite backup, `AppConfig`, and the Ed25519 `device.key`.
///
/// Uses Argon2id KDF + ChaCha20-Poly1305 AEAD + outer HMAC-SHA256 (Encrypt-then-MAC),
/// requires a >= 12-character passphrase, stages the plaintext SQLite snapshot inside a private
/// `0700` directory with `0600` file permissions guarded by an RAII cleanup guard, and writes
/// the final `.ospbak` file with `0600` permissions.
pub fn create_encrypted_backup(
    storage: &Storage,
    data_dir: &Path,
    cfg: &AppConfig,
    passphrase: &str,
) -> Result<BackupActionResult> {
    if passphrase.len() < MIN_BACKUP_PASSPHRASE_LEN {
        anyhow::bail!(
            "Backup passphrase must be at least {MIN_BACKUP_PASSPHRASE_LEN} characters long"
        );
    }

    let target_dir = resolve_backup_dir(data_dir, &cfg.offgrid.backup);
    std::fs::create_dir_all(&target_dir)?;
    let _ = cleanup_stale_backup_temps(data_dir, &cfg.offgrid.backup);

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let nonce_suffix: u32 = rand::random();
    let staging_dir = create_private_staging_dir(
        &target_dir,
        &format!(".tmp-staging-{stamp}-{nonce_suffix:08x}"),
    )?;
    let _staging_guard = TempCleanupGuard::new(staging_dir.clone());
    let tmp_db = staging_dir.join(format!(".tmp-{stamp}.db"));
    storage.backup_to_file(&tmp_db)?;

    // Phase 1.2 (audit 2.3): stream the DB file straight into the
    // chunked-AEAD v3 writer — no whole-DB read, no base64, no
    // whole-envelope buffer (old v2 peaked at ~9x DB size in RAM).
    let mut files_included = vec![
        "opensolarpi.db (VACUUM INTO)".to_string(),
        "app_config.json".to_string(),
    ];
    let config_json = serde_json::to_string_pretty(cfg)?.into_bytes();
    let db_file = std::fs::File::open(&tmp_db)?;
    let db_len = db_file.metadata()?.len();
    let mut entries: Vec<(u8, u64, SegmentSource)> = vec![
        (
            ENTRY_CONFIG,
            config_json.len() as u64,
            SegmentSource::Bytes(std::io::Cursor::new(config_json)),
        ),
        (ENTRY_DB, db_len, SegmentSource::File(db_file)),
    ];
    let key_path = data_dir.join("keys").join("device.key");
    if key_path.exists() {
        if !key_path.is_file() {
            anyhow::bail!("device.key exists but is not a regular file");
        }
        let key_file = std::fs::File::open(&key_path)?;
        let key_len = key_file.metadata()?.len();
        files_included.push("keys/device.key".into());
        entries.push((ENTRY_DEVICE_KEY, key_len, SegmentSource::File(key_file)));
    }

    let out_path = target_dir.join(format!(
        "opensolar-{}-{stamp}.ospbak",
        cfg.site_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            })
            .collect::<String>()
    ));
    // Write to a temp sibling, fsync, rename — a power cut mid-backup
    // never leaves a truncated .ospbak under the final name.
    let tmp_out = target_dir.join(format!(".tmp-backup-{stamp}-{nonce_suffix:08x}.ospbak"));
    let _tmp_out_guard = TempCleanupGuard::new(tmp_out.clone());
    let (size_bytes, sha256_hex) = {
        let mut out = create_file_0600(&tmp_out)?;
        let mut stream = EntryStream::new(entries);
        write_backup_v3(
            &mut out,
            passphrase,
            &now.to_rfc3339(),
            &cfg.site_id,
            &mut stream,
        )?
    };
    std::fs::rename(&tmp_out, &out_path)?;
    drop(_staging_guard);

    // Prune older snapshots beyond `keep_last`
    let inv = list_backups(data_dir, &cfg.offgrid.backup);
    if inv.backups.len() > cfg.offgrid.backup.keep_last.max(1) {
        for old in &inv.backups[cfg.offgrid.backup.keep_last.max(1)..] {
            let _ = std::fs::remove_file(&old.path);
        }
    }

    Ok(BackupActionResult {
        ok: true,
        path: out_path.display().to_string(),
        size_bytes,
        sha256_hex,
        files_included,
        message: format!(
            "Created Argon2id + ChaCha20-Poly1305 streaming v3 encrypted backup ({size_bytes} bytes, mode 0600) at {}",
            out_path.display()
        ),
    })
}
