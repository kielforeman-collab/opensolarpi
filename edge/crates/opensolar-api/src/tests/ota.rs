#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn ota_apply_rejects_caller_supplied_public_key_and_unconfigured_key() {
    let dir = std::env::temp_dir().join(format!("osp_ota_key_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    // Pin the key to None: release builds bake a default key in, and this
    // test must exercise the fail-closed path regardless of build env.
    state
        .config
        .write()
        .await
        .appliance
        .ota_mldsa87_public_key_hex = None;
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // 1. Passing caller-supplied `public_key_hex` in request body must be rejected (422)
    let body_with_key = serde_json::json!({
        "manifest": {
            "version": "1.2.3",
            "channel": "stable",
            "artifact_url": "https://releases.example.com/opensolarpi",
            "sha256_hex": "0000000000000000000000000000000000000000000000000000000000000000",
            "released_at": Utc::now().to_rfc3339(),
            "release_notes": "",
            "signature_b64": "AAAA"
        },
        "public_key_hex": "0000000000000000000000000000000000000000000000000000000000000000"
    });
    let resp1 = client
        .post(format!("http://{addr}/api/v1/sys/ota/apply"))
        .bearer_auth(&session_tok)
        .json(&body_with_key)
        .send()
        .await
        .unwrap();
    assert_eq!(resp1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Without a configured appliance.ota_mldsa87_public_key_hex, apply must fail closed (400)
    let body_no_key = serde_json::json!({
        "manifest": body_with_key["manifest"]
    });
    let resp2 = client
        .post(format!("http://{addr}/api/v1/sys/ota/apply"))
        .bearer_auth(&session_tok)
        .json(&body_no_key)
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::BAD_REQUEST);
    let err_txt = resp2.text().await.unwrap();
    assert!(err_txt.contains("not configured"));

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn ota_boot_watchdog_rolls_back_expired_unconfirmed_slot() {
    let dir = std::env::temp_dir().join(format!("osp_ota_wd_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    let (signing_key, pub_hex) = opensolar_sys::generate_mldsa87_keypair();

    // Prepare two signed local release binaries (v0.1.0 good, v0.2.0 unconfirmed)
    let bin_v1 = b"#!/bin/sh\necho opensolarpi-v0.1.0\n";
    let bin_v2 = b"#!/bin/sh\necho opensolarpi-v0.2.0-broken\n";
    let p1 = dir.join("opensolarpi-0.1.0.bin");
    let p2 = dir.join("opensolarpi-0.2.0.bin");
    std::fs::write(&p1, bin_v1).unwrap();
    std::fs::write(&p2, bin_v2).unwrap();

    let sign_manifest = |version: &str, path: &std::path::Path, bytes: &[u8]| {
        let mut m = opensolar_sys::OtaReleaseManifest {
            version: version.into(),
            channel: "stable".into(),
            released_at: "2026-12-02".into(),
            artifact_url: format!("file://{}", path.display()),
            sha256_hex: opensolar_sys::sha256_hex(bytes),
            release_notes: "test".into(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        opensolar_sys::sign_ota_manifest(&mut m, &signing_key);
        m
    };

    let offline_opts = opensolar_sys::OtaApplyOptions {
        allow_offline_file: true,
        ..Default::default()
    };

    // Install v0.1.0 and confirm it healthy
    let m1 = sign_manifest("0.2.0", &p1, bin_v1);
    opensolar_sys::apply_signed_ota_update_with_options(&dir, &m1, Some(&pub_hex), &offline_opts)
        .await
        .unwrap();
    opensolar_sys::confirm_ota_boot_health(&dir).unwrap();

    // Install v0.2.0 and do NOT confirm healthy (simulating crash-looping bad upgrade)
    let m2 = sign_manifest("0.3.0", &p2, bin_v2);
    opensolar_sys::apply_signed_ota_update_with_options(&dir, &m2, Some(&pub_hex), &offline_opts)
        .await
        .unwrap();

    let appliance = opensolar_core::ApplianceConfig {
        ota_mldsa87_public_key_hex: Some(pub_hex),
        ota_watchdog_seconds: 60,
        ..Default::default()
    };

    // Before deadline (+10s): must NOT roll back yet
    let before =
        run_ota_boot_watchdog_check(&dir, &appliance, Utc::now() + chrono::Duration::seconds(10))
            .unwrap();
    assert!(before.is_none());

    // Past watchdog deadline (+90s) with no confirm: must roll back to verified 0.1.0
    let rolled =
        run_ota_boot_watchdog_check(&dir, &appliance, Utc::now() + chrono::Duration::seconds(90))
            .unwrap()
            .expect("Expired unconfirmed OTA slot must roll back");
    assert_eq!(rolled.active_version, "0.2.0");
    assert!(rolled.verified_signature);

    let st = opensolar_sys::get_ota_state(&dir, 60).unwrap();
    assert_eq!(st.active_version, "0.2.0");
    assert!(!st.pending_health_confirm);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn ota_key_rotation_requires_password_totp_and_rate_limits() {
    use crate::auth::totp_code_for_step;
    let dir = std::env::temp_dir().join(format!("osp_ota_key_auth_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    // Pin the key to None: release builds bake a default key in, and this
    // test asserts the key starts unset regardless of build env.
    state
        .config
        .write()
        .await
        .appliance
        .ota_mldsa87_public_key_hex = None;
    state
        .auth
        .set_password(&state.storage, "OtaAdminPass2026!")
        .await
        .unwrap();
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();
    let new_key = "ab".repeat(2592);

    // 1. Missing password is rejected (422 deserialize error, key unchanged)
    let missing_pw = client
        .post(format!("http://{addr}/api/v1/sys/ota/key"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({"public_key_hex": new_key}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_pw.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Wrong password returns 401 and does NOT rotate key
    let wrong_pw = client
        .post(format!("http://{addr}/api/v1/sys/ota/key"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "public_key_hex": new_key,
            "password": "WrongPassword99!"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_pw.status(), StatusCode::UNAUTHORIZED);
    assert!(state
        .config
        .load()
        .appliance
        .ota_mldsa87_public_key_hex
        .is_none());

    // 3. Enable TOTP (step - 1) -> password alone returns 401 with totp_required=true
    let (secret, _, _) = state.auth.start_totp_enrolment().await.unwrap();
    let now_step = (Utc::now().timestamp().max(0) as u64) / 30;
    let code_enrol = totp_code_for_step(&secret, now_step - 1).unwrap();
    assert!(state
        .auth
        .confirm_totp_enrolment(&state.storage, &code_enrol)
        .await
        .unwrap()
        .is_some());
    let (tok2, _) = state.auth.issue_session_token().unwrap();

    let no_totp = client
        .post(format!("http://{addr}/api/v1/sys/ota/key"))
        .bearer_auth(&tok2)
        .json(&serde_json::json!({
            "public_key_hex": new_key,
            "password": "OtaAdminPass2026!"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_totp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        no_totp.json::<serde_json::Value>().await.unwrap()["totp_required"],
        true
    );

    // 4. Valid password + next TOTP step rotates key
    let code_now =
        totp_code_for_step(&secret, (Utc::now().timestamp().max(0) as u64) / 30).unwrap();
    let ok = client
        .post(format!("http://{addr}/api/v1/sys/ota/key"))
        .bearer_auth(&tok2)
        .json(&serde_json::json!({
            "public_key_hex": new_key,
            "password": "OtaAdminPass2026!",
            "totp_code": code_now
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(
        state
            .config
            .load()
            .appliance
            .ota_mldsa87_public_key_hex
            .as_deref(),
        Some(new_key.as_str())
    );

    // 5. Five wrong-password attempts trigger HTTP 429 rate-limit lockout
    for _ in 0..5 {
        let r = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok2)
            .json(&serde_json::json!({
                "public_key_hex": "cd".repeat(32),
                "password": "WrongPassword99!"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }
    let locked = client
        .post(format!("http://{addr}/api/v1/sys/ota/key"))
        .bearer_auth(&tok2)
        .json(&serde_json::json!({
            "public_key_hex": "cd".repeat(32),
            "password": "OtaAdminPass2026!",
            "totp_code": code_now
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn ota_check_reports_unreachable_manifest_as_bad_gateway() {
    let dir = std::env::temp_dir().join(format!("osp_ota_check_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    // Point at a dead local port so the check fails deterministically
    // without depending on outside network access.
    state.config.write().await.appliance.ota_manifest_url =
        "https://127.0.0.1:1/manifest.json".to_string();
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // Unauthenticated → 401.
    let unauth = client
        .get(format!("http://{addr}/api/v1/sys/ota/check"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Authenticated but manifest unreachable → 502 with an error, not a fake "up to date".
    let resp = client
        .get(format!("http://{addr}/api/v1/sys/ota/check"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert!(body["error"].as_str().unwrap_or("").contains("manifest"));

    let _ = std::fs::remove_dir_all(&dir);
}
