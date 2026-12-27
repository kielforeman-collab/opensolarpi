#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn edge_auth_bootstrap_argon2_and_hmac_session_roundtrip() {
    let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();

    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr.setup_required().await);
    assert!(mgr.matches_bootstrap_token(mgr.bootstrap_token()));
    assert!(!mgr.matches_bootstrap_token("wrong-token"));

    // Reject short password
    assert!(mgr.set_password(&storage, "short").await.is_err());

    // Issue a session before password setup, then set password -> epoch rotates & invalidates old session
    let (pre_pw_tok, _) = mgr.issue_session_token().unwrap();
    assert!(mgr.verify_session_token(&pre_pw_tok));

    mgr.set_password(&storage, "OffGridSolar2026!")
        .await
        .unwrap();
    assert!(!mgr.setup_required().await);
    assert!(
        !mgr.verify_session_token(&pre_pw_tok),
        "Password change must revoke previously issued sessions via epoch rotation"
    );
    // Once admin password is set (and no env pin), on-disk bootstrap token retires
    assert!(
        !mgr.matches_bootstrap_token(mgr.bootstrap_token()),
        "Bootstrap token must expire after admin password setup"
    );
    assert!(mgr.verify_password_or_bootstrap("OffGridSolar2026!").await);
    assert!(!mgr.verify_password_or_bootstrap("WrongPassword123").await);

    // Issue and verify signed session token; reject tampered token; revoke jti immediately
    let (tok, _) = mgr.issue_session_token().unwrap();
    assert!(mgr.verify_session_token(&tok));
    assert!(!mgr.verify_session_token(&format!("{tok}tamper")));
    mgr.revoke_token(&storage, &tok);
    assert!(
        !mgr.verify_session_token(&tok),
        "Revoked jti must be rejected immediately"
    );

    // Restart EdgeAuthManager against same SQLite DB: revoked token must STAY revoked!
    let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(
        !mgr_restarted.verify_session_token(&tok),
        "Revoked jti must persist across Edge restart"
    );

    // X-Forwarded-For / X-Real-IP are ignored unless direct peer IP is in trusted_proxies
    let direct_peer: SocketAddr = "192.168.1.50:54321".parse().unwrap();
    let mut spoofed = HeaderMap::new();
    spoofed.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.99"));
    spoofed.insert("x-real-ip", HeaderValue::from_static("203.0.113.88"));
    assert_eq!(
        resolve_client_ip(direct_peer, &spoofed, &[]),
        "192.168.1.50",
        "Untrusted direct peer must NOT be able to spoof X-Forwarded-For"
    );
    let proxy_peer: SocketAddr = "127.0.0.1:40000".parse().unwrap();
    let trusted = vec!["127.0.0.1".parse::<IpAddr>().unwrap()];
    assert_eq!(
        resolve_client_ip(proxy_peer, &spoofed, &trusted),
        "203.0.113.99",
        "Configured trusted proxy peer should honor X-Forwarded-For"
    );

    // Rate limiter locks out after 5 failures
    let rl = AuthRateLimiter::default();
    for _ in 0..5 {
        assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_ok());
        rl.record_failure(&["ip:1.2.3.4", "edge:admin"]);
    }
    assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_err());
    rl.record_success(&["ip:1.2.3.4", "edge:admin"]);
    assert!(rl.check(&["ip:1.2.3.4", "edge:admin"]).is_ok());

    // Verify default-deny route policy
    assert!(is_public_route(&Method::GET, "/api/v1/health"));
    assert!(!is_public_route(&Method::GET, "/api/v1/metrics"));
    assert!(!is_public_route(&Method::PUT, "/api/v1/config"));
    assert!(!is_public_route(&Method::GET, "/api/v1/config"));
    assert!(!is_public_route(&Method::POST, "/api/v1/settings/write"));
    assert!(!is_public_route(&Method::POST, "/api/v1/sys/ota/apply"));
    // Google config (Settings) is admin-gated on every method.
    assert!(!is_public_route(&Method::GET, "/api/v1/auth/google/config"));
    assert!(!is_public_route(&Method::PUT, "/api/v1/auth/google/config"));
    assert!(!is_public_route(
        &Method::DELETE,
        "/api/v1/auth/google/config"
    ));
    // Panel firmware files: public GET for known variants only.
    assert!(is_public_route(
        &Method::GET,
        "/api/v1/firmware/slint-p4/manifest.json"
    ));
    assert!(is_public_route(
        &Method::GET,
        "/api/v1/firmware/crowpanel-s3/firmware.bin"
    ));
    assert!(!is_public_route(
        &Method::POST,
        "/api/v1/firmware/slint-p4/firmware.bin"
    ));
    assert!(!is_public_route(
        &Method::GET,
        "/api/v1/firmware/unknown/firmware.bin"
    ));
    assert!(!is_public_route(
        &Method::GET,
        "/api/v1/firmware/slint-p4/other.txt"
    ));
    assert!(!is_public_route(&Method::GET, "/api/v1/sys/ota/check"));
    assert!(!is_public_route(
        &Method::GET,
        "/api/v1/offgrid/backup/download"
    ));
    assert!(!is_public_route(
        &Method::POST,
        "/api/v1/sys/wifi/provision"
    ));
    assert!(!is_public_route(
        &Method::POST,
        "/api/v1/offgrid/ags/command"
    ));
    assert!(!is_public_route(&Method::GET, "/api/v1/ws/stream"));
    // TOTP enrolment/management is authenticated-only, never public.
    assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/setup"));
    assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/enable"));
    assert!(!is_public_route(&Method::POST, "/api/v1/auth/totp/disable"));
    // Recovery-code management is authenticated-only, never public.
    assert!(!is_public_route(
        &Method::GET,
        "/api/v1/auth/totp/recovery-codes"
    ));
    assert!(!is_public_route(
        &Method::POST,
        "/api/v1/auth/totp/recovery-codes/regenerate"
    ));
    assert!(!is_public_route(
        &Method::POST,
        "/api/v1/auth/totp/recovery-codes/revoke"
    ));

    // Verify strict CORS defaults
    assert!(is_allowed_default_origin("http://localhost:5173"));
    assert!(is_allowed_default_origin("http://opensolar.local:8080"));
    assert!(!is_allowed_default_origin("https://evil.example"));

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn local_setup_available_loopback_only_first_boot() {
    let dir = std::env::temp_dir().join(format!("osp_local_setup_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr.setup_required().await);

    // GUI-only first-boot setup: loopback / RFC1918 / link-local only,
    // never the public internet — and X-Forwarded-For must not be able
    // to spoof it from an untrusted peer.
    for ip in [
        "127.0.0.1",
        "::1",
        "192.168.1.50",
        "10.0.0.5",
        "172.16.0.9",
        "172.31.255.255",
        "169.254.10.20",
        "fe80::1",
    ] {
        assert!(
            is_loopback_or_private_ip(ip.parse().unwrap()),
            "{ip} must count as local"
        );
    }
    for ip in ["8.8.8.8", "203.0.113.99", "172.32.0.1", "1.1.1.1"] {
        assert!(
            !is_loopback_or_private_ip(ip.parse().unwrap()),
            "{ip} must NOT count as local"
        );
    }

    // Token-free local setup is available on first boot from direct loopback…
    let loopback: SocketAddr = "127.0.0.1:54321".parse().unwrap();
    let empty = HeaderMap::new();
    assert!(mgr.local_setup_available(loopback, &empty).await);
    // …but not from a public IP, even if it spoofs X-Forwarded-For…
    let public_peer: SocketAddr = "203.0.113.99:54321".parse().unwrap();
    let mut spoofed_local = HeaderMap::new();
    spoofed_local.insert("x-forwarded-for", HeaderValue::from_static("127.0.0.1"));
    assert!(!mgr.local_setup_available(public_peer, &spoofed_local).await);
    // …and a loopback/private peer carrying proxy forwarding headers when NOT in
    // OPENSOLAR_TRUSTED_PROXIES MUST fail closed (prevents public internet takeover
    // behind an unconfigured local Caddy/nginx/Docker reverse proxy).
    let mut proxied_public = HeaderMap::new();
    proxied_public.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.99"));
    assert!(
        !mgr.local_setup_available(loopback, &proxied_public).await,
        "Unconfigured reverse proxy on loopback forwarding X-Forwarded-For must fail closed"
    );
    let mut forwarded_hdr = HeaderMap::new();
    forwarded_hdr.insert("forwarded", HeaderValue::from_static("for=203.0.113.99"));
    assert!(
        !mgr.local_setup_available(loopback, &forwarded_hdr).await,
        "Unconfigured reverse proxy forwarding RFC 7239 Forwarded header must fail closed"
    );

    // Once the password is set, the local-setup window closes for good.
    mgr.set_password(&storage, "LocalSetupDone2026!")
        .await
        .unwrap();
    assert!(!mgr.local_setup_available(loopback, &empty).await);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn edge_totp_enrol_verify_enable_disable_and_persist() {
    let dir = std::env::temp_dir().join(format!("osp_totp_test_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    mgr.set_password(&storage, "TotpAdmin2026!").await.unwrap();
    assert!(!mgr.totp_enabled().await);
    assert!(!mgr.verify_totp_code("123456").await);

    // Confirm with no enrolment in progress is an error, not a silent no-op.
    assert!(mgr
        .confirm_totp_enrolment(&storage, "123456")
        .await
        .is_err());

    // Start enrolment: 32-char Base32 secret, otpauth URI, real QR SVG.
    let (secret, uri, qr_svg) = mgr.start_totp_enrolment().await.unwrap();
    assert_eq!(secret.len(), 32);
    assert!(uri.starts_with("otpauth://totp/OpenSolarPi:admin?secret="));
    assert!(uri.contains("&issuer=OpenSolarPi"));
    assert!(qr_svg.contains("<svg"));
    assert!(qr_svg.contains("</svg>"));

    // Wrong code must not enable; enrolment stays open for a retry.
    let step = (Utc::now().timestamp().max(0) as u64) / 30;
    let enrol_code = totp_code_for_step(&secret, step - 1).unwrap();
    let next_code = totp_code_for_step(&secret, step).unwrap();
    let mut wrong = enrol_code.as_bytes().to_vec();
    wrong[5] = if wrong[5] == b'0' { b'1' } else { b'0' };
    let wrong_code = String::from_utf8(wrong).unwrap();
    assert!(mgr
        .confirm_totp_enrolment(&storage, &wrong_code)
        .await
        .unwrap()
        .is_none());
    assert!(!mgr.totp_enabled().await);

    // Correct code enables and rotates session epoch; replaying the exact same step fails,
    // while the next step verifies cleanly.
    let (tok_before, _) = mgr.issue_session_token().unwrap();
    let recovery_codes = mgr
        .confirm_totp_enrolment(&storage, &enrol_code)
        .await
        .unwrap()
        .expect("Enabling TOTP must return the fresh recovery codes");
    assert_eq!(recovery_codes.len(), RECOVERY_CODE_COUNT);
    assert!(mgr.totp_enabled().await);
    assert!(!mgr.verify_session_token(&tok_before));
    assert!(
        !mgr.verify_totp_code(&enrol_code).await,
        "Replaying the TOTP code already used at enrolment must be rejected"
    );
    assert!(mgr.verify_totp_code(&next_code).await);
    assert!(
        !mgr.verify_totp_code(&next_code).await,
        "Replaying an already-consumed TOTP code at the same 30s step must be rejected"
    );
    assert!(!mgr.verify_totp_code(&wrong_code).await);
    assert!(!mgr.verify_totp_code("abcdef").await);

    // Attempting to re-enrol while TOTP is already active MUST be rejected so a stolen
    // session cannot silently overwrite the owner's 2FA secret without the password.
    assert!(
        mgr.start_totp_enrolment().await.is_err(),
        "Must refuse TOTP re-enrolment while 2FA is already enabled"
    );

    // Disable needs the real password: wrong password fails, right one works.
    assert!(mgr.disable_totp(&storage, "NotThePassword1").await.is_err());
    assert!(mgr.totp_enabled().await);
    mgr.disable_totp(&storage, "TotpAdmin2026!").await.unwrap();
    assert!(!mgr.totp_enabled().await);
    assert!(!mgr.verify_totp_code(&next_code).await);

    // Enabled state survives a restart via SQLite KV: re-enable, reload.
    let (secret3, _, _) = mgr.start_totp_enrolment().await.unwrap();
    let step3 = (Utc::now().timestamp().max(0) as u64) / 30;
    let code3 = totp_code_for_step(&secret3, step3).unwrap();
    let codes3 = mgr
        .confirm_totp_enrolment(&storage, &code3)
        .await
        .unwrap()
        .expect("Re-enabling TOTP must return recovery codes");
    assert_eq!(codes3.len(), RECOVERY_CODE_COUNT);
    // The encrypted secret (not plaintext) is what is stored now.
    let enc_kv = storage.load_kv(TOTP_SECRET_ENC_KV_KEY).unwrap().unwrap();
    assert!(enc_kv.starts_with("v2.aes-256-gcm."));
    assert!(!enc_kv.contains(&secret3));
    assert_eq!(
        storage
            .load_kv(TOTP_SECRET_KV_KEY)
            .unwrap()
            .unwrap_or_default(),
        "",
        "No plaintext TOTP secret may remain in the KV store"
    );
    // A recovery code from the fresh set satisfies 2FA once, then dies.
    assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);
    assert!(mgr.try_recovery_code(&storage, &codes3[0]).await);
    assert_eq!(
        mgr.recovery_codes_remaining().await,
        RECOVERY_CODE_COUNT - 1
    );
    assert!(!mgr.try_recovery_code(&storage, &codes3[0]).await);
    let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr_restarted.totp_enabled().await);
    assert!(mgr_restarted.verify_totp_code(&code3).await);

    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
pub(super) fn bootstrap_token_rotates_while_unclaimed_never_bricks() {
    let dir = std::env::temp_dir().join(format!("osp_boot_ttl_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();

    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    let tok = mgr.bootstrap_token().to_string();
    assert!(mgr.matches_bootstrap_token(&tok));

    // Backdate the persisted creation timestamp past the 24h
    // rotation interval (demo daemon left unclaimed): on restart
    // the token ROTATES — old copy dies, fresh token on disk
    // works, setup is not bricked.
    let expired_ts = Utc::now().timestamp() - (BOOTSTRAP_TOKEN_TTL_SECS + 3600);
    storage
        .save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &expired_ts.to_string())
        .unwrap();
    let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    let fresh = reloaded.bootstrap_token().to_string();
    assert_ne!(fresh, tok, "stale unclaimed bootstrap token must rotate");
    assert!(!reloaded.matches_bootstrap_token(&tok));
    assert!(reloaded.matches_bootstrap_token(&fresh));
    // Timestamp renewed: another restart keeps the fresh token.
    let again = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert_eq!(again.bootstrap_token(), fresh);
    assert!(again.matches_bootstrap_token(&fresh));

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn unclaimed_setup_never_expires_but_closes_once_owned() {
    let dir = std::env::temp_dir().join(format!("osp_unclaimed_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    // Device first booted long ago, never claimed.
    storage
        .save_kv(
            BOOTSTRAP_CREATED_AT_KV_KEY,
            &(Utc::now().timestamp() - 30 * 24 * 3600).to_string(),
        )
        .unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    let loopback: SocketAddr = "127.0.0.1:54321".parse().unwrap();
    let empty = HeaderMap::new();
    assert!(mgr.setup_required().await);
    assert!(
        mgr.local_setup_available(loopback, &empty).await,
        "token-free local setup must survive past 24h while unclaimed"
    );
    assert!(mgr.matches_bootstrap_token(mgr.bootstrap_token()));
    // Once an owner exists both paths close for good.
    mgr.set_password(&storage, "ClaimedAtLast2026!")
        .await
        .unwrap();
    assert!(!mgr.local_setup_available(loopback, &empty).await);
    assert!(!mgr.matches_bootstrap_token(mgr.bootstrap_token()));
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
pub(super) fn claim_source_tailnet_rules() {
    use EdgeAuthManager as A;
    // LAN always; public never.
    assert!(A::claim_source_allowed(true, false, true, None));
    assert!(!A::claim_source_allowed(false, false, false, None));
    assert!(!A::claim_source_allowed(false, false, false, Some(true)));
    // Tailnet, no owner login configured: claim while unclaimed
    // only — re-pair after claiming stays LAN/whois-gated.
    assert!(A::claim_source_allowed(false, true, false, None));
    assert!(!A::claim_source_allowed(false, true, true, None));
    // Owner login configured: whois verdict decides, both ways.
    assert!(A::claim_source_allowed(false, true, false, Some(true)));
    assert!(A::claim_source_allowed(false, true, true, Some(true)));
    assert!(!A::claim_source_allowed(false, true, false, Some(false)));
    assert!(!A::claim_source_allowed(false, true, true, Some(false)));
}
/// Phase 4 #22: recovery codes — generation, verification, single-use
/// invalidation, wrong-code rejection, revoke, and regenerate.
#[tokio::test]
pub(super) async fn totp_recovery_codes_generate_verify_single_use_and_reject_wrong() {
    let dir = std::env::temp_dir().join(format!("osp_recovery_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    mgr.set_password(&storage, "RecoveryAdmin2026!")
        .await
        .unwrap();

    // No recovery path before TOTP is on: codes cannot be used or listed.
    assert!(!mgr.try_recovery_code(&storage, "AAAA-BBBB-CCCC").await);
    assert_eq!(mgr.recovery_codes_remaining().await, 0);
    assert!(mgr.list_recovery_codes().await.is_empty());

    // Enable TOTP: a fresh set of 10 codes is minted with it.
    let (secret, _, _) = mgr.start_totp_enrolment().await.unwrap();
    let step = (Utc::now().timestamp().max(0) as u64) / 30;
    let code = totp_code_for_step(&secret, step).unwrap();
    let codes = mgr
        .confirm_totp_enrolment(&storage, &code)
        .await
        .unwrap()
        .expect("Enabling TOTP must return recovery codes");
    assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
    let mut unique: Vec<&String> = codes.iter().collect();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), RECOVERY_CODE_COUNT, "Codes must be unique");
    for c in &codes {
        assert_eq!(c.len(), 14, "Displayed as XXXX-XXXX-XXXX: {c}");
        assert_eq!(&c[4..5], "-");
        assert_eq!(&c[9..10], "-");
    }
    assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);

    // Only hashes are stored: the raw KV must not contain any raw code.
    let raw_kv = storage
        .load_kv(TOTP_RECOVERY_CODES_KV_KEY)
        .unwrap()
        .unwrap();
    for c in &codes {
        assert!(
            !raw_kv.contains(c.as_str()),
            "Raw code must never be stored"
        );
        assert!(
            !raw_kv.contains(&c.replace('-', "")),
            "Raw code must never be stored"
        );
    }
    // The list view exposes suffixes + used state, never hashes.
    let listed = mgr.list_recovery_codes().await;
    assert_eq!(listed.len(), RECOVERY_CODE_COUNT);
    assert!(listed.iter().all(|c| c.used_at.is_none()));
    assert_eq!(listed[0].suffix, codes[0][10..14].to_string());

    // Wrong / malformed codes are rejected and burn nothing.
    assert!(!mgr.try_recovery_code(&storage, "AAAA-BBBB-CCCC").await);
    assert!(!mgr.try_recovery_code(&storage, "123456").await);
    assert!(!mgr.try_recovery_code(&storage, "").await);
    assert!(!mgr.try_recovery_code(&storage, "XXXX-XXXX-XXXX").await);
    assert_eq!(mgr.recovery_codes_remaining().await, RECOVERY_CODE_COUNT);

    // A code verifies once — also in lowercase and without dashes —
    // and is then dead, even in its original display form.
    let first = codes[0].clone();
    assert!(
        mgr.try_recovery_code(&storage, &first.to_ascii_lowercase())
            .await
    );
    assert_eq!(
        mgr.recovery_codes_remaining().await,
        RECOVERY_CODE_COUNT - 1
    );
    assert!(!mgr.try_recovery_code(&storage, &first).await);
    assert!(
        !mgr.try_recovery_code(&storage, &first.replace('-', ""))
            .await
    );
    // Single-use survives a restart (persisted used_at).
    let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(!reloaded.try_recovery_code(&storage, &first).await);
    assert_eq!(
        reloaded.recovery_codes_remaining().await,
        RECOVERY_CODE_COUNT - 1
    );
    // A second, still-unused code works on the reloaded manager.
    assert!(reloaded.try_recovery_code(&storage, &codes[1]).await);

    // Revoke one code by id: it dies, the rest survive. Records are
    // stored in generation order, so list index i is codes[i].
    let listed = reloaded.list_recovery_codes().await;
    let victim_idx = listed
        .iter()
        .position(|c| c.used_at.is_none())
        .expect("an unused code must remain");
    let victim = listed[victim_idx].clone();
    let victim_code = codes[victim_idx].clone();
    assert!(reloaded
        .revoke_recovery_code(&storage, &victim.id)
        .await
        .unwrap());
    assert!(!reloaded
        .revoke_recovery_code(&storage, &victim.id)
        .await
        .unwrap());
    assert!(!reloaded.try_recovery_code(&storage, &victim_code).await);

    // Regenerate replaces the whole set: every old code dies, the new
    // set is fresh, and disabling TOTP wipes the codes entirely.
    let fresh = reloaded.generate_recovery_codes(&storage).await.unwrap();
    assert_eq!(fresh.len(), RECOVERY_CODE_COUNT);
    assert_eq!(
        reloaded.recovery_codes_remaining().await,
        RECOVERY_CODE_COUNT
    );
    for c in &codes {
        assert!(!reloaded.try_recovery_code(&storage, c).await);
    }
    assert!(reloaded.try_recovery_code(&storage, &fresh[0]).await);
    reloaded
        .disable_totp(&storage, "RecoveryAdmin2026!")
        .await
        .unwrap();
    assert_eq!(reloaded.recovery_codes_remaining().await, 0);
    assert!(reloaded.list_recovery_codes().await.is_empty());
    assert!(!reloaded.try_recovery_code(&storage, &fresh[1]).await);

    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 4 #22: the TOTP secret is encrypted at rest (round-trip,
/// tamper/wrong-key rejection) and a legacy plaintext secret stored by
/// an older build is migrated on startup without breaking the setup.
#[tokio::test]
pub(super) async fn totp_secret_encrypted_at_rest_and_legacy_plaintext_migrates() {
    // Round-trip + tamper resistance of the envelope itself.
    let wrap_key = [7u8; 32];
    let enc = encrypt_totp_secret(&wrap_key, "JBSWY3DPEHPK3PXP").unwrap();
    assert!(enc.starts_with("v2.aes-256-gcm."));
    assert!(!enc.contains("JBSWY3DPEHPK3PXP"));
    assert_eq!(
        decrypt_totp_secret(&wrap_key, &[9u8; 32], &enc).unwrap(),
        "JBSWY3DPEHPK3PXP"
    );
    // A fresh encryption of the same secret differs (random nonce).
    assert_ne!(
        enc,
        encrypt_totp_secret(&wrap_key, "JBSWY3DPEHPK3PXP").unwrap()
    );
    // Wrong key, tampered ciphertext, and unknown format all fail.
    assert!(decrypt_totp_secret(&[8u8; 32], &[9u8; 32], &enc).is_err());
    let mut tampered = enc.clone();
    tampered.push('A');
    assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], &tampered).is_err());
    assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], "JBSWY3DPEHPK3PXP").is_err());
    assert!(decrypt_totp_secret(&wrap_key, &[9u8; 32], "v1.!!!not-base64!!!").is_err());

    // Legacy migration: simulate an older build that stored the secret
    // in plaintext by writing the legacy KV entries directly.
    let dir = std::env::temp_dir().join(format!("osp_totp_migrate_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let secret = generate_totp_secret();
    storage.save_kv(TOTP_SECRET_KV_KEY, &secret).unwrap();
    storage.save_kv(TOTP_ENABLED_KV_KEY, "1").unwrap();

    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    // The working TOTP setup survives the migration untouched.
    assert!(mgr.totp_enabled().await);
    let step = (Utc::now().timestamp().max(0) as u64) / 30;
    let code = totp_code_for_step(&secret, step).unwrap();
    assert!(mgr.verify_totp_code(&code).await);
    // …and the plaintext is gone from the store, replaced by ciphertext.
    assert_eq!(
        storage
            .load_kv(TOTP_SECRET_KV_KEY)
            .unwrap()
            .unwrap_or_default(),
        "",
        "Legacy plaintext TOTP secret must be cleared on migration"
    );
    let enc_kv = storage.load_kv(TOTP_SECRET_ENC_KV_KEY).unwrap().unwrap();
    assert!(enc_kv.starts_with("v2.aes-256-gcm."));
    assert!(!enc_kv.contains(&secret));
    // A restart decrypts the migrated secret and TOTP keeps working.
    let mgr_restarted = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr_restarted.totp_enabled().await);
    let code2 =
        totp_code_for_step(&secret, (Utc::now().timestamp().max(0) as u64) / 30).unwrap();
    assert!(mgr_restarted.verify_totp_code(&code2).await);
    assert_eq!(
        storage
            .load_kv(TOTP_SECRET_KV_KEY)
            .unwrap()
            .unwrap_or_default(),
        "",
        "Plaintext must stay gone after a second startup"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
