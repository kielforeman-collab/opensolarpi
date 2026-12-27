#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn admin_get_config_redacts_all_secret_fields() {
    let dir = std::env::temp_dir().join(format!("osp_cfg_redact_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // Populate every secret field in AppConfig
    {
        let mut cfg = state.config.write().await;
        cfg.mqtt.password = Some("super-secret-mqtt-pass".into());
        cfg.forecast.solcast_api_key = Some("solcast-key-998877".into());
        cfg.remote.claim_code = "OSP-9999-SECRET".into();
        cfg.alert_channels.push(AlertChannelConfig {
            id: "ntfy-1".into(),
            name: "Ntfy".into(),
            kind: opensolar_core::AlertChannelKind::Ntfy,
            endpoint: "https://ntfy.example/topic".into(),
            token_or_secret: Some("ntfy-bearer-secret-42".into()),
            enabled: true,
        });
        cfg.plugins.spot_tariff.api_token = Some("amber-token-12345".into());
        cfg.plugins.smart_meter.api_token = Some("shelly-meter-token-67890".into());
        state.storage.save_config(&cfg).unwrap();
    }

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    let resp = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.text().await.unwrap();

    for leaked in [
        "super-secret-mqtt-pass",
        "solcast-key-998877",
        "OSP-9999-SECRET",
        "ntfy-bearer-secret-42",
        "amber-token-12345",
        "shelly-meter-token-67890",
    ] {
        assert!(
            !body.contains(leaked),
            "GET /api/v1/config leaked secret '{leaked}'"
        );
    }

    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["mqtt"]["password"], "***");
    assert_eq!(json["forecast"]["solcast_api_key"], "***");
    assert_eq!(json["remote"]["claim_code"], "***");
    assert_eq!(json["alert_channels"][0]["token_or_secret"], "***");
    assert_eq!(json["plugins"]["spot_tariff"]["api_token"], "***");
    assert_eq!(json["plugins"]["smart_meter"]["api_token"], "***");

    // Round-tripping the redacted plugins payload through PUT /api/v1/plugins/config
    // must preserve stored tokens AND never echo plaintext secrets back in the response.
    let put_plugins_resp = client
        .put(format!("http://{addr}/api/v1/plugins/config"))
        .bearer_auth(&session_tok)
        .json(&json["plugins"])
        .send()
        .await
        .unwrap();
    assert_eq!(put_plugins_resp.status(), StatusCode::OK);
    let put_plugins_body = put_plugins_resp.text().await.unwrap();
    assert!(
        !put_plugins_body.contains("amber-token-12345"),
        "PUT /api/v1/plugins/config leaked spot_tariff.api_token"
    );
    assert!(
        !put_plugins_body.contains("shelly-meter-token-67890"),
        "PUT /api/v1/plugins/config leaked smart_meter.api_token"
    );
    let put_plugins_json: serde_json::Value = serde_json::from_str(&put_plugins_body).unwrap();
    assert_eq!(put_plugins_json["spot_tariff"]["api_token"], "***");
    assert_eq!(put_plugins_json["smart_meter"]["api_token"], "***");
    let saved_cfg = state.config.load();
    assert_eq!(
        saved_cfg.plugins.spot_tariff.api_token.as_deref(),
        Some("amber-token-12345")
    );
    assert_eq!(
        saved_cfg.plugins.smart_meter.api_token.as_deref(),
        Some("shelly-meter-token-67890")
    );
    drop(saved_cfg);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn put_config_validates_devices_clamps_limits_and_forbids_ota_key_change() {
    let dir = std::env::temp_dir().join(format!("osp_put_cfg_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();
    let url = format!("http://{addr}/api/v1/config");

    let base_cfg = (*state.config.load()).clone();

    // Default config ships with no devices (Phase 2 #12), so build the
    // one-device config these validation cases exercise.
    let mut base_cfg = base_cfg;
    base_cfg.devices = vec![DeviceConfig {
        id: "inverter_1".into(),
        name: "RUiXU RX-12K".into(),
        profile_id: "ruixu_rx12k_saj_h2".into(),
        enabled: true,
        allow_writes: true,
        transport: TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port: 15020,
            unit_id: 1,
        },
    }];

    // 1. Unknown profile_id -> 400
    let mut bad_prof = base_cfg.clone();
    bad_prof.devices[0].profile_id = "nonexistent_inverter_profile".into();
    let r1 = client
        .put(&url)
        .bearer_auth(&session_tok)
        .json(&bad_prof)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::BAD_REQUEST);

    // 2. Duplicate device_id -> 400
    let mut dup_dev = base_cfg.clone();
    let clone_dev = dup_dev.devices[0].clone();
    dup_dev.devices.push(clone_dev);
    let r2 = client
        .put(&url)
        .bearer_auth(&session_tok)
        .json(&dup_dev)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::BAD_REQUEST);

    // 3. Empty/invalid device_id -> 400
    let mut empty_dev = base_cfg.clone();
    empty_dev.devices[0].id = "".into();
    let r3 = client
        .put(&url)
        .bearer_auth(&session_tok)
        .json(&empty_dev)
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::BAD_REQUEST);

    // 4. Attempting to change appliance.ota_mldsa87_public_key_hex via PUT /config -> 400
    let mut ota_key_cfg = base_cfg.clone();
    ota_key_cfg.appliance.ota_mldsa87_public_key_hex = Some("ab".repeat(2592));
    let r4 = client
        .put(&url)
        .bearer_auth(&session_tok)
        .json(&ota_key_cfg)
        .send()
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::BAD_REQUEST);

    // 5. Extreme caps & intervals get clamped safely
    let mut clamp_cfg = base_cfg.clone();
    clamp_cfg.control.default_daily_write_cap = u32::MAX;
    clamp_cfg.poll_interval_ms = 1;
    clamp_cfg.storage_flush_interval_s = 999_999;
    let r5 = client
        .put(&url)
        .bearer_auth(&session_tok)
        .json(&clamp_cfg)
        .send()
        .await
        .unwrap();
    assert_eq!(r5.status(), StatusCode::OK);
    let saved: serde_json::Value = r5.json().await.unwrap();
    assert_eq!(saved["control"]["default_daily_write_cap"], 500);
    assert_eq!(saved["poll_interval_ms"], 500);
    assert_eq!(saved["storage_flush_interval_s"], 300);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn no_cache_shell_marks_spa_subroutes_and_sw_uncacheable_but_leaves_hashed_assets() {
    let dir = std::env::temp_dir().join(format!("osp_nocache_{}", Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(
        dir.join("index.html"),
        "<!doctype html><html><body>app</body></html>",
    )
    .unwrap();
    std::fs::write(dir.join("sw.js"), "// service worker").unwrap();
    std::fs::write(dir.join("assets/index-abc123.js"), "console.log(1);").unwrap();

    let index_file = dir.join("index.html");
    let web_router = Router::new()
        .fallback_service(ServeDir::new(&dir).fallback(ServeFile::new(index_file)))
        .layer(axum::middleware::from_fn(no_cache_shell));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, web_router).await;
    });

    let client = reqwest::Client::new();
    for uncacheable in ["/", "/index.html", "/sw.js", "/settings", "/kiosk"] {
        let resp = client
            .get(format!("http://{addr}{uncacheable}"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache"),
            "Route {uncacheable} must carry Cache-Control: no-cache"
        );
    }

    let asset = client
        .get(format!("http://{addr}/assets/index-abc123.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(asset.status(), StatusCode::OK);
    assert!(
        asset.headers().get(header::CACHE_CONTROL).is_none(),
        "Hashed JS asset must remain cacheable"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
