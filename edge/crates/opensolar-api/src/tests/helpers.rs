#[allow(unused_imports)]
use super::*;

pub(crate) fn make_test_state(dir: &std::path::Path) -> Arc<SharedState> {
    std::fs::create_dir_all(dir).unwrap();
    let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
    let cfg = AppConfig::default();
    storage.save_config(&cfg).unwrap();
    let profiles = Arc::new(ProfileRegistry::load(None).unwrap());
    let auth = Arc::new(EdgeAuthManager::load_or_init(dir, &storage).unwrap());
    let (tx, _) = broadcast::channel::<Arc<SiteSnapshot>>(16);
    let (ws_tx, _) = broadcast::channel::<axum::extract::ws::Utf8Bytes>(16);
    let (mqtt_pub_tx, _mqtt_pub_rx) = mpsc::channel::<MqttPublishCommand>(16);
    Arc::new(SharedState {
        config: state::ConfigCell::new(cfg),
        profiles,
        storage,
        latest: RwLock::new(Some(Arc::new(SiteSnapshot {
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
        }))),
        latest_ws: RwLock::new(None),
        ws_tx,
        live_ring: RwLock::new(VecDeque::with_capacity(16)),
        settings_cache: RwLock::new(None),
        tx,
        mqtt_connected: Arc::new(AtomicBool::new(false)),
        write_pipeline: WritePipeline::new(BusArbitrator::new()),
        automation_engine: RwLock::new(AutomationEngine::new()),
        automation_rules: RwLock::new(vec![]),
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
        data_dir: dir.to_path_buf(),
        detection_scans: RwLock::new(HashMap::new()),
        tailscale_login: Arc::new(TailscaleLoginManager::new()),
        ota_lock: tokio::sync::Mutex::new(()),
        voice_turn_lock: tokio::sync::Mutex::new(()),
        serving_port: std::sync::atomic::AtomicU16::new(8080),
    })
}
pub(super) async fn spawn_test_server(state: Arc<SharedState>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = build_api_router(state);
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });
    addr
}
