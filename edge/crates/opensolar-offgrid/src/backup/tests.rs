#[allow(unused_imports)]
use super::*;

#[test]
pub(super) fn encrypted_offline_backup_roundtrips_and_rejects_wrong_passphrase() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_bak_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let keys_dir = tmp.join("keys");
    std::fs::create_dir_all(&keys_dir).unwrap();
    write_file_0600(&keys_dir.join("device.key"), b"test-ed25519-key-material").unwrap();

    let storage = Storage::open(&tmp.join("test.db")).unwrap();
    let cfg = AppConfig::default();
    storage.save_config(&cfg).unwrap();

    // 4-char passphrase (and 11-char passphrase) MUST be rejected
    assert!(
        create_encrypted_backup(&storage, &tmp, &cfg, "1234").is_err(),
        "4-char passphrase must be rejected"
    );
    assert!(
        create_encrypted_backup(&storage, &tmp, &cfg, "11-char-pw!").is_err(),
        "11-char passphrase must be rejected"
    );

    let created =
        create_encrypted_backup(&storage, &tmp, &cfg, "cabin-secret-passphrase-42").unwrap();
    assert!(created.ok);
    let bak_path = PathBuf::from(&created.path);
    assert!(bak_path.exists());

    // Backup file MUST have 0600 permissions on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&bak_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "Backup file must be 0600, got {:o}", mode);
    }

    // Valid passphrase verifies cleanly
    let verified = verify_encrypted_backup(&bak_path, "cabin-secret-passphrase-42").unwrap();
    assert!(verified.ok);

    // Wrong passphrase fails verification
    assert!(verify_encrypted_backup(&bak_path, "wrong-passphrase-999").is_err());

    // Restore writes restored device.key with 0600 permissions
    let restore_dir = tmp.join("restored");
    let restored =
        restore_encrypted_backup(&bak_path, "cabin-secret-passphrase-42", &restore_dir, false)
            .unwrap();
    assert!(restored.ok);
    let restored_key = restore_dir.join("keys").join("device.key");
    assert!(restored_key.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let key_mode = std::fs::metadata(&restored_key)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            key_mode, 0o600,
            "Restored device.key must be 0600, got {:o}",
            key_mode
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn device_download_passphrase_is_stable_and_restores_with_blank() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_bak_dl_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // Stable per device: same data_dir derives the same passphrase.
    let p1 = device_download_passphrase(&tmp).unwrap();
    let p2 = device_download_passphrase(&tmp).unwrap();
    assert_eq!(p1, p2);
    assert_eq!(p1.len(), 64, "hex of a 32-byte wrapping key");
    assert!(
        p1.len() >= 12,
        "download passphrase must clear the 12-char minimum"
    );
    // Blank resolves to the device key; anything else passes through.
    assert_eq!(resolve_backup_passphrase("", &tmp).unwrap(), p1);
    assert_eq!(
        resolve_backup_passphrase("  ", &tmp).unwrap(),
        p1,
        "whitespace-only also means the device key"
    );
    assert_eq!(
        resolve_backup_passphrase("my-own-passphrase", &tmp).unwrap(),
        "my-own-passphrase"
    );

    // A backup created with the device key verifies + restores with a blank passphrase.
    let storage = Storage::open(&tmp.join("test.db")).unwrap();
    let cfg = AppConfig::default();
    storage.save_config(&cfg).unwrap();
    let created = create_encrypted_backup(&storage, &tmp, &cfg, &p1).unwrap();
    let bak_path = PathBuf::from(&created.path);
    let blank = resolve_backup_passphrase("", &tmp).unwrap();
    assert!(verify_encrypted_backup(&bak_path, &blank).is_ok());
    assert!(restore_encrypted_backup(&bak_path, &blank, &tmp.join("restored"), true).is_ok());

    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn restores_legacy_v1_backup_and_enforces_0600_temp_cleanup() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_bak_v1_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let storage = Storage::open(&tmp.join("test.db")).unwrap();
    let cfg = AppConfig::default();
    storage.save_config(&cfg).unwrap();

    // 1. Verify Storage::backup_to_file produces a 0600 temp DB inside a 0700 staging dir
    let staging = create_private_staging_dir(&tmp, ".tmp-staging-permcheck").unwrap();
    let temp_db = staging.join(".tmp-permcheck.db");
    storage.backup_to_file(&temp_db).unwrap();
    let db_bytes = std::fs::read(&temp_db).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir_mode = std::fs::metadata(&staging).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(&temp_db).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "Temp staging dir must be 0700");
        assert_eq!(file_mode, 0o600, "Temp plaintext DB must be 0600");
    }
    drop(TempCleanupGuard::new(staging.clone()));
    assert!(
        !staging.exists(),
        "TempCleanupGuard must remove staging dir on drop"
    );

    // 2. Synthesize an authentic legacy v1 `.ospbak` envelope (iterated SHA-256 + SHA-256-CTR + HMAC)
    let bundle = BackupBundlePlaintext {
        version: 1,
        created_at: Utc::now().to_rfc3339(),
        site_id: cfg.site_id.clone(),
        config_json: serde_json::to_string_pretty(&cfg).unwrap(),
        sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db_bytes),
        device_key_b64: Some(
            base64::engine::general_purpose::STANDARD.encode(b"legacy-v1-device-key"),
        ),
    };
    let pt = serde_json::to_vec(&bundle).unwrap();
    let salt = [0x42u8; 16];
    let nonce = [0x11u8; 16];
    let legacy_pass = "legacy-v1-strong-passphrase";
    let (enc_k, mac_k) = derive_keys_v1_legacy(legacy_pass, &salt);
    let ct = xor_keystream_v1_legacy(&enc_k, &nonce, &pt);
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&mac_k).unwrap();
    mac.update(&salt);
    mac.update(&nonce);
    mac.update(&ct);
    let tag = mac.finalize().into_bytes();

    let v1_env = EncryptedBackupEnvelope {
        magic: BACKUP_MAGIC.into(),
        version: 1,
        created_at: bundle.created_at.clone(),
        salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
        nonce_b64: base64::engine::general_purpose::STANDARD.encode(nonce),
        ciphertext_b64: base64::engine::general_purpose::STANDARD.encode(&ct),
        hmac_sha256_b64: base64::engine::general_purpose::STANDARD.encode(tag),
    };
    let v1_path = tmp.join("legacy-v1.ospbak");
    std::fs::write(&v1_path, serde_json::to_vec_pretty(&v1_env).unwrap()).unwrap();

    // Wrong passphrase still fails v1 verification
    assert!(verify_encrypted_backup(&v1_path, "wrong-passphrase").is_err());

    // Verify + restore of legacy v1 archive succeeds and migrates archive in-place to v2
    let ver = verify_encrypted_backup(&v1_path, legacy_pass).unwrap();
    assert!(ver.ok);
    assert!(ver.message.contains("legacy v1"));

    let restore_dir = tmp.join("restored_v1");
    let res = restore_encrypted_backup(&v1_path, legacy_pass, &restore_dir, false).unwrap();
    assert!(res.ok);
    assert!(restore_dir.join("opensolarpi.db").exists());
    assert_eq!(
        std::fs::read(restore_dir.join("keys").join("device.key")).unwrap(),
        b"legacy-v1-device-key"
    );
    // Archive should now be migrated to streaming v3
    assert!(is_v3_backup(&v1_path), "v1 archive must migrate to v3");
    assert!(verify_encrypted_backup(&v1_path, legacy_pass).is_ok());

    // 3. Failed backup (e.g., unreadable/missing device.key via directory at keys/device.key) leaves zero temp DBs
    let fail_dir = tmp.join("fail_data");
    std::fs::create_dir_all(fail_dir.join("keys").join("device.key")).unwrap(); // dir instead of file -> read error after VACUUM INTO
    assert!(
        create_encrypted_backup(&storage, &fail_dir, &cfg, "valid-passphrase-1234").is_err()
    );
    let backup_dir = resolve_backup_dir(&fail_dir, &cfg.offgrid.backup);
    let leftovers: Vec<_> = std::fs::read_dir(&backup_dir)
        .unwrap()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with(".tmp-")
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "Failed backup must leave zero .tmp-* files/dirs behind, found {:?}",
        leftovers
    );

    // 4. Startup stale temp cleanup removes simulated crash leftovers
    std::fs::write(backup_dir.join(".tmp-crash-leftover.db"), b"plaintext").unwrap();
    assert_eq!(
        cleanup_stale_backup_temps(&fail_dir, &cfg.offgrid.backup),
        1
    );
    assert!(!backup_dir.join(".tmp-crash-leftover.db").exists());

    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn v3_streaming_backup_multi_chunk_corrupt_and_truncated() {
    // Phase 1.2: >64 KiB payload spans multiple AEAD chunks;
    // corruption in any chunk and truncation must fail closed.
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_bak_v3_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 3 MiB deterministic pseudo-DB with a real SQLite header.
    let mut db = Vec::with_capacity(3 * 1024 * 1024);
    db.extend_from_slice(b"SQLite format 3\0");
    let mut x: u32 = 0x1234_5678;
    while db.len() < 3 * 1024 * 1024 {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        db.extend_from_slice(&x.to_le_bytes());
    }
    let config = b"{\"site_id\":\"v3-test\"}".to_vec();
    let entries: Vec<(u8, u64, SegmentSource)> = vec![
        (
            ENTRY_CONFIG,
            config.len() as u64,
            SegmentSource::Bytes(std::io::Cursor::new(config)),
        ),
        (
            ENTRY_DB,
            db.len() as u64,
            SegmentSource::Bytes(std::io::Cursor::new(db.clone())),
        ),
    ];
    let bak = tmp.join("big.ospbak");
    {
        let mut out = create_file_0600(&bak).unwrap();
        let mut stream = EntryStream::new(entries);
        let (size, _sha) = write_backup_v3(
            &mut out,
            "v3-streaming-passphrase",
            "2026-12-27T00:00:00Z",
            "v3-test",
            &mut stream,
        )
        .unwrap();
        assert!(size > 3 * 1024 * 1024);
    }
    assert!(is_v3_backup(&bak));
    assert!(verify_encrypted_backup(&bak, "v3-streaming-passphrase").is_ok());
    assert!(verify_encrypted_backup(&bak, "wrong-passphrase-999").is_err());

    let restore_dir = tmp.join("restored");
    restore_encrypted_backup(&bak, "v3-streaming-passphrase", &restore_dir, false).unwrap();
    assert_eq!(
        std::fs::read(restore_dir.join("opensolarpi.db")).unwrap(),
        db,
        "multi-chunk DB must roundtrip byte-for-byte"
    );

    // Corrupt one byte deep in the chunk stream -> AEAD/HMAC fail.
    let mut raw = std::fs::read(&bak).unwrap();
    let mid = raw.len() / 2;
    raw[mid] ^= 0xFF;
    let corrupt = tmp.join("corrupt.ospbak");
    std::fs::write(&corrupt, &raw).unwrap();
    assert!(
        verify_encrypted_backup(&corrupt, "v3-streaming-passphrase").is_err(),
        "corrupted chunk must fail verification"
    );
    assert!(
        restore_encrypted_backup(
            &corrupt,
            "v3-streaming-passphrase",
            &tmp.join("restored_corrupt"),
            false
        )
        .is_err(),
        "corrupted chunk must fail restore"
    );
    assert!(
        !tmp.join("restored_corrupt").join("opensolarpi.db").exists(),
        "failed restore must not commit a database"
    );

    // Truncated file -> fail closed.
    let truncated = tmp.join("truncated.ospbak");
    std::fs::write(&truncated, &raw[..raw.len() - 1000]).unwrap();
    assert!(verify_encrypted_backup(&truncated, "v3-streaming-passphrase").is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn restores_legacy_v2_json_envelope() {
    // v2 (JSON + base64) backups created before Phase 1.2 must
    // still verify/restore; new backups are streaming v3.
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_bak_v2_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = AppConfig::default();
    let mut db = b"SQLite format 3\0".to_vec();
    db.extend_from_slice(&[7u8; 4096]);
    let bundle = BackupBundlePlaintext {
        version: 2,
        created_at: Utc::now().to_rfc3339(),
        site_id: cfg.site_id.clone(),
        config_json: serde_json::to_string_pretty(&cfg).unwrap(),
        sqlite_db_b64: base64::engine::general_purpose::STANDARD.encode(&db),
        device_key_b64: None,
    };
    let bytes = encrypt_bundle_v2(&bundle, "v2-compat-passphrase").unwrap();
    let path = tmp.join("legacy-v2.ospbak");
    std::fs::write(&path, &bytes).unwrap();
    assert!(!is_v3_backup(&path));
    assert!(verify_encrypted_backup(&path, "v2-compat-passphrase").is_ok());
    let restore_dir = tmp.join("restored");
    restore_encrypted_backup(&path, "v2-compat-passphrase", &restore_dir, false).unwrap();
    assert_eq!(
        std::fs::read(restore_dir.join("opensolarpi.db")).unwrap(),
        db
    );
    let _ = std::fs::remove_dir_all(&tmp);
}
