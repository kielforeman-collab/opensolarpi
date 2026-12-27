#[allow(unused_imports)]
use super::*;

/// Builds a minimal POSIX ustar `.tar.gz` archive containing a single raw entry
/// (allowing arbitrary unsafe paths such as `../escape.txt`, `/tmp/abs`, or symlinks).
pub(super) fn craft_raw_tar_gz(entry_name: &str, typeflag: u8, payload: &[u8]) -> Vec<u8> {
    let mut header = [0u8; 512];
    let name_bytes = entry_name.as_bytes();
    header[..name_bytes.len().min(100)]
        .copy_from_slice(&name_bytes[..name_bytes.len().min(100)]);
    header[100..108].copy_from_slice(b"0000755\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_oct = format!("{:011o}\0", payload.len());
    header[124..136].copy_from_slice(size_oct.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    // Checksum field filled with spaces during checksum calculation
    header[148..156].copy_from_slice(b"        ");
    header[156] = typeflag;
    if typeflag == b'2' {
        // Symlink target
        header[157..167].copy_from_slice(b"/etc/hosts");
    }
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");

    let csum: u32 = header.iter().map(|&b| b as u32).sum();
    let csum_str = format!("{csum:06o}\0 ");
    header[148..156].copy_from_slice(csum_str.as_bytes());

    let mut tar_raw = Vec::new();
    tar_raw.extend_from_slice(&header);
    tar_raw.extend_from_slice(payload);
    let rem = payload.len() % 512;
    if rem != 0 {
        tar_raw.resize(tar_raw.len() + (512 - rem), 0);
    }
    // Two 512-byte EOF blocks
    tar_raw.resize(tar_raw.len() + 1024, 0);

    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&tar_raw).unwrap();
    enc.finish().unwrap()
}
#[tokio::test]
pub(super) async fn mldsa87_signed_ota_downloads_verifies_sha256_installs_binary_and_rolls_back() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_test_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let signing_key = OtaSigningKey::generate();
    let pub_hex = mldsa87_public_key_hex(&signing_key);
    let offline_opts = OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };

    // Install v0.4.0 first so rollback has a signed previous slot
    let payload_v1 = b"#!/bin/sh\necho opensolarpi-0.4.0\n";
    let f_v1 = tmp.join("opensolarpi-0.4.0-arm64");
    std::fs::write(&f_v1, payload_v1).unwrap();
    let mut m1 = OtaReleaseManifest {
        version: "0.4.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", f_v1.display()),
        sha256_hex: sha256_hex(payload_v1),
        released_at: Utc::now().to_rfc3339(),
        release_notes: "v0.4.0".into(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut m1, &signing_key);

    let r1 = apply_signed_ota_update_with_options(&tmp, &m1, Some(&pub_hex), &offline_opts)
        .await
        .unwrap();
    assert!(r1.ok);
    assert_eq!(r1.active_version, "0.4.0");
    confirm_ota_boot_health(&tmp).unwrap();

    // Install v0.5.0 on top
    let payload_v2 = b"#!/bin/sh\necho opensolarpi-0.5.0\n";
    let f_v2 = tmp.join("opensolarpi-0.5.0-arm64");
    std::fs::write(&f_v2, payload_v2).unwrap();
    let mut m2 = OtaReleaseManifest {
        version: "0.5.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", f_v2.display()),
        sha256_hex: sha256_hex(payload_v2),
        released_at: Utc::now().to_rfc3339(),
        release_notes: "v0.5.0".into(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut m2, &signing_key);

    let r2 = apply_signed_ota_update_with_options(&tmp, &m2, Some(&pub_hex), &offline_opts)
        .await
        .unwrap();
    assert_eq!(r2.active_version, "0.5.0");
    assert_eq!(r2.previous_version.as_deref(), Some("0.4.0"));

    // Rollback without signing key must fail closed
    assert!(rollback_ota_version(&tmp, None).is_err());

    // Rollback with wrong key must fail
    let wrong_key = OtaSigningKey::generate();
    let wrong_hex = mldsa87_public_key_hex(&wrong_key);
    assert!(rollback_ota_version(&tmp, Some(&wrong_hex)).is_err());

    // Boot watchdog rollback after timeout restores verified v0.4.0
    let rolled = enforce_ota_boot_watchdog(
        &tmp,
        60,
        Some(&pub_hex),
        Utc::now() + chrono::Duration::seconds(120),
    )
    .unwrap()
    .expect("Watchdog should have triggered rollback");
    assert_eq!(rolled.active_version, "0.4.0");

    let _ = std::fs::remove_dir_all(&tmp);
}
#[tokio::test]
pub(super) async fn ota_rejects_tar_slip_absolute_path_and_symlink_entries() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_tarslip_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let signing_key = OtaSigningKey::generate();
    let pub_hex = mldsa87_public_key_hex(&signing_key);
    let opts = OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };

    let cases = [
        ("traversal.tar.gz", "../escape.txt", b'0'),
        ("absolute.tar.gz", "/tmp/evil_abs.txt", b'0'),
        ("symlink.tar.gz", "link_out", b'2'),
    ];

    for (idx, (fname, entry_name, typeflag)) in cases.iter().enumerate() {
        let gz = craft_raw_tar_gz(entry_name, *typeflag, b"evil");
        let archive_path = tmp.join(fname);
        std::fs::write(&archive_path, &gz).unwrap();

        let mut manifest = OtaReleaseManifest {
            version: format!("1.0.{idx}"),
            channel: "stable".into(),
            artifact_url: format!("file://{}", archive_path.display()),
            sha256_hex: sha256_hex(&gz),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut manifest, &signing_key);

        let res =
            apply_signed_ota_update_with_options(&tmp, &manifest, Some(&pub_hex), &opts).await;
        assert!(
            res.is_err(),
            "Expected tar-slip / unsafe archive `{entry_name}` to be rejected"
        );
    }

    // Verify valid clean tar.gz succeeds
    let clean_gz = craft_raw_tar_gz("bin/opensolarpi", b'0', b"clean-binary");
    let clean_path = tmp.join("clean.tar.gz");
    std::fs::write(&clean_path, &clean_gz).unwrap();
    let mut clean_m = OtaReleaseManifest {
        version: "1.1.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", clean_path.display()),
        sha256_hex: sha256_hex(&clean_gz),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut clean_m, &signing_key);
    let ok = apply_signed_ota_update_with_options(&tmp, &clean_m, Some(&pub_hex), &opts)
        .await
        .unwrap();
    assert_eq!(ok.active_version, "1.1.0");

    let _ = std::fs::remove_dir_all(&tmp);
}
#[tokio::test]
pub(super) async fn ota_rejects_oversized_download_non_https_and_invalid_semver() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_limits_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let signing_key = OtaSigningKey::generate();
    let pub_hex = mldsa87_public_key_hex(&signing_key);

    // 1. Oversized download rejected
    let big = vec![0x42u8; 2048];
    let big_file = tmp.join("big.bin");
    std::fs::write(&big_file, &big).unwrap();
    let mut big_m = OtaReleaseManifest {
        version: "2.0.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", big_file.display()),
        sha256_hex: sha256_hex(&big),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut big_m, &signing_key);

    let small_cap_opts = OtaApplyOptions {
        allow_offline_file: true,
        max_download_bytes: 1024,
        ..Default::default()
    };
    assert!(
        apply_signed_ota_update_with_options(&tmp, &big_m, Some(&pub_hex), &small_cap_opts)
            .await
            .is_err(),
        "Oversized OTA artifact must be rejected"
    );

    // 2. file:// rejected when allow_offline_file is false (default)
    assert!(
        apply_signed_ota_update(&tmp, &big_m, Some(&pub_hex))
            .await
            .is_err(),
        "file:// must be rejected unless explicit offline flag is set"
    );

    // 3. Plaintext http:// rejected
    let mut http_m = big_m.clone();
    http_m.artifact_url = "http://releases.example.com/opensolarpi".into();
    sign_ota_manifest(&mut http_m, &signing_key);
    assert!(
        apply_signed_ota_update(&tmp, &http_m, Some(&pub_hex))
            .await
            .is_err(),
        "Plaintext http:// OTA URL must be rejected"
    );

    // 4. Invalid semver rejected
    let mut bad_ver = big_m.clone();
    bad_ver.version = "not-a-semver".into();
    sign_ota_manifest(&mut bad_ver, &signing_key);
    assert!(
        apply_signed_ota_update_with_options(&tmp, &bad_ver, Some(&pub_hex), &small_cap_opts)
            .await
            .is_err(),
        "Non-semver version string must be rejected"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
#[tokio::test]
pub(super) async fn ota_rejects_corrupted_artifact_tampered_url_and_tampered_rollback_slot() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_neg_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let signing_key = OtaSigningKey::generate();
    let pub_hex = mldsa87_public_key_hex(&signing_key);
    let opts = OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };

    // 1. Corrupted artifact bytes -> SHA-256 verification must fail
    let good_payload = b"#!/bin/sh\necho v1\n";
    let corrupted_file = tmp.join("corrupted.bin");
    std::fs::write(&corrupted_file, b"#!/bin/sh\necho EVIL_TAMPERED\n").unwrap();
    let mut corrupt_m = OtaReleaseManifest {
        version: "3.0.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", corrupted_file.display()),
        sha256_hex: sha256_hex(good_payload),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut corrupt_m, &signing_key);
    let err_sha = apply_signed_ota_update_with_options(&tmp, &corrupt_m, Some(&pub_hex), &opts)
        .await
        .expect_err("Corrupted artifact must fail SHA-256 verification");
    assert!(
        err_sha.to_string().contains("SHA-256 mismatch"),
        "Unexpected error: {err_sha}"
    );

    // 2. Tampered artifact_url after signing -> ML-DSA-87 signature verification must fail
    let valid_file = tmp.join("valid-v1.bin");
    std::fs::write(&valid_file, good_payload).unwrap();
    let mut tampered_url_m = OtaReleaseManifest {
        version: "3.1.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", valid_file.display()),
        sha256_hex: sha256_hex(good_payload),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut tampered_url_m, &signing_key);
    tampered_url_m.artifact_url = format!("file://{}", corrupted_file.display());
    let err_sig =
        apply_signed_ota_update_with_options(&tmp, &tampered_url_m, Some(&pub_hex), &opts)
            .await
            .expect_err("Tampered artifact_url must fail ML-DSA-87 signature verification");
    assert!(
        err_sig.to_string().to_lowercase().contains("signature"),
        "Unexpected error: {err_sig}"
    );

    // 3. Install valid v3.1.0 (tar.gz) then v3.2.0 (binary), tamper with extracted file in v3.1.0 -> rollback must fail
    let gz_v1 = craft_raw_tar_gz("bin/opensolarpi", b'0', b"clean-v310");
    let gz_path = tmp.join("v310.tar.gz");
    std::fs::write(&gz_path, &gz_v1).unwrap();
    let mut m1 = OtaReleaseManifest {
        version: "3.1.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", gz_path.display()),
        sha256_hex: sha256_hex(&gz_v1),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut m1, &signing_key);
    apply_signed_ota_update_with_options(&tmp, &m1, Some(&pub_hex), &opts)
        .await
        .unwrap();
    confirm_ota_boot_health(&tmp).unwrap();

    let bin_v2 = b"#!/bin/sh\necho v320\n";
    let bin_v2_path = tmp.join("v320.bin");
    std::fs::write(&bin_v2_path, bin_v2).unwrap();
    let mut m2 = OtaReleaseManifest {
        version: "3.2.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", bin_v2_path.display()),
        sha256_hex: sha256_hex(bin_v2),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut m2, &signing_key);
    apply_signed_ota_update_with_options(&tmp, &m2, Some(&pub_hex), &opts)
        .await
        .unwrap();

    // Tamper with the extracted binary inside the previous slot (3.1.0)
    let prev_extracted = resolve_ota_root(&tmp).join("3.1.0/bin/opensolarpi");
    std::fs::write(&prev_extracted, b"backdoored-binary").unwrap();
    let rb_err = rollback_ota_version(&tmp, Some(&pub_hex))
        .expect_err("Rollback must fail when previous slot extracted binary is tampered");
    assert!(
        rb_err.to_string().contains("integrity check"),
        "Unexpected rollback error: {rb_err}"
    );

    // Restore extracted file -> rollback succeeds; then install v3.3.0 and tamper single-binary slot 3.2.0
    std::fs::write(&prev_extracted, b"clean-v310").unwrap();
    assert_eq!(
        rollback_ota_version(&tmp, Some(&pub_hex))
            .unwrap()
            .active_version,
        "3.1.0"
    );
    // Previous slot is now single-binary 3.2.0; tamper with its binary and verify rollback refuses
    let prev_bin = resolve_ota_root(&tmp).join("3.2.0/opensolarpi");
    std::fs::write(&prev_bin, b"corrupted-320").unwrap();
    let rb_bin_err = rollback_ota_version(&tmp, Some(&pub_hex))
        .expect_err("Rollback must fail when previous single-binary slot is tampered");
    assert!(
        rb_bin_err.to_string().contains("SHA-256 mismatch"),
        "Unexpected rollback binary error: {rb_bin_err}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn mldsa87_sizes_match_fips_204() {
    let (sk, pub_hex) = generate_mldsa87_keypair();
    assert_eq!(pub_hex.len(), MLDSA87_PUBLIC_KEY_HEX_CHARS);
    assert_eq!(
        sk.verifying_key().to_bytes().len(),
        MLDSA87_PUBLIC_KEY_BYTES
    );
    let sig = sk.sign(b"probe");
    assert_eq!(sig.to_bytes().len(), MLDSA87_SIGNATURE_BYTES);
}
#[test]
pub(super) fn mldsa87_verify_accepts_valid_and_rejects_tampered_unsigned_and_wrong_key() {
    let (sk, pub_hex) = generate_mldsa87_keypair();
    let mut m = OtaReleaseManifest {
        version: "9.9.9".into(),
        channel: "stable".into(),
        artifact_url: "https://releases.example.com/opensolarpi-9.9.9-arm64.tar.gz".into(),
        sha256_hex: "ab".repeat(32),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    // Unsigned manifest must be rejected
    assert!(verify_ota_manifest_signature(&m, &pub_hex).is_err());
    // Valid ML-DSA-87 signature accepted
    sign_ota_manifest(&mut m, &sk);
    assert!(verify_ota_manifest_signature(&m, &pub_hex).is_ok());
    // Tampered payload (version) must fail
    let mut tampered = m.clone();
    tampered.version = "9.9.8".into();
    assert!(verify_ota_manifest_signature(&tampered, &pub_hex).is_err());
    // Wrong key must fail
    let (_, other_hex) = generate_mldsa87_keypair();
    assert!(verify_ota_manifest_signature(&m, &other_hex).is_err());
    // Malformed keys must fail (old 64-char Ed25519 length is not a key anymore)
    assert!(verify_ota_manifest_signature(&m, "deadbeef").is_err());
    assert!(verify_ota_manifest_signature(&m, &"ab".repeat(32)).is_err());
}
#[test]
pub(super) fn mldsa87_detached_signature_round_trips_and_rejects_tampering() {
    let (sk, pub_hex) = generate_mldsa87_keypair();
    let bytes = b"fake-tarball-bytes";
    let sig = sign_bytes_detached(&sk, bytes);
    assert!(verify_bytes_detached(&pub_hex, bytes, &sig).is_ok());
    assert!(verify_bytes_detached(&pub_hex, b"tampered", &sig).is_err());
    let (_, other_hex) = generate_mldsa87_keypair();
    assert!(verify_bytes_detached(&other_hex, bytes, &sig).is_err());
}
#[tokio::test]
pub(super) async fn ota_apply_fails_closed_without_configured_mldsa87_key() {
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_nokey_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let (sk, _) = generate_mldsa87_keypair();
    let payload = b"#!/bin/sh\necho v1\n";
    let f = tmp.join("v1.bin");
    std::fs::write(&f, payload).unwrap();
    let mut m = OtaReleaseManifest {
        version: "9.0.0".into(),
        channel: "stable".into(),
        artifact_url: format!("file://{}", f.display()),
        sha256_hex: sha256_hex(payload),
        released_at: Utc::now().to_rfc3339(),
        release_notes: String::new(),
        signature_b64: String::new(),
        arch: String::new(),
    };
    sign_ota_manifest(&mut m, &sk);
    let opts = OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };
    // Unset key: fail closed even though the manifest is validly signed
    let err = apply_signed_ota_update_with_options(&tmp, &m, None, &opts)
        .await
        .expect_err("apply without a configured key must fail closed");
    assert!(err.to_string().contains("not configured"));
    // Empty key: same fail-closed path
    let err = apply_signed_ota_update_with_options(&tmp, &m, Some(""), &opts)
        .await
        .expect_err("apply with an empty key must fail closed");
    assert!(err.to_string().contains("not configured"));
    let _ = std::fs::remove_dir_all(&tmp);
}
#[test]
pub(super) fn ota_state_corrupt_or_truncated_refuses_and_atomic_save_leaves_no_temp() {
    // Phase 1.2: power-cut/torn ota-state.json must fail closed
    // (never silently reset), and atomic saves leave no temp.
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_state_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let root = resolve_ota_root(&tmp);
    let meta = load_or_init_meta(&root).unwrap();
    save_meta(&root, &meta).unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "atomic save left temp files: {leftovers:?}"
    );

    // Truncated (torn write) state -> refuse.
    let state_path = root.join("ota-state.json");
    let raw = std::fs::read(&state_path).unwrap();
    std::fs::write(&state_path, &raw[..raw.len() / 2]).unwrap();
    let err = load_or_init_meta(&root).expect_err("truncated state must refuse");
    assert!(err.to_string().contains("Corrupt OTA state"), "{err}");

    // Garbage state -> refuse.
    std::fs::write(&state_path, b"not json at all").unwrap();
    assert!(load_or_init_meta(&root).is_err());
    let _ = std::fs::remove_dir_all(&tmp);
}
#[tokio::test]
pub(super) async fn ota_fetch_to_file_streams_hashes_and_caps() {
    // Phase 1.2: artifact fetch streams to disk with hash + cap;
    // oversized/truncated sources fail and remove the partial.
    let tmp = std::env::temp_dir().join(format!(
        "opensolar_ota_fetch_{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let payload = vec![0xABu8; 2 * 1024 * 1024];
    let src = tmp.join("artifact.bin");
    std::fs::write(&src, &payload).unwrap();
    let url = format!("file://{}", src.display());
    let dest = tmp.join("staged.part");
    let opts = OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };
    let (len, sha) = fetch_artifact_to_file(&url, &opts, &dest).await.unwrap();
    assert_eq!(len, payload.len() as u64);
    assert_eq!(sha, sha256_hex(&payload));
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    // Cap below payload size -> error, partial removed.
    let capped = OtaApplyOptions {
        allow_offline_file: true,
        max_download_bytes: 1024,
        ..Default::default()
    };
    let dest2 = tmp.join("staged2.part");
    assert!(fetch_artifact_to_file(&url, &capped, &dest2).await.is_err());
    assert!(!dest2.exists(), "partial artifact must be removed");

    // Missing source (truncated/absent download) -> error.
    let missing = format!("file://{}", tmp.join("nope.bin").display());
    assert!(fetch_artifact_to_file(&missing, &opts, &dest2)
        .await
        .is_err());
    assert!(!dest2.exists());
    let _ = std::fs::remove_dir_all(&tmp);
}
