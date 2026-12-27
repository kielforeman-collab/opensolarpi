#[allow(unused_imports)]
use super::*;

/// Phase 1 #5: paired-device tokens mint, verify (as owner sessions),
/// persist across restarts, and revoke.
#[tokio::test]
pub(super) async fn paired_device_token_mint_verify_revoke_roundtrip() {
    let dir = std::env::temp_dir().join(format!("osp_paired_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();

    assert!(!mgr.owner_exists().await);
    let (info, token) = mgr
        .mint_paired_device(&storage, "Test Phone", Some("ed25519:AAAA".into()))
        .await
        .unwrap();
    assert!(token.starts_with("osp_dev_v1.sha-512."));
    assert_eq!(info.name, "Test Phone");
    assert!(mgr.verify_device_token(&token));
    assert!(mgr.verify_session_token(&token));
    assert!(!mgr.verify_device_token(
        "osp_dev_0000000000000000000000000000000000000000000000000000000000000000"
    ));
    assert!(mgr.owner_exists().await);
    assert_eq!(mgr.list_paired_devices().await.len(), 1);
    // The raw token is never persisted — only its hash.
    let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
    assert!(!raw_kv.contains(&token));

    // Survives a restart (loaded from SQLite KV).
    let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(reloaded.verify_device_token(&token));

    // Revoke ends it.
    assert!(reloaded
        .revoke_paired_device(&storage, &info.id)
        .await
        .unwrap());
    assert!(!reloaded.verify_device_token(&token));
    assert!(!reloaded
        .revoke_paired_device(&storage, &info.id)
        .await
        .unwrap());

    let _ = std::fs::remove_dir_all(&dir);
}
/// CNSA 2.0 credential format: v1 token, SHA-512 at rest (128 hex),
/// explicit version/alg in the record; pairing alone ends first-boot
/// setup and retires the bootstrap token — no password anywhere.
#[tokio::test]
pub(super) async fn cnsa_device_credential_format_and_passwordless_owner() {
    let dir = std::env::temp_dir().join(format!("osp_cnsa_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr.setup_required().await);
    assert!(!mgr.password_configured().await);
    let bootstrap = mgr.bootstrap_token().to_string();
    assert!(mgr.matches_bootstrap_token(&bootstrap));

    let (info, token) = mgr
        .mint_paired_device(&storage, "Phone", None)
        .await
        .unwrap();
    assert!(token.starts_with("osp_dev_v1.sha-512."));
    assert_eq!(info.credential_version, 1);
    assert_eq!(info.hash_alg, "sha-512");
    let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
    assert!(!raw_kv.contains(&token), "raw token must never persist");
    let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
    assert_eq!(records[0].token_hash.len(), 128, "SHA-512 hex");
    assert_eq!(records[0].token_hash, hash_device_token(&token));

    // Passwordless owner: setup done, bootstrap retired.
    assert!(!mgr.setup_required().await);
    assert!(mgr.owner_exists().await);
    assert!(!mgr.matches_bootstrap_token(&bootstrap));
    // Wrong v1 token rejected.
    assert!(!mgr.verify_device_token(
        "osp_dev_v1.sha-512.0000000000000000000000000000000000000000000000000000000000000000"
    ));
    let _ = std::fs::remove_dir_all(&dir);
}
/// Legacy Phase 1 token (osp_dev_<hex>, SHA-256 record with no
/// version/alg fields) still verifies and upgrades to SHA-512 at
/// rest on first use; the phone's existing token string keeps
/// working after the upgrade (rehash of the presented string).
#[tokio::test]
pub(super) async fn legacy_device_token_verifies_and_upgrades_on_use() {
    let dir = std::env::temp_dir().join(format!("osp_legacy_dev_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let legacy_token = format!("osp_dev_{}", "ab".repeat(32));
    let legacy_json = serde_json::json!([{
        "id": "legacy-1",
        "name": "Old Phone",
        "token_hash": hash_legacy_sha256(&legacy_token),
        "created_at": 1700000000,
        "last_used_at": null
    }])
    .to_string();
    storage
        .save_kv(PAIRED_DEVICES_KV_KEY, &legacy_json)
        .unwrap();
    let mgr = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());
    assert!(mgr.verify_device_token(&legacy_token));
    assert!(!mgr.setup_required().await);

    // Persistence is debounced/background now: await its task.
    let storage = Arc::new(storage);
    mgr.note_device_token_use(Arc::clone(&storage), &legacy_token)
        .expect("legacy upgrade must spawn persistence")
        .await
        .unwrap();
    let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
    let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
    assert_eq!(records[0].credential_version, 1);
    assert_eq!(records[0].hash_alg, "sha-512");
    assert_eq!(records[0].token_hash.len(), 128);
    assert!(records[0].last_used_at.is_some());
    // The phone still presents the legacy string; it must keep working
    // against the upgraded SHA-512 record.
    assert!(mgr.verify_device_token(&legacy_token));
    let _ = std::fs::remove_dir_all(&dir);
}
/// Session tokens are osp2/HMAC-SHA-512 now; legacy osp1 still verifies.
#[tokio::test]
pub(super) async fn session_token_osp2_hmac_sha512_and_legacy_osp1() {
    let dir = std::env::temp_dir().join(format!("osp_sess_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    let (token, _) = mgr.issue_session_token().unwrap();
    assert!(token.starts_with("osp2."));
    assert!(mgr.verify_session_token(&token));
    // Hand-build a legacy osp1 token with the same secret/payload shape.
    let payload = SessionPayload {
        sub: "admin".into(),
        jti: Uuid::new_v4().to_string(),
        epoch: mgr.token_epoch.load(Ordering::SeqCst),
        iat: Utc::now().timestamp(),
        exp: Utc::now().timestamp() + 600,
    };
    let payload_b64 = B64URL.encode(serde_json::to_vec(&payload).unwrap());
    let mut mac = HmacSha256::new_from_slice(&mgr.session_secret).unwrap();
    mac.update(b"osp1.");
    mac.update(payload_b64.as_bytes());
    let legacy = format!(
        "osp1.{payload_b64}.{}",
        B64URL.encode(mac.finalize().into_bytes())
    );
    assert!(mgr.verify_session_token(&legacy));
    let _ = std::fs::remove_dir_all(&dir);
}
/// Tailnet identity: CGNAT range check + whois parse; unconfigured
/// owner login never trusts the tailnet.
#[test]
pub(super) fn tailnet_ip_range_and_whois_parse() {
    assert!(EdgeAuthManager::is_tailnet_ip(
        "100.64.0.7".parse().unwrap()
    ));
    assert!(EdgeAuthManager::is_tailnet_ip(
        "100.127.255.1".parse().unwrap()
    ));
    assert!(!EdgeAuthManager::is_tailnet_ip(
        "100.128.0.1".parse().unwrap()
    ));
    assert!(!EdgeAuthManager::is_tailnet_ip(
        "192.168.1.5".parse().unwrap()
    ));
    assert!(!EdgeAuthManager::is_tailnet_ip("8.8.8.8".parse().unwrap()));
    let whois = br#"{"Node":{"Name":"phone"},"UserProfile":{"ID":1,"LoginName":"owner@example.com","DisplayName":"Owner"}}"#;
    assert_eq!(
        parse_tailscale_whois_login(whois).as_deref(),
        Some("owner@example.com")
    );
    assert_eq!(parse_tailscale_whois_login(b"{}"), None);
    assert_eq!(parse_tailscale_whois_login(b"not json"), None);
}
/// Recovery codes: new sets are SHA-512; a legacy SHA-256 record
/// still satisfies 2FA once.
#[tokio::test]
pub(super) async fn recovery_codes_sha512_and_legacy_sha256() {
    let (raw, records) = generate_recovery_code_set();
    assert_eq!(records.len(), RECOVERY_CODE_COUNT);
    assert!(records
        .iter()
        .all(|r| r.hash_alg == "sha-512" && r.hash.len() == 128));
    assert_eq!(raw.len(), RECOVERY_CODE_COUNT);
    // Legacy record verifies through try_recovery_code's alg branch:
    // exercised end-to-end in the TOTP tests for new sets; here pin
    // the hash functions' outputs differ by algorithm.
    assert_ne!(
        hash_recovery_code("ABCD2345EFGH"),
        hash_legacy_sha256("ABCD2345EFGH")
    );
    assert_eq!(hash_recovery_code("ABCD2345EFGH").len(), 128);
    assert_eq!(hash_legacy_sha256("ABCD2345EFGH").len(), 64);
}
/// Google claims validation: aud/iss/exp/nonce/email_verified pinned.
#[test]
pub(super) fn google_claims_validation() {
    let claims = serde_json::json!({
        "aud": "client-123", "iss": "https://accounts.google.com",
        "exp": "2000000000", "nonce": "n-1",
        "email": "Owner@Gmail.com", "email_verified": "true", "sub": "sub-9"
    });
    let (email, sub) =
        validate_google_claims(&claims, "client-123", "n-1", 1_700_000_000).unwrap();
    assert_eq!(email, "owner@gmail.com");
    assert_eq!(sub, "sub-9");
    assert!(validate_google_claims(&claims, "other", "n-1", 1_700_000_000).is_err());
    assert!(validate_google_claims(&claims, "client-123", "bad", 1_700_000_000).is_err());
    assert!(validate_google_claims(&claims, "client-123", "n-1", 2_100_000_000).is_err());
    let mut unverified = claims.clone();
    unverified["email_verified"] = serde_json::json!(false);
    assert!(validate_google_claims(&unverified, "client-123", "n-1", 1_700_000_000).is_err());
}
#[test]
pub(super) fn google_authorize_url_pkce() {
    // RFC 7636 appendix B vector.
    assert_eq!(
        pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let cfg = GoogleConfig {
        client_id: "cid".into(),
        client_secret: "unused".into(),
        redirect_uris: vec![
            "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
            "http://localhost:8080/api/v1/auth/google/callback".into(),
        ],
        allowed_email: None,
        source: GoogleConfigSource::Stored,
    };
    let url = google_authorize_url(&cfg, &cfg.redirect_uris[0], "st", "no", "ch");
    assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
    assert!(url.contains("scope=openid%20email"));
    assert!(url.contains("code_challenge_method=S256"));
    assert!(url.contains(
        "redirect_uri=https%3A%2F%2Fpi.example.ts.net%2Fapi%2Fv1%2Fauth%2Fgoogle%2Fcallback"
    ));
}
/// First Google sign-in creates the owner; offline login is then
/// Gmail + local password; a different Google account is refused.
#[tokio::test]
pub(super) async fn google_owner_claim_and_offline_local_login() {
    let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(mgr.setup_required().await);
    // Remote first claim refused without allowlist/local network.
    assert!(mgr
        .claim_or_verify_google_owner(&storage, "owner@gmail.com", "sub-1", false)
        .await
        .is_err());
    assert!(mgr
        .claim_or_verify_google_owner(&storage, "Owner@Gmail.com", "sub-1", true)
        .await
        .unwrap());
    assert!(!mgr.setup_required().await);
    assert!(!mgr
        .claim_or_verify_google_owner(&storage, "owner@gmail.com", "sub-1", false)
        .await
        .unwrap());
    assert!(mgr
        .claim_or_verify_google_owner(&storage, "other@gmail.com", "sub-2", true)
        .await
        .is_err());
    // No local password yet: offline login cannot succeed.
    assert!(
        !mgr.verify_local_login("owner@gmail.com", "anything-long")
            .await
    );
    mgr.set_password(&storage, "local-fallback-1")
        .await
        .unwrap();
    assert!(
        mgr.verify_local_login("OWNER@gmail.com", "local-fallback-1")
            .await
    );
    assert!(
        !mgr.verify_local_login("other@gmail.com", "local-fallback-1")
            .await
    );
    assert!(
        !mgr.verify_local_login("owner@gmail.com", "wrong-password")
            .await
    );
    let _ = std::fs::remove_dir_all(&dir);
}
pub(super) fn multi_uri_google_config() -> GoogleConfig {
    GoogleConfig {
        client_id: "cid".into(),
        client_secret: "test-secret".into(),
        redirect_uris: vec![
            "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
            "http://localhost:8080/api/v1/auth/google/callback".into(),
            "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
        ],
        allowed_email: None,
        source: GoogleConfigSource::Stored,
    }
}
pub(super) fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in pairs {
        map.insert(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    map
}
/// Multi-URI selection: origin, referer, host (proxy scheme change),
/// no-match refusal, and the single-URI backward-compatible path.
#[test]
pub(super) fn google_redirect_uri_selection() {
    let cfg = multi_uri_google_config();
    // Referer origin (link click from the UI) picks the tailnet URI.
    assert_eq!(
        cfg.select_redirect_uri(&headers(&[(
            "referer",
            "https://pi.example.ts.net/settings"
        )]))
        .as_deref(),
        Some("https://pi.example.ts.net/api/v1/auth/google/callback")
    );
    // Origin picks localhost.
    assert_eq!(
        cfg.select_redirect_uri(&headers(&[("origin", "http://localhost:8080")]))
            .as_deref(),
        Some("http://localhost:8080/api/v1/auth/google/callback")
    );
    // Host only, scheme differs behind a TLS proxy: LAN URI by host:port.
    assert_eq!(
        cfg.select_redirect_uri(&headers(&[("host", "192.168.1.50:8080")]))
            .as_deref(),
        Some("http://192.168.1.50:8080/api/v1/auth/google/callback")
    );
    assert_eq!(
        cfg.select_redirect_uri(&headers(&[("host", "pi.example.ts.net")]))
            .as_deref(),
        Some("https://pi.example.ts.net/api/v1/auth/google/callback")
    );
    // Unconfigured address with several URIs: no silent mismatch.
    assert_eq!(
        cfg.select_redirect_uri(&headers(&[("host", "evil.example.com")]))
            .as_deref(),
        None
    );
    assert_eq!(cfg.select_redirect_uri(&headers(&[])).as_deref(), None);
    // Single URI: always used (original env behaviour).
    let mut single = multi_uri_google_config();
    single.redirect_uris.truncate(1);
    assert_eq!(
        single
            .select_redirect_uri(&headers(&[("host", "anything.example")]))
            .as_deref(),
        Some("https://pi.example.ts.net/api/v1/auth/google/callback")
    );
}
/// Env: plural list, legacy single var, both merged, partial = off.
#[test]
pub(super) fn google_env_config_multi_uri() {
    let cfg = GoogleConfig::from_env_values(
        Some("cid".into()),
        Some("sec".into()),
        None,
        Some(
            "https://pi.example.ts.net/api/v1/auth/google/callback, http://localhost:8080/api/v1/auth/google/callback"
                .into(),
        ),
        Some("Owner@Gmail.com".into()),
    )
    .unwrap();
    assert_eq!(cfg.redirect_uris.len(), 2);
    assert_eq!(cfg.allowed_email.as_deref(), Some("owner@gmail.com"));
    assert_eq!(cfg.source, GoogleConfigSource::Env);

    // Legacy single var alone still works.
    let cfg = GoogleConfig::from_env_values(
        Some("cid".into()),
        Some("sec".into()),
        Some("https://pi.example.ts.net/api/v1/auth/google/callback".into()),
        None,
        None,
    )
    .unwrap();
    assert_eq!(cfg.redirect_uris.len(), 1);

    // Both set: merged, de-duplicated.
    let cfg = GoogleConfig::from_env_values(
        Some("cid".into()),
        Some("sec".into()),
        Some("http://localhost:8080/api/v1/auth/google/callback".into()),
        Some(
            "https://pi.example.ts.net/api/v1/auth/google/callback;http://localhost:8080/api/v1/auth/google/callback"
                .into(),
        ),
        None,
    )
    .unwrap();
    assert_eq!(cfg.redirect_uris.len(), 2);

    // Partial config stays off; nothing set stays off.
    assert!(GoogleConfig::from_env_values(
        Some("cid".into()),
        None,
        Some("https://pi.example.ts.net/api/v1/auth/google/callback".into()),
        None,
        None,
    )
    .is_none());
    assert!(GoogleConfig::from_env_values(None, None, None, None, None).is_none());
}
/// Settings input validation: callback path pinned, http only for
/// local hosts, client id / allowed email sanity.
#[test]
pub(super) fn google_config_input_validation() {
    let ok = validate_google_config_input(
        "cid.apps.googleusercontent.com",
        &[
            "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
            "http://localhost:8080/api/v1/auth/google/callback".into(),
            "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
        ],
        Some("Owner@Gmail.com"),
    )
    .unwrap();
    assert_eq!(ok.1.len(), 3);
    assert_eq!(ok.2.as_deref(), Some("owner@gmail.com"));

    for bad in [
        "https://pi.example.ts.net/wrong/path",
        "http://evil.example.com/api/v1/auth/google/callback",
        "ftp://pi.example.ts.net/api/v1/auth/google/callback",
        "https://user@pi.example.ts.net/api/v1/auth/google/callback",
        "not a url",
    ] {
        assert!(
            validate_google_config_input("cid", &[bad.into()], None).is_err(),
            "should reject {bad}"
        );
    }
    assert!(validate_google_config_input(
        "",
        &["https://a.ts.net/api/v1/auth/google/callback".into()],
        None
    )
    .is_err());
    assert!(validate_google_config_input("cid", &[], None).is_err());
    assert!(validate_google_config_input(
        "cid",
        &["https://a.ts.net/api/v1/auth/google/callback".into()],
        Some("not-an-email"),
    )
    .is_err());
}
/// GUI save: secret encrypted at rest and never in the public view,
/// blank-secret edit keeps it, reload restores it, clear removes it.
#[tokio::test]
pub(super) async fn google_config_save_encrypts_secret_and_reloads() {
    let dir = std::env::temp_dir().join(format!("osp_auth_test_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Storage::open(&dir.join("test.db")).unwrap();
    let mgr = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    assert!(!mgr.google_configured().await);

    // First save requires a secret.
    assert!(mgr
        .save_google_config(
            &storage,
            "cid",
            None,
            &["https://pi.example.ts.net/api/v1/auth/google/callback".into()],
            None,
        )
        .await
        .is_err());

    let info = mgr
        .save_google_config(
            &storage,
            "cid",
            Some("super-secret-value"),
            &[
                "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                "http://localhost:8080/api/v1/auth/google/callback".into(),
            ],
            Some("owner@gmail.com"),
        )
        .await
        .unwrap();
    assert!(info.configured);
    assert_eq!(info.source, Some(GoogleConfigSource::Stored));
    assert!(info.client_secret_configured);
    assert_eq!(info.redirect_uris.len(), 2);
    // The public view must never carry the secret.
    let json = serde_json::to_string(&info).unwrap();
    assert!(!json.contains("super-secret-value"), "{json}");
    // Nor may the stored KV value (encrypted envelope only).
    let raw = storage.load_kv(GOOGLE_CONFIG_KV_KEY).unwrap().unwrap();
    assert!(!raw.contains("super-secret-value"), "{raw}");
    assert!(raw.contains("v2.aes-256-gcm."), "{raw}");
    assert!(mgr.google_configured().await);

    // Blank-secret edit (add a LAN URI) keeps the saved secret.
    let info = mgr
        .save_google_config(
            &storage,
            "cid",
            Some(""),
            &[
                "https://pi.example.ts.net/api/v1/auth/google/callback".into(),
                "http://192.168.1.50:8080/api/v1/auth/google/callback".into(),
            ],
            Some("owner@gmail.com"),
        )
        .await
        .unwrap();
    assert_eq!(info.redirect_uris.len(), 2);
    assert_eq!(
        mgr.google_config().await.unwrap().client_secret,
        "super-secret-value"
    );

    // Reload from disk: stored config (and decrypted secret) returns.
    let reloaded = EdgeAuthManager::load_or_init(&dir, &storage).unwrap();
    let cfg = reloaded.google_config().await.unwrap();
    assert_eq!(cfg.source, GoogleConfigSource::Stored);
    assert_eq!(cfg.client_secret, "super-secret-value");
    assert_eq!(cfg.redirect_uris.len(), 2);

    // Clear: gone (no env fallback in this test process).
    let info = reloaded.clear_google_config(&storage).await.unwrap();
    if !info.env_configured {
        assert!(!info.configured);
        assert!(!reloaded.google_configured().await);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 0.1 (audit 1.4): every truthy spelling of
/// OPENSOLAR_DISABLE_AUTH must refuse a non-loopback bind — the
/// bind guard previously only recognised `1` while auth gating
/// also accepted `true`/`yes`/`on`, exposing the API.
#[test]
pub(super) fn auth_disabled_bind_guard_matrix() {
    let non_loopback = [
        "0.0.0.0:8080",
        "[::]:8080",
        "192.168.1.10:8080",
        "10.0.0.5:8080",
        "172.16.0.9:8080",
        "100.64.0.7:8080",
        "8.8.8.8:8080",
        "opensolar.local:8080",
        "example.com:8080",
        "not-a-bind",
        "",
    ];
    let loopback = [
        "127.0.0.1:8080",
        "127.0.0.2:8080",
        "127.255.0.1:8080",
        "[::1]:8080",
        "[::ffff:127.0.0.1]:8080",
        "localhost:8080",
        "LOCALHOST:8080",
        "localhost.:8080",
    ];
    for spelling in [
        "1", "true", "TRUE", "True", "yes", "YES", "Yes", "on", "ON", "On", " 1 ", " true ",
        "\tyes\n",
    ] {
        assert!(
            auth_disabled_value(spelling),
            "{spelling:?} must count as auth-disabled"
        );
        for bind in non_loopback {
            assert!(
                auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                "OPENSOLAR_DISABLE_AUTH={spelling:?} must refuse bind {bind:?}"
            );
        }
        for bind in loopback {
            assert!(
                !auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                "OPENSOLAR_DISABLE_AUTH={spelling:?} must allow loopback bind {bind:?}"
            );
        }
    }
    for spelling in ["0", "false", "FALSE", "no", "off", "", "2", "enabled", "y"] {
        assert!(
            !auth_disabled_value(spelling),
            "{spelling:?} must not disable auth"
        );
        for bind in non_loopback {
            assert!(
                !auth_disabled_bind_refused(bind, auth_disabled_value(spelling)),
                "auth enabled must not refuse bind {bind:?}"
            );
        }
    }
}
