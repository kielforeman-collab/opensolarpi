// Test setup mutates a Default config field by field for readability.
#![allow(clippy::field_reassign_with_default)]

#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn verified_write_pipeline_enforces_safety_diff_and_eeprom_cooldown() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    {
        let mut b = bank.write().await;
        b.holding.insert(13895, 0); // work_mode = Self-Use (0x3647)
        b.holding.insert(13892, 80); // battery_on_grid_discharge_depth = 80 % (0x3644)
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let bind = format!("127.0.0.1:{port}");
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        let _ = serve_modbus_tcp(&bind, srv_bank).await;
    });
    tokio::time::sleep(Duration::from_millis(40)).await;

    let reg = ProfileRegistry::load(None).unwrap();
    let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
    for s in &mut profile.settings {
        s.verify_delay_ms = 10; // fast tests
        s.eeprom_cooldown_s = 60;
    }

    let dev = DeviceConfig {
        id: "inverter_1".into(),
        name: "RUiXU RX-12K".into(),
        profile_id: profile.id.clone(),
        enabled: true,
        allow_writes: true,
        transport: TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        },
    };

    let mut cfg = AppConfig::default();
    cfg.read_only_mode = true;

    let pipeline = WritePipeline::new(BusArbitrator::new());

    // 1. Rejected when read_only_mode = true
    let req = WriteRequest {
        device_id: "inverter_1".into(),
        setting_key: "work_mode".into(),
        value: 1.0,
        source: WriteSource::Ui,
        dry_run: false,
        reason: None,
    };
    let res = pipeline
        .execute_write(&req, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res.status, WriteStatus::Rejected);

    // 2. Dry-run succeeds even when read_only_mode = true without writing register
    let dry_req = WriteRequest {
        dry_run: true,
        ..req.clone()
    };
    let res_dry = pipeline
        .execute_write(&dry_req, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res_dry.status, WriteStatus::DryRun);
    assert_eq!(res_dry.previous_value, Some(0.0));
    assert_eq!(bank.read().await.holding.get(&13895), Some(&0));

    // 3. Opt in to bidirectional control — still rejected because profile register map is unverified
    cfg.read_only_mode = false;
    cfg.control.allow_ui_writes = true;
    cfg.control.allow_rest_writes = true;
    cfg.control.allow_automation_writes = true;
    let res_unverified = pipeline
        .execute_write(&req, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res_unverified.status, WriteStatus::Rejected);
    assert!(res_unverified.message.contains("unverified"));

    // 3a. A live-scan verification for this device lifts the gate
    // WITHOUT the global opt-in (Phase 3 #19). A different setting
    // from step 5 so the work_mode expectations below stay intact.
    let verified_req = WriteRequest {
        setting_key: "battery_on_grid_discharge_depth".into(),
        value: 10.0,
        ..req.clone()
    };
    let res_verified = pipeline
        .execute_write(&verified_req, &cfg, &dev, &profile, true)
        .await;
    assert_eq!(res_verified.status, WriteStatus::Applied);
    assert!(!res_verified.message.contains("unverified"));

    // 3b. Explicitly acknowledge unverified register map after bench/modbus-scan check
    cfg.control.allow_unverified_register_writes = true;

    // 4. Out-of-bounds rejected
    let bad_req = WriteRequest {
        setting_key: "battery_on_grid_discharge_depth".into(),
        value: 999.0,
        ..req.clone()
    };
    assert_eq!(
        pipeline
            .execute_write(&bad_req, &cfg, &dev, &profile, false)
            .await
            .status,
        WriteStatus::Rejected
    );

    // 5. Verified write applies and reads back cleanly
    let res_ok = pipeline
        .execute_write(&req, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res_ok.status, WriteStatus::Applied);
    assert_eq!(res_ok.previous_value, Some(0.0));
    assert_eq!(res_ok.verified_value, Some(1.0));
    assert_eq!(bank.read().await.holding.get(&13895), Some(&1));

    // 6. Writing same value again skips EEPROM (Unchanged)
    let res_same = pipeline
        .execute_write(&req, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res_same.status, WriteStatus::Unchanged);

    // 7. Writing different value immediately hits EEPROM cooldown
    let req_flip = WriteRequest {
        value: 2.0,
        ..req.clone()
    };
    let res_cool = pipeline
        .execute_write(&req_flip, &cfg, &dev, &profile, false)
        .await;
    assert_eq!(res_cool.status, WriteStatus::CooldownBlocked);
    assert_eq!(bank.read().await.holding.get(&13895), Some(&1));
}
#[tokio::test]
pub(super) async fn execute_write_releases_bus_lock_during_verify_settle_delay() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    bank.write().await.holding.insert(13895, 0);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let bind = format!("127.0.0.1:{port}");
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        let _ = serve_modbus_tcp(&bind, srv_bank).await;
    });
    tokio::time::sleep(Duration::from_millis(40)).await;

    let reg = ProfileRegistry::load(None).unwrap();
    let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
    for s in &mut profile.settings {
        s.verify_delay_ms = 300; // deliberate settle sleep to test bus lock release
        s.eeprom_cooldown_s = 0;
    }
    let dev = DeviceConfig {
        id: "inverter_1".into(),
        name: "RUiXU RX-12K".into(),
        profile_id: profile.id.clone(),
        enabled: true,
        allow_writes: true,
        transport: TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        },
    };
    let mut cfg = AppConfig::default();
    cfg.read_only_mode = false;
    cfg.control.allow_ui_writes = true;
    cfg.control.allow_rest_writes = true;
    cfg.control.allow_automation_writes = true;
    cfg.control.allow_unverified_register_writes = true;

    let arb = BusArbitrator::new();
    let pipeline = WritePipeline::new(arb.clone());
    let req = WriteRequest {
        device_id: "inverter_1".into(),
        setting_key: "work_mode".into(),
        value: 1.0,
        source: WriteSource::Ui,
        dry_run: false,
        reason: None,
    };

    let p2 = pipeline.clone();
    let dev2 = dev.clone();
    let write_task =
        tokio::spawn(async move { p2.execute_write(&req, &cfg, &dev2, &profile, false).await });

    // Wait 40ms so the write transaction completes and enters the 300ms settle delay
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Bus lock MUST be acquirable well before the 300ms settle finishes
    let t0 = Instant::now();
    let guard = tokio::time::timeout(Duration::from_millis(120), arb.lock_bus(&dev.transport))
        .await
        .expect("Bus lock must NOT be held across verify_delay_ms settle sleep");
    drop(guard);
    assert!(t0.elapsed() < Duration::from_millis(120));

    let res = write_task.await.unwrap();
    assert_eq!(res.status, WriteStatus::Applied);
}
#[tokio::test]
pub(super) async fn concurrent_writes_to_same_device_serialize_and_both_verify_cleanly() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    bank.write().await.holding.insert(13895, 0);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let bind = format!("127.0.0.1:{port}");
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        let _ = serve_modbus_tcp(&bind, srv_bank).await;
    });
    tokio::time::sleep(Duration::from_millis(40)).await;

    let reg = ProfileRegistry::load(None).unwrap();
    let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
    for s in &mut profile.settings {
        s.verify_delay_ms = 120; // long enough that an unserialized concurrent writer would overwrite before verify
        s.eeprom_cooldown_s = 0;
    }
    let dev = DeviceConfig {
        id: "inverter_1".into(),
        name: "RUiXU RX-12K".into(),
        profile_id: profile.id.clone(),
        enabled: true,
        allow_writes: true,
        transport: TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        },
    };
    let mut cfg = AppConfig::default();
    cfg.read_only_mode = false;
    cfg.control.allow_ui_writes = true;
    cfg.control.allow_rest_writes = true;
    cfg.control.allow_automation_writes = true;
    cfg.control.allow_unverified_register_writes = true;

    let pipeline = WritePipeline::new(BusArbitrator::new());
    let req1 = WriteRequest {
        device_id: "inverter_1".into(),
        setting_key: "work_mode".into(),
        value: 1.0,
        source: WriteSource::Ui,
        dry_run: false,
        reason: None,
    };
    let req2 = WriteRequest {
        device_id: "inverter_1".into(),
        setting_key: "work_mode".into(),
        value: 2.0,
        source: WriteSource::Automation,
        dry_run: false,
        reason: None,
    };

    let (p1, c1, d1, pr1) = (pipeline.clone(), cfg.clone(), dev.clone(), profile.clone());
    let (p2, c2, d2, pr2) = (pipeline.clone(), cfg, dev, profile);

    let h1 = tokio::spawn(async move { p1.execute_write(&req1, &c1, &d1, &pr1, false).await });
    // Slight stagger so h1 enters settle sleep while h2 attempts to write the same register
    tokio::time::sleep(Duration::from_millis(25)).await;
    let h2 = tokio::spawn(async move { p2.execute_write(&req2, &c2, &d2, &pr2, false).await });

    let (r1, r2) = tokio::join!(h1, h2);
    let r1 = r1.unwrap();
    let r2 = r2.unwrap();

    assert_eq!(
        r1.status,
        WriteStatus::Applied,
        "First concurrent write must verify cleanly without Mismatch: {}",
        r1.message
    );
    assert_eq!(r1.verified_value, Some(1.0));
    assert_eq!(
        r2.status,
        WriteStatus::Applied,
        "Second concurrent write must serialize and verify cleanly: {}",
        r2.message
    );
    assert_eq!(r2.previous_value, Some(1.0));
    assert_eq!(r2.verified_value, Some(2.0));
    assert_eq!(bank.read().await.holding.get(&13895), Some(&2));
}
#[test]
pub(super) fn eeprom_guard_prunes_stale_days_and_caps_entries() {
    let mut g = EepromGuardState::default();
    g.daily_setting_writes
        .insert(("2020-01-01".into(), "dev".into(), "k".into()), 5);
    g.daily_device_writes
        .insert(("2020-01-01".into(), "dev".into()), 5);
    g.daily_setting_writes
        .insert(("2026-12-27".into(), "dev".into(), "k".into()), 2);
    for i in 0..(MAX_EEPROM_GUARD_ENTRIES + 5) {
        g.last_write
            .insert((format!("dev-{i}"), "k".into()), Instant::now());
    }
    g.prune("2026-12-27");
    assert_eq!(g.daily_setting_writes.len(), 1);
    assert!(g.daily_device_writes.is_empty());
    assert!(g.last_write.len() <= MAX_EEPROM_GUARD_ENTRIES);
}
#[test]
pub(super) fn settings_read_groups_coalesce_by_declared_blocks() {
    let reg = ProfileRegistry::load(None).unwrap();
    let rx = reg.get("ruixu_rx12k_saj_h2").unwrap();
    let groups = settings_read_groups(rx);
    assert_eq!(
        groups.len(),
        1,
        "RX-12K settings share one block: {groups:?}"
    );
    assert_eq!(groups[0].2.len(), rx.settings.len());
    let eg4 = reg.get("eg4_12000xp_luxpower").unwrap();
    let groups = settings_read_groups(eg4);
    let covered: usize = groups.iter().map(|g| g.2.len()).sum();
    assert_eq!(covered, eg4.settings.len(), "every setting grouped");
    assert!(
        groups.len() <= 6,
        "EG4 {} settings coalesce to <=6 transactions, got {}",
        eg4.settings.len(),
        groups.len()
    );
    for (start, count, _) in &groups {
        assert!(*count >= 1 && *count <= 125, "span {start}x{count}");
    }
}
/// Integration: reading all RX-12K settings is ONE Modbus
/// transaction (was one per setting), values decoded per setting.
#[tokio::test]
pub(super) async fn read_device_settings_coalesces_to_one_transaction() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let reg = ProfileRegistry::load(None).unwrap();
    let profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
    let bank: Arc<Mutex<HashMap<u16, u16>>> = Arc::new(Mutex::new(
        profile.settings.iter().map(|s| (s.address, 7u16)).collect(),
    ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let requests_srv = Arc::clone(&requests);
    let bank_srv = Arc::clone(&bank);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let requests = Arc::clone(&requests_srv);
            let bank = Arc::clone(&bank_srv);
            tokio::spawn(async move {
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    requests.fetch_add(1, Ordering::SeqCst);
                    let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                    let count = u16::from_be_bytes([pdu[3], pdu[4]]);
                    let mut resp = vec![pdu[0], (count * 2) as u8];
                    {
                        let bank = bank.lock().unwrap();
                        for i in 0..count {
                            let v = bank.get(&(start + i)).copied().unwrap_or(0);
                            resp.extend_from_slice(&v.to_be_bytes());
                        }
                    }
                    let mut frame = Vec::new();
                    frame.extend_from_slice(&mbap[0..2]);
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&((resp.len() + 1) as u16).to_be_bytes());
                    frame.push(mbap[6]);
                    frame.extend_from_slice(&resp);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let dev = DeviceConfig {
        id: "inverter_1".into(),
        name: "RUiXU RX-12K".into(),
        profile_id: profile.id.clone(),
        enabled: true,
        allow_writes: false,
        transport: TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        },
    };
    let cfg = AppConfig::default();
    let pipeline = WritePipeline::new(BusArbitrator::new());
    let states = pipeline
        .read_device_settings(&dev, &profile, &cfg, false)
        .await;
    assert_eq!(states.len(), profile.settings.len());
    assert!(
        states.iter().all(|s| s.current_value.is_some()),
        "all settings decoded from the coalesced span: {states:?}"
    );
    assert_eq!(
        requests.load(Ordering::SeqCst),
        1,
        "{} settings must coalesce into 1 transaction",
        profile.settings.len()
    );
}
