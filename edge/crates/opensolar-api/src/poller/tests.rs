#[allow(unused_imports)]
use super::*;
use crate::state::ConfigCell;
use opensolar_automation::AutomationEngine;
use opensolar_core::AppConfig;
use opensolar_drivers::WritePipeline;
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU16};
use std::sync::Mutex as StdMutex;
use tokio::sync::{broadcast, RwLock};

pub(super) async fn spawn_delayed_modbus_tcp(first_req_delay: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut first = true;
                let mut mbap = [0u8; 7];
                while sock.read_exact(&mut mbap).await.is_ok() {
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let len = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let unit_id = mbap[6];
                    if !(2..=260).contains(&len) {
                        break;
                    }
                    let mut pdu = vec![0u8; len - 1];
                    if sock.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    if first {
                        first = false;
                        tokio::time::sleep(first_req_delay).await;
                    }
                    let fc = pdu[0];
                    let count = u16::from_be_bytes([pdu[3], pdu[4]]) as usize;
                    let mut resp_pdu = Vec::with_capacity(2 + count * 2);
                    resp_pdu.push(fc);
                    resp_pdu.push((count * 2) as u8);
                    resp_pdu.resize(2 + count * 2, 0);
                    let resp_len = (resp_pdu.len() + 1) as u16;
                    let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&resp_len.to_be_bytes());
                    frame.push(unit_id);
                    frame.extend_from_slice(&resp_pdu);
                    if sock.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}
