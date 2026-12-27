#[allow(unused_imports)]
use super::*;

/// Phase 3 #21 — POST /api/v1/alerts/events/:id/resolve flips the
/// stored `resolved` flag (idempotent) and 404s an unknown id.
#[tokio::test]
pub(super) async fn alert_events_resolve_endpoint_marks_resolved() {
    let dir = std::env::temp_dir().join(format!("osp_alert_resolve_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    state
        .storage
        .record_alert("warning", "Low SOC", "Battery below 20%")
        .unwrap();
    let list: Vec<serde_json::Value> = client
        .get(format!("http://{addr}/api/v1/alerts/events"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["resolved"], false);
    let id = list[0]["id"].as_i64().unwrap();

    // Unknown id -> 404.
    let r404 = client
        .post(format!(
            "http://{addr}/api/v1/alerts/events/{}/resolve",
            id + 999
        ))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(r404.status(), StatusCode::NOT_FOUND);

    // Resolve -> 200, newly_resolved true; GET shows resolved.
    let r1 = client
        .post(format!("http://{addr}/api/v1/alerts/events/{id}/resolve"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let b1: serde_json::Value = r1.json().await.unwrap();
    assert_eq!(b1["ok"], true);
    assert_eq!(b1["newly_resolved"], true);

    // Second resolve -> still 200, newly_resolved false (idempotent).
    let r2 = client
        .post(format!("http://{addr}/api/v1/alerts/events/{id}/resolve"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let b2: serde_json::Value = r2.json().await.unwrap();
    assert_eq!(b2["newly_resolved"], false);

    let list2: Vec<serde_json::Value> = client
        .get(format!("http://{addr}/api/v1/alerts/events"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list2[0]["resolved"], true);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn get_history_caps_span_to_7_days_and_5000_points() {
    let dir = std::env::temp_dir().join(format!("osp_hist_cap_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let now_ts = Utc::now().timestamp();

    // Seed 6,000 raw 1-second points within a 2-hour window
    let mut batch = Vec::with_capacity(6_000);
    for i in 0..6_000i64 {
        batch.push(SiteSnapshot {
            site_id: "test-site".into(),
            site_name: "Test Site".into(),
            timestamp: chrono::DateTime::<Utc>::from_timestamp(now_ts - 6_000 + i, 0).unwrap(),
            stale: false,
            age_seconds: 0.0,
            totals: opensolar_core::TotalsMetrics {
                pv_power_w: 1500.0,
                load_power_w: 900.0,
                battery_soc_pct: 80.0,
                battery_voltage_v: 53.0,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: Default::default(),
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        });
    }
    state.storage.flush_snapshots(&batch).unwrap();

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // 1. Requesting a 30-day window with step=1 must be clamped to <= 7 days and step >= ceil(7d/5000)
    let resp_wide = client
        .get(format!(
            "http://{addr}/api/v1/history?from={}&to={}&step=1",
            now_ts - 30 * 86_400,
            now_ts
        ))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_wide.status(), StatusCode::OK);
    let wide_json: serde_json::Value = resp_wide.json().await.unwrap();
    let wide_span = wide_json["to"].as_i64().unwrap() - wide_json["from"].as_i64().unwrap();
    assert!(
        wide_span <= 7 * 86_400,
        "GET /history must clamp span to <= 7 days, got {wide_span}s"
    );
    assert!(wide_json["step"].as_i64().unwrap() >= 121);
    assert!(wide_json["points"].as_array().unwrap().len() <= 5_000);

    // 2. Requesting 6,000 points at step=1 must still return <= 5,000 points
    let resp_dense = client
        .get(format!(
            "http://{addr}/api/v1/history?from={}&to={}&step=1",
            now_ts - 6_000,
            now_ts
        ))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_dense.status(), StatusCode::OK);
    let dense_json: serde_json::Value = resp_dense.json().await.unwrap();
    let pts = dense_json["points"].as_array().unwrap();
    assert!(
        pts.len() <= 5_000,
        "GET /history must cap returned points to <= 5,000, got {}",
        pts.len()
    );
    assert!(!pts.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn get_settings_serves_cached_copy_without_blocking_on_modbus() {
    let dir = std::env::temp_dir().join(format!("osp_settings_cache_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // Populate warm settings cache with a known setting snapshot
    *state.settings_cache.write().await = Some(vec![DeviceSettingState {
        device_id: "inv_cached".into(),
        device_name: "Cached Inverter".into(),
        profile_id: "ruixu_rx12k_saj_h2".into(),
        key: "work_mode".into(),
        label: "Work Mode".into(),
        category: "Mode".into(),
        unit: None,
        description: Some("Cached setting".into()),
        address: 13895, // work_mode = App Mode 0x3647
        current_value: Some(2.0),
        current_label: Some("Backup".into()),
        min: Some(0.0),
        max: Some(2.0),
        scale: 1.0,
        enum_values: Default::default(),
        eeprom_cooldown_s: 60,
        cooldown_remaining_s: 0,
        writes_today: 0,
        daily_write_limit: 20,
        writable: false,
    }]);

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    let t0 = std::time::Instant::now();
    let resp = client
        .get(format!("http://{addr}/api/v1/settings"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(200),
        "Cached GET /settings must return immediately without Modbus roundtrip"
    );
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["settings"][0]["device_id"], "inv_cached");
    assert_eq!(body["settings"][0]["current_value"], 2.0);

    let _ = std::fs::remove_dir_all(&dir);
}
/// Poller-death simulation (Phase 4 #24): there is no test harness
/// that runs a real poller to death, so the simulation seeds exactly
/// the state a dead poller leaves behind — a `latest` snapshot whose
/// timestamp stops advancing — and asserts every serving path treats
/// it as unknown, never as the last good value.
#[tokio::test]
pub(super) async fn metrics_serves_stale_snapshot_as_unknown_after_threshold() {
    let dir = std::env::temp_dir().join(format!("osp_metrics_stale_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // Healthy-looking snapshot, timestamped 30 s ago: the poller died
    // mid-day with the sun up and the battery at 64%.
    let stale_snap = SiteSnapshot {
        site_id: "test-site".into(),
        site_name: "Test Site".into(),
        timestamp: Utc::now() - chrono::Duration::seconds(30),
        stale: false,
        age_seconds: 0.0,
        totals: opensolar_core::TotalsMetrics {
            battery_soc_pct: 64.0,
            battery_voltage_v: 52.8,
            pv_power_w: 2400.0,
            load_power_w: 1100.0,
            ..Default::default()
        },
        inverters: vec![opensolar_core::InverterMetrics {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            online: true,
            device_mode: "Online".into(),
            pv_total_power_w: 2400.0,
            grid_frequency_hz: 60.0,
            battery_soc_pct: 64.0,
            ..opensolar_core::InverterMetrics::default()
        }],
        battery_bank: opensolar_core::BatteryBankMetrics {
            soc_pct: 64.0,
            voltage_v: 52.8,
            ..Default::default()
        },
        system: Default::default(),
        active_tou_tier: None,
        active_tou_rate_usd: None,
    };
    *state.latest.write().await = Some(Arc::new(stale_snap));

    // 1. GET /api/v1/metrics serves stale + unknown, never last-good.
    let resp = client
        .get(format!("http://{addr}/api/v1/metrics"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["stale"], true, "daemon must mark the snapshot stale");
    assert!(
        body["age_seconds"].as_f64().unwrap() >= 30.0,
        "age_seconds must reflect the dead poller: {}",
        body["age_seconds"]
    );
    assert_eq!(body["totals"]["pv_power_w"], 0.0);
    assert_eq!(body["totals"]["load_power_w"], 0.0);
    assert_eq!(body["totals"]["battery_soc_pct"], 0.0);
    assert_eq!(body["totals"]["battery_voltage_v"], 0.0);
    assert_eq!(body["inverters"][0]["online"], false);
    assert_eq!(body["inverters"][0]["device_mode"], "Unknown");
    assert_eq!(body["inverters"][0]["pv_total_power_w"], 0.0);
    assert_eq!(body["battery_bank"]["soc_pct"], 0.0);

    // 2. GET /api/v1/metrics/topics serves zeroed values + staleness topics.
    let resp = client
        .get(format!("http://{addr}/api/v1/metrics/topics"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let topics: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(topics["total/pv_power"], 0.0);
    assert_eq!(topics["total/battery_state_of_charge"], 0.0);
    assert_eq!(topics["telemetry/stale"], true);
    assert!(topics["telemetry/age_seconds"].as_f64().unwrap() >= 30.0);

    // 3. GET /api/v1/health reports the staleness instead of a clean "ready".
    let resp = client
        .get(format!("http://{addr}/api/v1/health"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    let health: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(health["telemetry_ready"], true);
    assert_eq!(health["telemetry_stale"], true);
    assert!(health["telemetry_age_seconds"].as_f64().unwrap() >= 30.0);

    // 4. Fresh snapshot (poller alive) is served normally — control case.
    *state.latest.write().await = Some(Arc::new(SiteSnapshot {
        site_id: "test-site".into(),
        site_name: "Test Site".into(),
        timestamp: Utc::now(),
        stale: false,
        age_seconds: 0.0,
        totals: opensolar_core::TotalsMetrics {
            battery_soc_pct: 64.0,
            battery_voltage_v: 52.8,
            pv_power_w: 2400.0,
            load_power_w: 1100.0,
            ..Default::default()
        },
        inverters: vec![],
        battery_bank: Default::default(),
        system: Default::default(),
        active_tou_tier: None,
        active_tou_rate_usd: None,
    }));
    let resp = client
        .get(format!("http://{addr}/api/v1/metrics"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["stale"], false);
    assert_eq!(body["totals"]["pv_power_w"], 2400.0);
    assert_eq!(body["totals"]["battery_soc_pct"], 64.0);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn shutdown_flushes_buffered_telemetry_and_daily_totals() {
    // Phase 1.2 graceful shutdown: with a long flush interval the
    // poller buffers snapshots in RAM; the shutdown signal must
    // flush them (and today's totals) before the task ends —
    // SIGTERM must not lose the last flush interval.
    let dir = std::env::temp_dir().join(format!("osp_shutdown_flush_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    state.config.update(|c| {
        c.poll_interval_ms = 500;
        c.storage_flush_interval_s = 300;
    });
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let handle = poller::spawn_poller(Arc::clone(&state), shutdown_rx);
    // Let a few ticks buffer snapshots (no interval flush at 300 s).
    tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
    let before = state
        .storage
        .query_history(Utc::now().timestamp() - 60, Utc::now().timestamp() + 60, 1)
        .unwrap();
    shutdown_tx.send(true).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), handle)
        .await
        .expect("poller must finish shutdown flush promptly")
        .unwrap();
    let after = state
        .storage
        .query_history(Utc::now().timestamp() - 60, Utc::now().timestamp() + 60, 1)
        .unwrap();
    assert!(
        after.len() > before.len(),
        "shutdown must flush buffered snapshots (before {}, after {})",
        before.len(),
        after.len()
    );
    let days = state.storage.query_daily_totals(1).unwrap();
    assert!(!days.is_empty(), "shutdown must flush today's totals");
    // WAL checkpoint (main's post-poller shutdown step) succeeds.
    state.storage.checkpoint_wal_async().await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
