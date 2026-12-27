#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn edge_totp_login_gate_end_to_end() {
    use crate::auth::totp_code_for_step;

    let dir = std::env::temp_dir().join(format!("osp_totp_http_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    state
        .auth
        .set_password(&state.storage, "TotpHttp2026!")
        .await
        .unwrap();
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();
    let now_step = || (chrono::Utc::now().timestamp().max(0) as u64) / 30;

    // 1. Password-only login works while TOTP is off.
    let login = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "TotpHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let tok = login.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // 2. Enrolment setup returns secret + otpauth URI + QR SVG.
    let setup = client
        .post(format!("http://{addr}/api/v1/auth/totp/setup"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::OK);
    let setup_json: serde_json::Value = setup.json().await.unwrap();
    let secret = setup_json["secret"].as_str().unwrap().to_string();
    assert!(setup_json["otpauth_uri"]
        .as_str()
        .unwrap()
        .starts_with("otpauth://totp/"));
    assert!(setup_json["qr_svg"].as_str().unwrap().contains("<svg"));

    // 3. Wrong code does not enable.
    let real_code = totp_code_for_step(&secret, now_step()).unwrap();
    let mut wrong = real_code.as_bytes().to_vec();
    wrong[5] = if wrong[5] == b'0' { b'1' } else { b'0' };
    let wrong_enable_code = String::from_utf8(wrong).unwrap();
    let bad_enable = client
        .post(format!("http://{addr}/api/v1/auth/totp/enable"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({"code": wrong_enable_code}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_enable.status(), StatusCode::BAD_REQUEST);

    // 4. Correct code enables, sets refreshed __Host-osp_session cookie, and returns a fresh session token.
    let enrol_code = totp_code_for_step(&secret, now_step() - 1).unwrap();
    let enable = client
        .post(format!("http://{addr}/api/v1/auth/totp/enable"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({"code": enrol_code}))
        .send()
        .await
        .unwrap();
    assert_eq!(enable.status(), StatusCode::OK);
    let enable_cookie = enable
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        enable_cookie.contains("__Host-osp_session=") && enable_cookie.contains("Secure"),
        "POST /totp/enable must emit refreshed __Host-osp_session cookie, got: {enable_cookie}"
    );
    let enable_json: serde_json::Value = enable.json().await.unwrap();
    assert_eq!(enable_json["totp_enabled"], true);
    let fresh_tok = enable_json["token"].as_str().unwrap().to_string();

    // 4b. Re-calling /totp/setup while 2FA is active returns 409 Conflict (never clobbers active 2FA)
    let re_setup = client
        .post(format!("http://{addr}/api/v1/auth/totp/setup"))
        .bearer_auth(&fresh_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(re_setup.status(), StatusCode::CONFLICT);

    // 5. Old token is dead; fresh token reports TOTP enabled.
    let stale = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);
    let status = client
        .get(format!("http://{addr}/api/v1/auth/status"))
        .bearer_auth(&fresh_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), StatusCode::OK);
    let status_json: serde_json::Value = status.json().await.unwrap();
    assert_eq!(status_json["totp_enabled"], true);

    // 6. Login now requires the code: missing -> totp_required, wrong -> 401,
    //    next step -> 200, replaying same code -> 401!
    let no_code = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "TotpHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_code.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        no_code.json::<serde_json::Value>().await.unwrap()["totp_required"],
        true
    );
    let code_now = totp_code_for_step(&secret, now_step()).unwrap();
    let mut wrong_login = code_now.as_bytes().to_vec();
    wrong_login[5] = if wrong_login[5] == b'0' { b'1' } else { b'0' };
    let wrong_login_code = String::from_utf8(wrong_login).unwrap();
    let wrong_code = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": wrong_login_code}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_code.status(), StatusCode::UNAUTHORIZED);
    let with_code = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": code_now}))
        .send()
        .await
        .unwrap();
    assert_eq!(with_code.status(), StatusCode::OK);

    // Replaying the exact same code at the same 30s step MUST fail (401)
    let replay = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": code_now}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        replay.status(),
        StatusCode::UNAUTHORIZED,
        "Replaying an already-consumed TOTP code must be rejected"
    );

    // 7. Disable needs the password and rate-limits bad attempts (5 fails -> 429 on 6th);
    //    succeeding on a fresh test or before lockout emits refreshed Set-Cookie.
    let bad_disable = client
        .post(format!("http://{addr}/api/v1/auth/totp/disable"))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "WrongPassword1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_disable.status(), StatusCode::BAD_REQUEST);
    let disable = client
        .post(format!("http://{addr}/api/v1/auth/totp/disable"))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "TotpHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(disable.status(), StatusCode::OK);
    let disable_cookie = disable
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        disable_cookie.contains("__Host-osp_session="),
        "POST /totp/disable must emit refreshed __Host-osp_session cookie"
    );
    let disable_json: serde_json::Value = disable.json().await.unwrap();
    let post_disable_tok = disable_json["token"].as_str().unwrap().to_string();

    // 5 failed disable password attempts lock out with 429
    for _ in 0..5 {
        let r = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&post_disable_tok)
            .json(&serde_json::json!({"password": "WrongPassword1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
    let locked_disable = client
        .post(format!("http://{addr}/api/v1/auth/totp/disable"))
        .bearer_auth(&post_disable_tok)
        .json(&serde_json::json!({"password": "TotpHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(locked_disable.status(), StatusCode::TOO_MANY_REQUESTS);

    // Note: IP 127.0.0.1 is now rate-limited for auth endpoints, so verify disable persisted directly
    assert!(!state.auth.totp_enabled().await);

    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 4 #22, HTTP level: recovery codes are issued once at enrolment,
/// listed (hashes never leave the server), satisfy a login exactly once,
/// and regenerate/revoke behave — all behind auth + password gates.
#[tokio::test]
pub(super) async fn edge_totp_recovery_codes_http_end_to_end() {
    use crate::auth::totp_code_for_step;

    let dir = std::env::temp_dir().join(format!("osp_recovery_http_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    state
        .auth
        .set_password(&state.storage, "RecoveryHttp2026!")
        .await
        .unwrap();
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();
    let now_step = || (chrono::Utc::now().timestamp().max(0) as u64) / 30;

    let login = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let tok = login.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Recovery-code list is authenticated-only and empty while TOTP is off.
    let unauthed = client
        .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthed.status(), StatusCode::UNAUTHORIZED);
    let empty_list = client
        .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(empty_list.status(), StatusCode::OK);
    let empty_json: serde_json::Value = empty_list.json().await.unwrap();
    assert_eq!(empty_json["totp_enabled"], false);
    assert_eq!(empty_json["remaining"], 0);

    // Enrol + enable: the enable response carries the raw codes once.
    let setup = client
        .post(format!("http://{addr}/api/v1/auth/totp/setup"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::OK);
    let setup_json: serde_json::Value = setup.json().await.unwrap();
    let secret = setup_json["secret"].as_str().unwrap().to_string();
    let enrol_code = totp_code_for_step(&secret, now_step() - 1).unwrap();
    let enable = client
        .post(format!("http://{addr}/api/v1/auth/totp/enable"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({"code": enrol_code}))
        .send()
        .await
        .unwrap();
    assert_eq!(enable.status(), StatusCode::OK);
    let enable_json: serde_json::Value = enable.json().await.unwrap();
    let codes: Vec<String> = enable_json["recovery_codes"]
        .as_array()
        .expect("Enable must return the recovery codes once")
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(codes.len(), 10);
    let fresh_tok = enable_json["token"].as_str().unwrap().to_string();

    // List shows 10 unused codes, suffixes only — no raw code, no hash.
    let list = client
        .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
        .bearer_auth(&fresh_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let list_json: serde_json::Value = list.json().await.unwrap();
    assert_eq!(list_json["totp_enabled"], true);
    assert_eq!(list_json["total"], 10);
    assert_eq!(list_json["remaining"], 10);
    let listed_codes = list_json["codes"].as_array().unwrap();
    assert_eq!(listed_codes.len(), 10);
    for (i, entry) in listed_codes.iter().enumerate() {
        assert_eq!(entry["suffix"].as_str().unwrap(), &codes[i][10..14]);
        assert!(entry["used_at"].is_null());
        assert!(entry.get("hash").is_none());
    }

    // A recovery code logs in as the second factor, flags it, and the
    // remaining count drops; the same code is dead on the second try.
    let with_recovery = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[0]}))
        .send()
        .await
        .unwrap();
    assert_eq!(with_recovery.status(), StatusCode::OK);
    let with_recovery_json: serde_json::Value = with_recovery.json().await.unwrap();
    assert_eq!(with_recovery_json["used_recovery_code"], true);
    assert_eq!(with_recovery_json["recovery_codes_remaining"], 9);
    let reuse = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[0]}))
        .send()
        .await
        .unwrap();
    assert_eq!(reuse.status(), StatusCode::UNAUTHORIZED);
    let wrong_recovery = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": "AAAA-BBBB-CCCC"}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_recovery.status(), StatusCode::UNAUTHORIZED);

    // Regenerate needs the password; it kills every old code.
    let bad_regen = client
        .post(format!(
            "http://{addr}/api/v1/auth/totp/recovery-codes/regenerate"
        ))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "WrongPassword1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_regen.status(), StatusCode::UNAUTHORIZED);
    let regen = client
        .post(format!(
            "http://{addr}/api/v1/auth/totp/recovery-codes/regenerate"
        ))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(regen.status(), StatusCode::OK);
    let regen_json: serde_json::Value = regen.json().await.unwrap();
    let fresh_codes: Vec<String> = regen_json["codes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(fresh_codes.len(), 10);
    assert_ne!(fresh_codes, codes);
    let old_code_dead = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[1]}))
        .send()
        .await
        .unwrap();
    assert_eq!(old_code_dead.status(), StatusCode::UNAUTHORIZED);

    // Revoke one code by id, then revoke the whole set.
    let list2: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
        .bearer_auth(&fresh_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let victim_id = list2["codes"][2]["id"].as_str().unwrap().to_string();
    let revoke_one = client
        .post(format!(
            "http://{addr}/api/v1/auth/totp/recovery-codes/revoke"
        ))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "code_id": victim_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_one.status(), StatusCode::OK);
    assert_eq!(
        revoke_one.json::<serde_json::Value>().await.unwrap()["remaining"],
        9
    );
    let revoked_dead = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": fresh_codes[2]}))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked_dead.status(), StatusCode::UNAUTHORIZED);
    let revoke_all = client
        .post(format!(
            "http://{addr}/api/v1/auth/totp/recovery-codes/revoke"
        ))
        .bearer_auth(&fresh_tok)
        .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_all.status(), StatusCode::OK);
    assert_eq!(
        revoke_all.json::<serde_json::Value>().await.unwrap()["remaining"],
        0
    );

    // With no codes left, a normal TOTP code still logs in.
    let code_now = totp_code_for_step(&secret, now_step()).unwrap();
    let totp_login = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": code_now}))
        .send()
        .await
        .unwrap();
    assert_eq!(totp_login.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn expired_claim_code_rotates_on_state_read() {
    // Dec 11 2026 decision: claim code/QR rotates every 10 minutes
    // while unclaimed. An expired code is replaced before it is
    // shown again, and presenting the stale code fails.
    let dir = std::env::temp_dir().join(format!("osp_claim_exp_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    {
        let mut cfg = state.config.write().await;
        cfg.remote.claim_code = "OSP-2345-6789".into();
        cfg.remote.claim_expires_at_unix = 1; // long expired
        cfg.remote.claimed = false;
        state.storage.save_config(&cfg).unwrap();
    }
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();
    let st: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/setup/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(st["claim_code"], "OSP-2345-6789");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let exp = st["claim_expires_at_unix"].as_i64().unwrap();
    assert!(
        exp > now && exp <= now + 600,
        "expiry {exp} not within 10m of {now}"
    );
    let stale = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({"claim_code": "OSP-2345-6789"}))
        .send()
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);
    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 1 #4/#5/#8/#9 end-to-end over HTTP: unclaimed state exposes
/// the code + onboarding URI, the QR renders, a wrong code is rejected,
/// the typed bare code claims the site (single-use: the old code then
/// fails, the rotated code re-pairs), the minted device token
/// authenticates, and revoking it ends its access.
#[tokio::test]
pub(super) async fn setup_claim_flow_single_use_and_device_token() {
    let dir = std::env::temp_dir().join(format!("osp_claim_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    {
        let mut cfg = state.config.write().await;
        cfg.remote.claim_code = "OSP-2345-6789".into();
        cfg.remote.claim_expires_at_unix = i64::MAX;
        cfg.remote.claimed = false;
        state.storage.save_config(&cfg).unwrap();
    }
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    // Unclaimed: state exposes the code + onboarding URI, QR renders.
    let st: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/setup/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["claimed"], false);
    assert_eq!(st["owner_exists"], false);
    assert_eq!(st["claim_code"], "OSP-2345-6789");
    assert_eq!(st["claim_expires_at_unix"], i64::MAX);
    assert!(st["softap_active"].is_boolean());
    let onboarding_uri = st["onboarding_uri"].as_str().unwrap();
    assert!(
        onboarding_uri.starts_with("http://") && onboarding_uri.contains(":8080/setup?v=1&"),
        "QR payload must be a plain web link, got: {onboarding_uri}"
    );
    let qr = client
        .get(format!("http://{addr}/api/v1/setup/onboarding-qr.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(qr.status(), StatusCode::OK);
    assert!(qr.text().await.unwrap().contains("<svg"));

    // Wrong code -> 401 (and does not rotate the code).
    let bad = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({"claim_code": "OSP-9999-9999"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);

    // Typed bare 8-char code claims the site; device token is minted.
    let claimed: serde_json::Value = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({
            "claim_code": "23456789",
            "device_name": "Test Phone",
            "device_public_key": "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(claimed["claimed"], true);
    let device_token = claimed["device_token"].as_str().unwrap().to_string();
    assert!(device_token.starts_with("osp_dev_"));
    let device_id = claimed["device"]["id"].as_str().unwrap().to_string();
    let session_tok = claimed["token"].as_str().unwrap().to_string();

    // Claimed: state hides the code/URI, QR is gone.
    let st2: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/setup/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st2["claimed"], true);
    assert_eq!(st2["owner_exists"], true);
    assert!(st2.get("claim_code").is_none());
    assert!(st2.get("onboarding_uri").is_none());
    let qr2 = client
        .get(format!("http://{addr}/api/v1/setup/onboarding-qr.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(qr2.status(), StatusCode::GONE);

    // The old code is single-use: presenting it again fails…
    let replay = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({"claim_code": "OSP-2345-6789"}))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);

    // …but the rotated code (as an authenticated owner would fetch via
    // the rotate endpoint) re-pairs a second phone.
    let rotated = state.config.load().remote.claim_code.clone();
    assert_ne!(rotated, "OSP-2345-6789");
    let repair = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({"claim_code": rotated, "device_name": "Second Phone"}))
        .send()
        .await
        .unwrap();
    assert_eq!(repair.status(), StatusCode::OK);

    // The minted device token authenticates as owner…
    let cfg_resp = client
        .get(format!("http://{addr}/api/v1/config"))
        .header("Authorization", format!("Bearer {device_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(cfg_resp.status(), StatusCode::OK);

    // …until revoked in Settings.
    let devices: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/setup/devices"))
        .header("Authorization", format!("Bearer {session_tok}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(devices.as_array().unwrap().len(), 2);
    let revoked = client
        .delete(format!("http://{addr}/api/v1/setup/devices/{device_id}"))
        .header("Authorization", format!("Bearer {session_tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let locked = client
        .get(format!("http://{addr}/api/v1/config"))
        .header("Authorization", format!("Bearer {device_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(locked.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&dir);
}
