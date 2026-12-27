#[allow(unused_imports)]
use super::*;

/// Phase 2 detection wizard end-to-end over HTTP against a virtual
/// Modbus TCP RX-12K: POST scan (202) -> poll GET until done ->
/// candidate shape matches the API contract -> POST confirm (201)
/// creates the device in persisted config -> double-confirm is 409.
#[tokio::test]
pub(super) async fn detection_scan_to_confirm_flow_over_http() {
    use opensolar_hal::{serve_modbus_tcp, RegisterBank};
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!("osp_detect_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // Virtual RX-12K: holding registers with live-looking values at
    // the SAJ H2 proxy addresses. The detection probe reads the
    // profile's first read block (grid, 0x4031-0x4045), so the grid
    // values below are what scores the candidate; the mode, temp, PV
    // and battery values make the virtual device coherent.
    let bank = Arc::new(tokio::sync::RwLock::new(RegisterBank::default()));
    {
        let mut b = bank.write().await;
        let vals: [(u16, u16); 19] = [
            (16388, 2),    // device_mode = Running (0x4004)
            (16400, 412),  // inverter_temp = 41.2 C (0x4010)
            (16433, 1210), // grid_voltage_l1 = 121.0 V (0x4031)
            (16434, 1230), // grid_current_r = 12.30 A (0x4032)
            (16435, 6001), // grid_frequency = 60.01 Hz (0x4033)
            (16437, 1500), // grid_power_l1 = 1500 W (0x4035)
            (16440, 1205), // grid_voltage_l2 = 120.5 V (0x4038)
            (16441, 1150), // grid_current_s = 11.50 A (0x4039)
            (16442, 6001), // grid_frequency_s = 60.01 Hz (0x403A)
            (16444, 1400), // grid_power_l2 = 1400 W (0x403C)
            (16447, 1215), // grid_voltage_t = 121.5 V (0x403F)
            (16448, 1100), // grid_current_t = 11.00 A (0x4040)
            (16449, 6001), // grid_frequency_t = 60.01 Hz (0x4041)
            (16451, 1350), // grid_power_t = 1350 W (0x4043)
            (16497, 4020), // pv_voltage_1 = 402.0 V (0x4071)
            (16498, 1230), // pv_current_1 = 12.30 A (0x4072)
            (16499, 4800), // pv_power_1 = 4800 W (0x4073)
            (16489, 520),  // battery_voltage = 52.0 V (0x4069)
            (16495, 52),   // battery_soc = 52 % (0x406F)
        ];
        for (addr, val) in vals {
            b.holding.insert(addr, val);
        }
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let virt_port = listener.local_addr().unwrap().port();
    drop(listener);
    let bind = format!("127.0.0.1:{virt_port}");
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        let _ = serve_modbus_tcp(&bind, srv_bank).await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // 0. Unauthenticated scan must be rejected (routes sit behind edge auth).
    let unauth = client
        .post(format!("http://{addr}/api/v1/detection/scan"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 1. POST scan with explicit tcp_hosts (replaces the configured-device
    // default) and no serial ports -> 202 + scan_id.
    let scan_resp = client
        .post(format!("http://{addr}/api/v1/detection/scan"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({
            "tcp_hosts": [{ "host": "127.0.0.1", "port": virt_port }],
            "serial_ports": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(scan_resp.status(), StatusCode::ACCEPTED);
    let scan_json: serde_json::Value = scan_resp.json().await.unwrap();
    let scan_id = scan_json["scan_id"].as_str().unwrap().to_string();
    assert!(!scan_id.is_empty());

    // 2. Unknown scan id -> 404.
    let missing = client
        .get(format!(
            "http://{addr}/api/v1/detection/scan/does-not-exist"
        ))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // 3. Poll until done (scan runs async; virtual device answers fast).
    let mut scan: serde_json::Value = serde_json::json!({});
    for _ in 0..120 {
        scan = client
            .get(format!("http://{addr}/api/v1/detection/scan/{scan_id}"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if scan["status"] == "done" {
            break;
        }
        assert_ne!(
            scan["status"], "failed",
            "detection scan failed: {}",
            scan["error"]
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(scan["status"], "done");
    let candidates = scan["candidates"].as_array().unwrap();
    assert!(
        !candidates.is_empty(),
        "scan must find at least the virtual RX-12K"
    );
    let rx_idx = candidates
        .iter()
        .position(|c| c["profile_id"] == "ruixu_rx12k_saj_h2")
        .expect("RX-12K candidate must be present");
    let rx = &candidates[rx_idx];
    // Exact contract shape for a candidate.
    assert_eq!(rx["kind"], "inverter");
    assert_eq!(rx["port"], format!("127.0.0.1:{virt_port}"));
    assert_eq!(rx["transport"], "modbus_tcp");
    assert_eq!(rx["baud"], 9600);
    assert_eq!(rx["unit_id"], 1);
    let conf = rx["confidence"].as_f64().unwrap();
    assert!(
        (0.0..=1.0).contains(&conf) && conf >= 0.70,
        "RX-12K confidence must be >= 0.70, got {conf}"
    );
    assert!(rx["evidence"].as_array().unwrap().len() >= 2);
    assert!(rx["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e.as_str().unwrap_or("").contains("grid_frequency")));

    // 4. Confirm with an out-of-range index -> 400, nothing written.
    let bad_idx = client
        .post(format!("http://{addr}/api/v1/detection/confirm"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": 999 }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_idx.status(), StatusCode::BAD_REQUEST);
    // Phase 2 #12: first-run defaults ship an empty device list, so
    // a failed confirm must leave zero devices behind.
    assert_eq!(state.config.load().devices.len(), 0);

    // 5. Confirm the RX-12K candidate -> 201 + created device.
    let confirm = client
        .post(format!("http://{addr}/api/v1/detection/confirm"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": rx_idx }))
        .send()
        .await
        .unwrap();
    assert_eq!(confirm.status(), StatusCode::CREATED);
    let body: serde_json::Value = confirm.json().await.unwrap();
    let device = &body["device"];
    assert_eq!(device["profile_id"], "ruixu_rx12k_saj_h2");
    assert_eq!(device["id"], "detected-ruixu_rx12k_saj_h2");
    assert_eq!(device["transport"]["type"], "modbus_tcp");
    assert_eq!(device["transport"]["host"], "127.0.0.1");
    assert_eq!(device["transport"]["port"], virt_port);
    assert_eq!(device["transport"]["unit_id"], 1);
    assert_eq!(device["enabled"], true);
    // Wizard-detected devices are read-only until deliberately enabled.
    assert_eq!(device["allow_writes"], false);
    // Phase 3 #19: the scan match IS the verification — the confirm
    // response carries the row, for this device only.
    let mv = &body["map_verified"];
    assert_eq!(mv["device_id"], "detected-ruixu_rx12k_saj_h2");
    assert_eq!(mv["profile_id"], "ruixu_rx12k_saj_h2");
    assert_eq!(mv["method"], "live-scan");
    assert_eq!(mv["scan_id"], scan_id);
    assert!(mv["confidence"].as_f64().unwrap() >= 0.70);
    assert!(!mv["evidence"].as_array().unwrap().is_empty());
    // Phase 3 #18: no shipped profile declares a generator
    // dry-contact register, so there is no AGS pre-fill to apply.
    assert!(body["ags_prefill"].is_null());

    // 6. Device is persisted in config (same save path as PUT /config).
    let cfg: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cfg["devices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["id"] == "detected-ruixu_rx12k_saj_h2"));
    let saved = state.storage.load_config().unwrap().unwrap();
    assert!(saved
        .devices
        .iter()
        .any(|d| d.id == "detected-ruixu_rx12k_saj_h2"));

    // 7. Confirming the same candidate again -> 409 (no duplicate device).
    let again = client
        .post(format!("http://{addr}/api/v1/detection/confirm"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": rx_idx }))
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::CONFLICT);
    // Empty first-run defaults (Phase 2 #12) + the one confirmed
    // device = 1; the duplicate confirm must not add a second.
    assert_eq!(state.config.load().devices.len(), 1);

    // 8. Phase 3 #19: the verification row is listed, and the shipped
    // profile YAML is untouched (still register_map_verified: false).
    let verifs: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/detection/verifications"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rows = verifs["verifications"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["device_id"], "detected-ruixu_rx12k_saj_h2");
    assert_eq!(rows[0]["method"], "live-scan");
    assert_eq!(rows[0]["current"], true);
    let prof = state.profiles.get("ruixu_rx12k_saj_h2").unwrap();
    assert!(!prof.register_map_verified);

    // 9. Phase 3 #19: with ONLY read_only_mode off + per-device
    // allow_writes on (the manual unverified-writes opt-in stays
    // OFF), a setting write to the scan-verified device applies —
    // the live scan lifted the map gate, nothing else.
    assert!(!state.config.load().control.allow_unverified_register_writes);
    let mut enabled_cfg = (*state.config.load()).clone();
    enabled_cfg.read_only_mode = false;
    enabled_cfg.control.allow_ui_writes = true;
    enabled_cfg.control.allow_rest_writes = true;
    enabled_cfg.control.allow_automation_writes = true;
    enabled_cfg.devices[0].allow_writes = true;
    let put_cfg = client
        .put(format!("http://{addr}/api/v1/config"))
        .bearer_auth(&tok)
        .json(&enabled_cfg)
        .send()
        .await
        .unwrap();
    assert_eq!(put_cfg.status(), StatusCode::OK);
    let write = client
        .put(format!(
            "http://{addr}/api/v1/settings/detected-ruixu_rx12k_saj_h2/work_mode"
        ))
        .bearer_auth(&tok)
        .json(&serde_json::json!({ "value": 1.0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(write.status(), StatusCode::OK);
    let write_body: serde_json::Value = write.json().await.unwrap();
    assert_eq!(write_body["status"], "APPLIED");
    // work_mode is App Mode 0x3647 = 13895 in the SAJ H2 proxy map
    // (the old map's 13824 was the settings-block start, not the
    // app-mode register).
    assert_eq!(bank.read().await.holding.get(&13895), Some(&1));

    let _ = std::fs::remove_dir_all(&dir);
}
