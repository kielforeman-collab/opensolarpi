#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn ws_stream_rejects_unauthenticated_and_allows_authenticated_set_setting() {
    let dir = std::env::temp_dir().join(format!("osp_ws_auth_test_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let boot_tok = state.auth.bootstrap_token().to_string();

    // 1. Unauthenticated WS attempt -> must fail with HTTP 401 (no upgrade, no snapshot)
    let unauth_url = format!("ws://{addr}/api/v1/ws/stream");
    let err = tokio_tungstenite::connect_async(&unauth_url)
        .await
        .expect_err("Unauthenticated WS must be rejected");
    match err {
        WsError::Http(resp) => assert_eq!(resp.status(), 401),
        other => panic!("Expected HTTP 401 on unauthenticated WS, got {other:?}"),
    }

    // 2. Query ?token=<valid> MUST also be rejected with HTTP 401 on Edge API
    let query_tok_url = format!("ws://{addr}/api/v1/ws/stream?token={boot_tok}");
    let err_q = tokio_tungstenite::connect_async(&query_tok_url)
        .await
        .expect_err("Query ?token= WS must be rejected on Edge API");
    match err_q {
        WsError::Http(resp) => assert_eq!(resp.status(), 401),
        other => panic!("Expected HTTP 401 on query-token WS, got {other:?}"),
    }

    // 3. Authenticated WS with Authorization: Bearer -> receives snapshot and executes SetSetting
    let mut req = unauth_url.clone().into_client_request().unwrap();
    req.headers_mut().insert(
        ws_header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {session_tok}")).unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("Authenticated Bearer WS must upgrade");

    let first_msg = ws.next().await.unwrap().unwrap().into_text().unwrap();
    let first_json: serde_json::Value = serde_json::from_str(&first_msg).unwrap();
    assert_eq!(first_json["kind"], "snapshot");

    let cmd = serde_json::json!({
        "kind": "set_setting",
        "device_id": "inverter_1",
        "setting_key": "work_mode",
        "value": 1.0,
        "dry_run": true
    });
    ws.send(ClientWsMsg::Text(cmd.to_string().into()))
        .await
        .unwrap();
    let reply_txt = ws.next().await.unwrap().unwrap().into_text().unwrap();
    let reply_json: serde_json::Value = serde_json::from_str(&reply_txt).unwrap();
    assert_eq!(reply_json["kind"], "write_result");
    assert_eq!(reply_json["result"]["source"], "web_socket");
    let _ = ws.close(None).await;

    // 4. Authenticated WS via __Host-osp_session cookie -> upgrades and receives snapshot
    let mut cookie_req = unauth_url.into_client_request().unwrap();
    cookie_req.headers_mut().insert(
        ws_header::COOKIE,
        HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={session_tok}")).unwrap(),
    );
    let (mut ws_cookie, _) = tokio_tungstenite::connect_async(cookie_req)
        .await
        .expect("Authenticated cookie WS must upgrade");
    let snap_txt = ws_cookie
        .next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    let snap_json: serde_json::Value = serde_json::from_str(&snap_txt).unwrap();
    assert_eq!(snap_json["kind"], "snapshot");
    let _ = ws_cookie.close(None).await;

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn edge_auth_rate_limit_cookie_security_refresh_and_logout_revocation() {
    let dir = std::env::temp_dir().join(format!("osp_auth_hard_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    state
        .auth
        .set_password(&state.storage, "StrongSolarPass2026!")
        .await
        .unwrap();
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    // 1. Login returns __Host-osp_session with HttpOnly; Secure; SameSite=Strict and 1h TTL
    let login_resp = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "StrongSolarPass2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.starts_with("__Host-osp_session="));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("Secure"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Max-Age=3600"));
    let login_json: serde_json::Value = login_resp.json().await.unwrap();
    let tok1 = login_json["token"].as_str().unwrap().to_string();

    // 2. Refresh rotates token & immediately revokes old token
    let ref_resp = client
        .post(format!("http://{addr}/api/v1/auth/refresh"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap();
    assert_eq!(ref_resp.status(), StatusCode::OK);
    let tok2 = ref_resp.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(tok1, tok2);

    let old_replay = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap();
    assert_eq!(old_replay.status(), StatusCode::UNAUTHORIZED);

    // 3. Logout revokes tok2 immediately (replaying Bearer token fails with 401)
    let logout_resp = client
        .post(format!("http://{addr}/api/v1/auth/logout"))
        .bearer_auth(&tok2)
        .send()
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);

    let post_logout = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok2)
        .send()
        .await
        .unwrap();
    assert_eq!(post_logout.status(), StatusCode::UNAUTHORIZED);

    // 4. Five failed logins trigger 429 Too Many Requests lockout
    for _ in 0..5 {
        let bad = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .header("x-forwarded-for", "198.51.100.7")
            .json(&serde_json::json!({"password": "wrong-password"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
    }
    let locked = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .header("x-forwarded-for", "198.51.100.7")
        .json(&serde_json::json!({"password": "StrongSolarPass2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn edge_plain_http_login_refresh_and_ws_subprotocol_auth() {
    let dir = std::env::temp_dir().join(format!("osp_plain_http_pwa_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    // Plain HTTP client with NO cookie jar — mirrors a browser on http://<pi-ip>:8080
    // dropping the `Secure` `__Host-osp_session` cookie.
    let client = reqwest::Client::new();

    // 1. Setup admin password using bootstrap token
    let boot_tok = state.auth.bootstrap_token().to_string();
    let setup_resp = client
        .post(format!("http://{addr}/api/v1/auth/setup"))
        .json(&serde_json::json!({
            "password": "LanPlainHttpPass2026!",
            "bootstrap_token": boot_tok,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::OK);

    // 2. Plain HTTP login returns Bearer token in JSON body
    let login_resp = client
        .post(format!("http://{addr}/api/v1/auth/login"))
        .json(&serde_json::json!({"password": "LanPlainHttpPass2026!"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let login_json: serde_json::Value = login_resp.json().await.unwrap();
    let tok1 = login_json["token"].as_str().unwrap().to_string();

    // 3. Protected REST call works over plain HTTP via Authorization: Bearer (no cookies)
    let cfg_resp = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap();
    assert_eq!(cfg_resp.status(), StatusCode::OK);

    // 4. Plain HTTP refresh rotates token via Authorization: Bearer (no cookies)
    let ref_resp = client
        .post(format!("http://{addr}/api/v1/auth/refresh"))
        .bearer_auth(&tok1)
        .send()
        .await
        .unwrap();
    assert_eq!(ref_resp.status(), StatusCode::OK);
    let tok2 = ref_resp.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(tok1, tok2);

    // 5. Plain HTTP browser WebSocket authenticates via Sec-WebSocket-Protocol header
    // (no cookies, no ?token= query string) and server echoes only `opensolar.v1`
    let ws_url = format!("ws://{addr}/api/v1/ws/stream");
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req.headers_mut().insert(
        ws_header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_str(&format!("opensolar.v1, opensolar-auth.{tok2}")).unwrap(),
    );
    let (mut ws, resp) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("Plain HTTP WS with Sec-WebSocket-Protocol Bearer token must upgrade");
    assert_eq!(
        resp.headers()
            .get(ws_header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|v| v.to_str().ok()),
        Some("opensolar.v1"),
        "Server must negotiate only opensolar.v1 and never echo back the auth token"
    );
    let msg = ws.next().await.unwrap().unwrap().into_text().unwrap();
    let env: serde_json::Value = serde_json::from_str(&msg).unwrap();
    assert_eq!(env["kind"], "snapshot");
    let _ = ws.close(None).await;

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn first_boot_setup_without_token_from_loopback() {
    // GUI-only first boot: open the UI, set a password, done — no
    // bootstrap token, no terminal. The test server binds loopback,
    // so the request arrives from a local IP, exactly like a browser
    // on the Pi or on the LAN.
    let dir = std::env::temp_dir().join(format!("osp_gui_setup_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    // 1. Status says setup is required AND token-free GUI setup is
    // available from this (local) device.
    let status: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/auth/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["setup_required"], true);
    assert_eq!(status["local_setup_available"], true);

    // 2. Set the admin password with NO bootstrap_token at all.
    let setup_resp = client
        .post(format!("http://{addr}/api/v1/auth/setup"))
        .json(&serde_json::json!({ "password": "GuiFirstBoot2026!" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::OK);
    let setup_json: serde_json::Value = setup_resp.json().await.unwrap();
    assert_eq!(setup_json["authenticated"], true);
    let tok = setup_json["token"].as_str().unwrap().to_string();

    // 3. The setup session unlocks protected calls immediately.
    let cfg_resp = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(cfg_resp.status(), StatusCode::OK);

    // 4. Setup is one-shot: a second setup attempt is refused, and
    // the status no longer offers token-free setup.
    let again_resp = client
        .post(format!("http://{addr}/api/v1/auth/setup"))
        .json(&serde_json::json!({ "password": "AnotherPass2026!" }))
        .send()
        .await
        .unwrap();
    assert_eq!(again_resp.status(), StatusCode::CONFLICT);
    let status2: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/auth/status"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status2["setup_required"], false);
    assert_eq!(status2["local_setup_available"], false);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn hotspot_password_change_requires_reauth_and_persists_file() {
    // Phase 2 #15: the setup-hotspot PSK changes from the UI. No
    // nmcli in the test env, so the file must persist and
    // applied_live must be false — never a faked "applied".
    let dir = std::env::temp_dir().join(format!("osp_hotspot_pw_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    // 1. Unauthenticated: the default-deny middleware refuses first.
    let anon = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .json(&serde_json::json!({
            "current_password": "whatever123",
            "new_password": "new-hotspot-pw",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);

    // 2. Set the admin password (token-free LAN setup, loopback).
    let setup_resp = client
        .post(format!("http://{addr}/api/v1/auth/setup"))
        .json(&serde_json::json!({ "password": "HotspotAdmin2026!" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::OK);
    let tok = setup_resp.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. Wrong current admin password → 401 (re-auth gate).
    let wrong = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "current_password": "not-the-password",
            "new_password": "new-hotspot-pw",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // 4. Too short → 400.
    let short = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "current_password": "HotspotAdmin2026!",
            "new_password": "short",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(short.status(), StatusCode::BAD_REQUEST);

    // 5. Success: file written 0600, applied_live false (no nmcli).
    let ok = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "current_password": "HotspotAdmin2026!",
            "new_password": "new-hotspot-pw",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    let body: serde_json::Value = ok.json().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["applied_live"], false);
    let pw_path = dir.join("sys").join("hotspot-password");
    assert_eq!(
        std::fs::read_to_string(&pw_path).unwrap().trim(),
        "new-hotspot-pw"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&pw_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // 6. Sys status now reports the hotspot password as changed.
    let status: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/sys/status"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["wifi"]["hotspot_password_is_default"], false);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn secure_step_works_with_device_token_and_no_admin_password() {
    // Dec 11 2026 first-boot decision: Secure stays in first boot, but
    // the owner claimed by QR has no admin password — the paired
    // device token alone must authorise the hotspot password change.
    let dir = std::env::temp_dir().join(format!("osp_secure_dev_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    {
        let mut cfg = state.config.write().await;
        cfg.remote.claim_code = "OSP-2345-6789".to_string();
        cfg.remote.claim_expires_at_unix = i64::MAX;
        cfg.remote.claimed = false;
    }
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();
    let claimed: serde_json::Value = client
        .post(format!("http://{addr}/api/v1/setup/claim"))
        .json(&serde_json::json!({"claim_code": "OSP-2345-6789", "device_name": "Phone"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device_token = claimed["device_token"].as_str().unwrap().to_string();

    // No current_password at all — device token is the credential.
    let ok = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .bearer_auth(&device_token)
        .json(&serde_json::json!({ "new_password": "owner-hotspot-pw" }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);

    // A bogus bearer still fails the gate.
    let bad = client
        .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
        .bearer_auth("osp_dev_not-a-real-token")
        .json(&serde_json::json!({ "new_password": "owner-hotspot-pw" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn os_password_change_without_helper_is_honest_503() {
    // Phase 2 #15: without the image's root helper the endpoint must
    // say the install cannot do it (503), never pretend it worked.
    let dir = std::env::temp_dir().join(format!("osp_os_pw_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    let setup_resp = client
        .post(format!("http://{addr}/api/v1/auth/setup"))
        .json(&serde_json::json!({ "password": "OsPwAdmin2026!" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), StatusCode::OK);
    let tok = setup_resp.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();

    // Wrong current admin password → 401 before the helper is even
    // considered.
    let wrong = client
        .post(format!("http://{addr}/api/v1/sys/os-password"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "current_password": "not-the-password",
            "new_password": "a-valid-new-os-password",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // Short new password → 400.
    let short = client
        .post(format!("http://{addr}/api/v1/sys/os-password"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "current_password": "OsPwAdmin2026!",
            "new_password": "short",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(short.status(), StatusCode::BAD_REQUEST);

    // Valid request on a machine without the helper → 503 + honest
    // error (unless this test env genuinely has the helper installed,
    // in which case a real change would run — the sys-level test pins
    // the Unavailable path instead).
    if !std::path::Path::new(opensolar_sys::OS_PASSWORD_HELPER).exists() {
        let resp = client
            .post(format!("http://{addr}/api/v1/sys/os-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "OsPwAdmin2026!",
                "new_password": "a-valid-new-os-password",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["unavailable"], true);
        assert!(body["error"]
            .as_str()
            .unwrap()
            .contains("not available on this install"));
    }

    let _ = std::fs::remove_dir_all(&dir);
}