#[tokio::test]
pub(super) async fn poll_devices_runs_distinct_buses_concurrently() {
    let port1 = spawn_delayed_modbus_tcp(Duration::from_millis(160)).await;
    let port2 = spawn_delayed_modbus_tcp(Duration::from_millis(160)).await;
    let profiles = ProfileRegistry::load(None).unwrap();
    let arb = BusArbitrator::new();

    let devices = vec![
        DeviceConfig {
            id: "inv_bus_1".into(),
            name: "Inverter 1".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port: port1,
                unit_id: 1,
            },
        },
        DeviceConfig {
            id: "inv_bus_2".into(),
            name: "Inverter 2".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port: port2,
                unit_id: 1,
            },
        },
    ];

    let t0 = Instant::now();
    let (invs, _, _) = poll_devices_concurrent_by_bus(&devices, &profiles, &arb).await;
    let elapsed = t0.elapsed();

    assert_eq!(invs.len(), 2);
    assert_eq!(invs[0].id, "inv_bus_1");
    assert_eq!(invs[1].id, "inv_bus_2");
    assert!(invs[0].online && invs[1].online);
    assert!(
        elapsed < Duration::from_millis(290),
        "Two distinct buses with 160ms latency each must poll concurrently (<290ms), took {:?}",
        elapsed
    );
}
#[tokio::test]
pub(super) async fn refresh_settings_cache_preserves_last_good_values_on_modbus_failure() {
    let dir = std::env::temp_dir().join(format!("osp_scache_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
    let profiles = Arc::new(ProfileRegistry::load(None).unwrap());
    let auth = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());

    // Point device at an unreachable local port (connection refused immediately)
    let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = closed_listener.local_addr().unwrap().port();
    drop(closed_listener);

    let cfg = AppConfig {
        devices: vec![DeviceConfig {
            id: "inv_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port: dead_port,
                unit_id: 1,
            },
        }],
        ..AppConfig::default()
    };

    let (tx, _) = broadcast::channel(8);
    let (mqtt_pub_tx, _rx) = mpsc::channel(8);
    let (ws_tx, _) = broadcast::channel(8);
    let state = SharedState {
        config: ConfigCell::new(cfg),
        profiles,
        storage,
        latest: RwLock::new(None),
        latest_ws: RwLock::new(None),
        ws_tx,
        live_ring: RwLock::new(VecDeque::new()),
        settings_cache: RwLock::new(Some(vec![DeviceSettingState {
            device_id: "inv_1".into(),
            device_name: "RUiXU RX-12K".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            key: "work_mode".into(),
            label: "Work Mode".into(),
            category: "mode".into(),
            unit: None,
            description: None,
            address: 13895, // work_mode = App Mode 0x3647
            current_value: Some(2.0),
            current_label: Some("Backup".into()),
            min: Some(0.0),
            max: Some(3.0),
            scale: 1.0,
            enum_values: Default::default(),
            eeprom_cooldown_s: 60,
            cooldown_remaining_s: 0,
            writes_today: 0,
            daily_write_limit: 20,
            writable: false,
        }])),
        tx,
        mqtt_connected: Arc::new(AtomicBool::new(false)),
        write_pipeline: WritePipeline::new(BusArbitrator::new()),
        automation_engine: RwLock::new(AutomationEngine::default()),
        automation_rules: RwLock::new(Vec::new()),
        forecast: RwLock::new(None),
        spot_schedule: RwLock::new(None),
        offgrid_ags: RwLock::new(AgsController::new(Default::default())),
        offgrid_can_bms: RwLock::new(VirtualCanBmsEngine::default()),
        offgrid_loads: RwLock::new(OffGridLoadManager::default()),
        offgrid_local_alerts: RwLock::new(LocalAlertManager::default()),
        offgrid_hw_guard: Arc::new(StdMutex::new(HardwareGuardEngine::default())),
        mqtt_pub_tx,
        http_client: opensolar_core::shared_http_client(),
        auth,
        data_dir: dir.clone(),
        detection_scans: RwLock::new(HashMap::new()),
        tailscale_login: Arc::new(TailscaleLoginManager::new()),
        ota_lock: tokio::sync::Mutex::new(()),
        voice_turn_lock: tokio::sync::Mutex::new(()),
        serving_port: AtomicU16::new(8080),
    };

    let refreshed = refresh_settings_cache(&state).await;
    let wm = refreshed
        .iter()
        .find(|s| s.device_id == "inv_1" && s.key == "work_mode")
        .expect("work_mode setting must be present");
    assert_eq!(
        wm.current_value,
        Some(2.0),
        "Transient Modbus failure must preserve last-good cached current_value"
    );
    assert_eq!(wm.current_label.as_deref(), Some("Backup"));

    let _ = std::fs::remove_dir_all(&dir);
}
pub(super) fn bare_snap() -> SiteSnapshot {
    SiteSnapshot {
        site_id: "home".into(),
        site_name: "Test".into(),
        timestamp: Utc::now(),
        stale: false,
        age_seconds: 0.0,
        totals: TotalsMetrics::default(),
        inverters: vec![],
        battery_bank: BatteryBankMetrics::default(),
        system: Default::default(),
        active_tou_tier: None,
        active_tou_rate_usd: None,
    }
}
#[test]
pub(super) fn flush_buffer_respects_configured_interval_not_snapshot_count() {
    let t0 = Instant::now();
    let interval = Duration::from_secs(300);
    let mut buf = FlushBuffer::new(t0);
    // 100 snapshots inside the interval: old code flushed at 30.
    for i in 0..100 {
        assert!(buf
            .push(
                HistoryPoint::from_snapshot(&bare_snap()),
                t0 + Duration::from_secs(i),
                interval
            )
            .is_none());
    }
    let batch = buf
        .push(
            HistoryPoint::from_snapshot(&bare_snap()),
            t0 + interval,
            interval,
        )
        .expect("interval elapsed flushes");
    assert_eq!(batch.len(), 101);
    // Requeue (flusher busy) retries on the very next tick.
    buf.requeue(batch, t0 + interval, interval);
    let retry = buf
        .push(
            HistoryPoint::from_snapshot(&bare_snap()),
            t0 + interval + Duration::from_secs(2),
            interval,
        )
        .expect("requeued batch retries immediately");
    assert_eq!(retry.len(), 102);
}
#[tokio::test]
pub(super) async fn poller_tick_not_blocked_by_simulated_sd_stall_flush() {
    use std::sync::atomic::AtomicUsize;
    let flushed = Arc::new(AtomicUsize::new(0));
    let flushed_worker = Arc::clone(&flushed);
    // Simulated SD stall: each flush blocks a thread for 400ms.
    let (tx, _flush_handle) = spawn_flush_worker(move |_job| {
        let flushed = Arc::clone(&flushed_worker);
        async move {
            tokio::task::spawn_blocking(move || {
                std::thread::sleep(Duration::from_millis(400));
                flushed.fetch_add(1, Ordering::SeqCst);
            })
            .await
            .unwrap();
        }
    });
    let t0 = Instant::now();
    tx.try_send(FlushJob::Snapshots {
        batch: vec![HistoryPoint::from_snapshot(&bare_snap())],
        today: DailyEnergyTotals::new(chrono::NaiveDate::from_ymd_opt(2026, 12, 27).unwrap()),
    })
    .unwrap();
    // Simulated poll ticks keep their cadence during the stall.
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "poll ticks stalled behind flush: {:?}",
        t0.elapsed()
    );
    assert_eq!(flushed.load(Ordering::SeqCst), 0, "flush still stalled");
    // ...and the batch does land once the stall clears.
    for _ in 0..100 {
        if flushed.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(flushed.load(Ordering::SeqCst), 1);
}
