#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn get_offgrid_status_is_strictly_read_only() {
    let dir = std::env::temp_dir().join(format!("osp_offgrid_ro_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // Configure conditions that WOULD mutate every engine if evaluate()/tick() were called:
    // - AGS enabled & Running (started 10m ago) -> evaluate() would accrue runtime & fuel
    // - CAN-BMS cold temp 0.0°C (heater currently false) -> evaluate() would flip heater ON
    // - Load shedding enabled with low SOC 15% -> evaluate() would shed tiers
    // - HardwareGuard enabled with low voltage 44.0V & socketcan_tx_enabled -> tick() would TX CAN frames & arm LVD
    {
        let mut cfg = state.config.write().await;
        cfg.offgrid.ags.enabled = true;
        cfg.offgrid.load_shedding.enabled = true;
        cfg.offgrid.hardware_guard.socketcan_tx_enabled = true;
        cfg.offgrid.hardware_guard.critical_shutdown_voltage_v = 46.0;
    }
    {
        let mut ags = state.offgrid_ags.write().await;
        ags.state = opensolar_offgrid::AgsRunState::Running;
        ags.run_started_at = Some(Utc::now() - chrono::Duration::minutes(10));
        ags.last_tick_at = Utc::now() - chrono::Duration::minutes(5);
    }
    {
        let mut snap = state.latest.write().await;
        if let Some(s) = snap.as_mut().map(Arc::make_mut) {
            s.totals.battery_soc_pct = 15.0;
            s.totals.battery_voltage_v = 44.0;
            s.battery_bank.soc_pct = 15.0;
            s.battery_bank.voltage_v = 44.0;
            s.battery_bank.max_temp_c = 0.0;
        }
    }

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    let r1: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/offgrid/status"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let r2: serde_json::Value = client
        .get(format!("http://{addr}/api/v1/offgrid/status"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // AGS runtime & fuel must NOT accrue from GET
    assert_eq!(r1["ags"]["stats"]["total_runtime_hours"], 0.0);
    assert_eq!(r2["ags"]["stats"]["total_runtime_hours"], 0.0);
    assert_eq!(r2["ags"]["stats"]["total_fuel_consumed"], 0.0);

    // CAN-BMS heater hysteresis must NOT flip from GET
    assert_eq!(r1["can_bms"]["heater_pad_active"], false);
    assert_eq!(r2["can_bms"]["heater_pad_active"], false);

    // Load shedding tiers must NOT flip to shed from GET
    for tier in r2["loads"]["tiers"].as_array().unwrap() {
        assert_eq!(tier["shed"], false);
    }

    // Hardware guard must send ZERO CAN frames and NOT arm LVD from GET
    assert_eq!(r1["hardware_guard"]["can_tx_count"], 0);
    assert_eq!(r2["hardware_guard"]["can_tx_count"], 0);
    assert!(r2["hardware_guard"]["sniffer_frames"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(r2["hardware_guard"]["low_voltage_countdown_s"].is_null());

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn ags_unsupported_dry_contact_refuses_once_without_alert_loop() {
    let dir = std::env::temp_dir().join(format!("osp_ags_drycontact_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // Configure AGS enabled in InverterDryContact mode targeting a profile without generator_dry_contact_enable
    let mut cfg = (*state.config.load()).clone();
    cfg.offgrid.ags.enabled = true;
    cfg.offgrid.ags.relay_mode = opensolar_core::AgsRelayMode::InverterDryContact;
    cfg.offgrid.ags.relay_target = "inverter_1".into();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let ags_status = {
        let mut ags = state.offgrid_ags.write().await;
        ags.apply_manual_command("start", None, now);
        ags.evaluate(&cfg.offgrid.ags, snap.as_deref(), cfg.tz_offset_hours, now)
    };

    let mut last_ags_relay: Option<bool> = None;
    let mut unsupported_latched: Option<String> = None;

    // Run 6 consecutive supervisor ticks — must refuse ONCE and record ONLY 1 alert (no loop!)
    for tick in 0..6 {
        crate::offgrid::run_ags_actuation_tick(
            &state,
            &cfg,
            &ags_status,
            now + chrono::Duration::seconds(tick * 5),
            &mut last_ags_relay,
            &mut unsupported_latched,
        )
        .await;
    }

    let alerts = state.storage.recent_alerts(20).unwrap();
    assert_eq!(
        alerts.len(),
        1,
        "Unsupported InverterDryContact must emit exactly 1 refusal alert, not loop (got {})",
        alerts.len()
    );
    assert!(alerts[0].message.contains("generator_dry_contact_enable"));

    let fault = state.offgrid_ags.read().await.fault_reason.clone();
    assert!(
        fault
            .as_deref()
            .is_some_and(|r| r.contains("InverterDryContact")),
        "AGS fault_reason must clearly explain InverterDryContact refusal"
    );

    // PUT /api/v1/offgrid/config also rejects enabling unsupported InverterDryContact with 400
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let resp = reqwest::Client::new()
        .put(format!("http://{addr}/api/v1/offgrid/config"))
        .bearer_auth(&tok)
        .json(&cfg.offgrid)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}
/// AGS at the API level (Phase 4 #24): the supervisor's evaluate +
/// actuation tick run against a stale emergency-low snapshot must
/// leave the generator stopped and never energize the relay.
#[tokio::test]
pub(super) async fn ags_does_not_start_on_stale_snapshot_at_api_level() {
    let dir = std::env::temp_dir().join(format!("osp_ags_stale_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    let mut cfg = (*state.config.load()).clone();
    cfg.offgrid.ags.enabled = true;
    cfg.offgrid.ags.relay_mode = opensolar_core::AgsRelayMode::DryRun;
    cfg.offgrid.ags.start_soc_pct = 20.0;
    cfg.offgrid.ags.emergency_soc_pct = 12.0;
    let now = Utc::now();

    // Frozen emergency-low snapshot: poller died with SOC at 10%.
    *state.latest.write().await = Some(Arc::new(SiteSnapshot {
        site_id: "test-site".into(),
        site_name: "Test Site".into(),
        timestamp: now - chrono::Duration::seconds(30),
        stale: false,
        age_seconds: 0.0,
        totals: opensolar_core::TotalsMetrics {
            battery_soc_pct: 10.0,
            battery_voltage_v: 48.0,
            load_power_w: 900.0,
            ..Default::default()
        },
        inverters: vec![],
        battery_bank: Default::default(),
        system: Default::default(),
        active_tou_tier: None,
        active_tou_rate_usd: None,
    }));
    let snap = state.latest.read().await.clone();

    let ags_status = {
        let mut ags = state.offgrid_ags.write().await;
        ags.evaluate(&cfg.offgrid.ags, snap.as_deref(), cfg.tz_offset_hours, now)
    };
    assert_eq!(ags_status.state, opensolar_offgrid::AgsRunState::Stopped);
    assert!(!ags_status.relay_energized);
    assert!(ags_status.telemetry_stale);
    assert!(ags_status.active_reason.contains("Telemetry stale"));

    // One supervisor actuation tick: the relay must only ever be
    // established in the OFF state, never energized.
    let mut last_ags_relay: Option<bool> = None;
    let mut unsupported_latched: Option<String> = None;
    crate::offgrid::run_ags_actuation_tick(
        &state,
        &cfg,
        &ags_status,
        now,
        &mut last_ags_relay,
        &mut unsupported_latched,
    )
    .await;
    assert_eq!(
        last_ags_relay,
        Some(false),
        "stale input must never energize the AGS relay"
    );
    assert_eq!(state.offgrid_ags.read().await.stats.total_starts, 0);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn ags_interlocks_ignore_offline_fuel_and_inverter_temp_and_fire_on_manual_command(
) {
    let dir = std::env::temp_dir().join(format!("osp_ags_interlocks_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);

    // 1. Offline fuel sensor (returns simulated 62.0% / "offline-estimate") must NOT be treated as 62% full
    let mut cfg = (*state.config.load()).clone();
    cfg.offgrid.homestead.enabled = true;
    cfg.offgrid.homestead.fuel_tank_endpoint = Some("http://127.0.0.1:1/sensor/fuel".into());
    let offline_homestead = opensolar_offgrid::poll_homestead_sensors(
        &cfg.offgrid.homestead,
        &cfg.offgrid.ags,
        None,
        None,
    )
    .await;
    assert_eq!(offline_homestead.fuel_tank_source, "offline-estimate");
    let (trusted_fuel, gen_temp, warnings) =
        crate::offgrid::resolve_ags_interlock_inputs(&cfg, &offline_homestead);
    assert!(
        trusted_fuel.is_none(),
        "Offline/simulated 62% fallback must NOT satisfy the fuel interlock"
    );
    assert!(
        gen_temp.is_none(),
        "Inverter temperature must NOT be presented as a generator temperature interlock"
    );
    assert!(
        warnings.iter().any(|w| w.contains("unavailable/untrusted")),
        "Must surface warning when configured fuel sensor is offline: {:?}",
        warnings
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("No dedicated generator temperature sensor")),
        "Must surface warning when no generator temp sensor exists: {:?}",
        warnings
    );

    // 2. Live low-fuel sensor (5.0%) trips safety interlock IMMEDIATELY on POST /api/v1/offgrid/ags/command
    let fuel_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fuel_addr = fuel_listener.local_addr().unwrap();
    let fuel_router = axum::Router::new().route(
        "/sensor/fuel",
        axum::routing::get(|| async { axum::Json(serde_json::json!({ "value": 5.0 })) }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(fuel_listener, fuel_router).await;
    });

    {
        let mut c = state.config.write().await;
        c.offgrid.ags.enabled = true;
        c.read_only_mode = false;
        c.control.allow_ui_writes = true;
        c.offgrid.ags.min_fuel_cutoff_pct = 10.0;
        c.offgrid.homestead.enabled = true;
        c.offgrid.homestead.fuel_tank_endpoint = Some(format!("http://{fuel_addr}/sensor/fuel"));
    }

    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let resp = reqwest::Client::new()
        .post(format!("http://{addr}/api/v1/offgrid/ags/command"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({ "command": "start" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(
        body["status"]["state"], "cooling_down",
        "Manual start with live 5% fuel must trip low-fuel interlock immediately on command"
    );
    assert!(body["status"]["active_reason"]
        .as_str()
        .unwrap_or("")
        .contains("SAFETY INTERLOCK: Fuel level"));

    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 4 #31 + #28 (API level): the cabin beacon dispatch drives
/// the GPIO pin for real and reports the actual drive result, and
/// the off-grid status exposes per-sensor sources so the UI can
/// badge simulated values instead of presenting them as live.
#[tokio::test]
pub(super) async fn cabin_beacon_dispatch_reports_honest_gpio_and_homestead_sources_are_simulated()
{
    let dir = std::env::temp_dir().join(format!("osp_beacon_api_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // 1. Critical dispatch: mode goes Critical; this host has no
    // GPIO hardware, so delivered_live must be false, never faked.
    let resp = client
        .post(format!("http://{addr}/api/v1/offgrid/alerts/dispatch"))
        .bearer_auth(&tok)
        .json(&serde_json::json!({"channel": "cabin_beacon", "severity": "critical", "message": "test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["entry"]["delivered_live"], false);
    assert_eq!(body["status"]["cabin_beacon_mode"], "critical");
    assert_eq!(body["status"]["cabin_beacon_gpio_ok"], false);

    // 2. Silence mutes the mode.
    let sil = client
        .post(format!("http://{addr}/api/v1/offgrid/alerts/silence"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(sil.status(), StatusCode::OK);
    let sil_body: serde_json::Value = sil.json().await.unwrap();
    assert_eq!(sil_body["status"]["cabin_beacon_mode"], "silenced");

    // 3. Off-grid status: every homestead sensor is simulated by
    // default (no endpoints configured) and says so in its source.
    let st = client
        .get(format!("http://{addr}/api/v1/offgrid/status"))
        .bearer_auth(&tok)
        .send()
        .await
        .unwrap();
    assert_eq!(st.status(), StatusCode::OK);
    let st_body: serde_json::Value = st.json().await.unwrap();
    assert_eq!(
        st_body["homestead"]["cistern_source"],
        "simulated-homestead"
    );
    assert_eq!(
        st_body["homestead"]["fuel_tank_source"],
        "simulated-homestead"
    );
    assert_eq!(
        st_body["homestead"]["battery_room_source"],
        "simulated-ds18b20"
    );
    assert_eq!(
        st_body["homestead"]["barometric_source"],
        "simulated-homestead"
    );
    assert_eq!(
        st_body["homestead"]["outdoor_source"],
        "simulated-homestead"
    );
    assert_eq!(st_body["local_alerts"]["cabin_beacon_gpio_ok"], false);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn backup_download_is_auth_gated_and_streams_ospbak() {
    let dir = std::env::temp_dir().join(format!("osp_bak_dl_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // No token → 401 (the download is admin-gated, never public).
    let unauth = client
        .get(format!("http://{addr}/api/v1/offgrid/backup/download"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // With a session token → 200 + attachment .ospbak + sha header.
    let resp = client
        .get(format!("http://{addr}/api/v1/offgrid/backup/download"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let cd = resp
        .headers()
        .get(axum::http::header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cd.starts_with("attachment;"), "Content-Disposition: {cd}");
    assert!(cd.contains(".ospbak"), "Content-Disposition: {cd}");
    assert!(resp.headers().contains_key("x-backup-sha256"));
    let bytes = resp.bytes().await.unwrap();
    assert!(!bytes.is_empty(), "downloaded backup must not be empty");
    // A fresh backup must also have landed in the inventory.
    let cfg = state.config.load();
    let inv = opensolar_offgrid::list_backups(&dir, &cfg.offgrid.backup);
    assert_eq!(inv.backups.len(), 1);
    assert!(inv.backups[0].filename.ends_with(".ospbak"));

    let _ = std::fs::remove_dir_all(&dir);
}
