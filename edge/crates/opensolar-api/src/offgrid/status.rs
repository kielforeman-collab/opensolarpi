#[allow(unused_imports)]
use super::*;

#[derive(Debug, Serialize)]
pub struct OffGridDashboardResponse {
    pub config: OffGridConfig,
    pub ags: AgsStatus,
    pub can_bms: VirtualCanBmsStatus,
    pub loads: LoadManagerStatus,
    pub autonomy: AutonomyForecast,
    pub diagnostics: OffGridHealthReport,
    pub backups: BackupInventory,
    // Phase 6 Whole-Homestead Off-Grid OS fields
    pub parallel_stack: ParallelStackReport,
    pub homestead: HomesteadSensorSnapshot,
    pub local_alerts: LocalAlertingStatus,
    pub hardware_guard: HardwareGuardStatus,
}
pub async fn get_offgrid_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let forecast = state.forecast.read().await.clone();
    let now = Utc::now();

    let storage = Arc::clone(&state.storage);
    let from_24h = (now - chrono::Duration::hours(24)).timestamp();
    let to_now = now.timestamp();
    let data_dir = state.data_dir.clone();
    let backup_cfg = cfg.offgrid.backup.clone();
    let (history, backups) = tokio::task::spawn_blocking(move || {
        let hist = storage
            .query_history(from_24h, to_now, 60)
            .unwrap_or_default();
        let bks = list_backups(&data_dir, &backup_cfg);
        (hist, bks)
    })
    .await
    .unwrap_or_else(|_| {
        (
            Vec::new(),
            list_backups(&state.data_dir, &cfg.offgrid.backup),
        )
    });

    let ags = {
        let a = state.offgrid_ags.read().await;
        a.status(&cfg.offgrid.ags, snap.as_deref(), cfg.tz_offset_hours, now)
    };
    let can_bms = {
        let c = state.offgrid_can_bms.read().await;
        c.status(&cfg.offgrid.can_bms, snap.as_deref())
    };
    let loads = {
        let l = state.offgrid_loads.read().await;
        l.status(&cfg.offgrid.load_shedding, snap.as_deref(), now)
    };
    let autonomy =
        compute_autonomy_forecast(&cfg.offgrid, snap.as_deref(), &history, forecast.as_ref());
    let diagnostics = evaluate_offgrid_diagnostics(snap.as_deref(), &history, now);
    // VE.Direct shunt (item #27): when a shunt port is configured and attached,
    // read one live block from it and feed the parsed reading into telemetry.
    // Any failure (port unreadable, silent device, garbled block) falls back
    // to fused inverter/BMS telemetry — never to stale or fake shunt data.
    // The read is capped so a silent port cannot stall the status endpoint.
    // Phase 1.2: persistent VE.Direct reader — latest complete
    // block from the cache, no serial-port reopen per status poll.
    if !cfg.offgrid.shunt.enabled {
        // §3.7#2: disabling the shunt stops its persistent reader
        // instead of leaving it reconnecting/logging every 2 s.
        opensolar_offgrid::stop_live_shunt_reader();
    }
    // Async existence check (§3.7#7): Path::exists() is a blocking
    // stat on the async worker.
    let shunt_port_present = cfg.offgrid.shunt.enabled
        && tokio::fs::try_exists(&cfg.offgrid.shunt.vedirect_port)
            .await
            .unwrap_or(false);
    let live_shunt = if shunt_port_present {
        let port = cfg.offgrid.shunt.vedirect_port.clone();
        let reading = read_live_shunt_cached(&port).await;
        if reading.is_none() {
            tracing::warn!(
                "VE.Direct shunt on {port} has no fresh block — falling back to fused inverter/BMS telemetry"
            );
        }
        reading
    } else {
        None
    };
    let parallel_stack =
        evaluate_parallel_stack(&cfg.offgrid.shunt, snap.as_deref(), now, live_shunt);
    let homestead =
        poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
    let local_alerts = {
        let la = state.offgrid_local_alerts.read().await;
        la.status(&cfg.offgrid.local_alerts)
    };
    // StdMutex + Path::exists() inside status() run on the
    // blocking pool, not the async worker (§3.7#7). On a (never
    // expected) blocking-task failure, recompute inline rather
    // than fabricating a status.
    let hardware_guard = {
        let hw = Arc::clone(&state.offgrid_hw_guard);
        let guard_cfg = cfg.offgrid.hardware_guard.clone();
        let can_iface = cfg.offgrid.can_bms.interface.clone();
        let snap_for_guard = snap.clone();
        match tokio::task::spawn_blocking(move || {
            let hw = hw.lock().unwrap_or_else(|e| e.into_inner());
            hw.status(&guard_cfg, &can_iface, snap_for_guard.as_deref(), now)
        })
        .await
        {
            Ok(status) => status,
            Err(e) => {
                tracing::warn!("hardware guard status task failed: {e}");
                let hw = state
                    .offgrid_hw_guard
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                hw.status(
                    &cfg.offgrid.hardware_guard,
                    &cfg.offgrid.can_bms.interface,
                    snap.as_deref(),
                    now,
                )
            }
        }
    };

    Json(OffGridDashboardResponse {
        config: cfg.offgrid.clone(),
        ags,
        can_bms,
        loads,
        autonomy,
        diagnostics,
        backups,
        parallel_stack,
        homestead,
        local_alerts,
        hardware_guard,
    })
    .into_response()
}
