use crate::auth::EdgeAuthManager;
use crate::system::read_system_metrics;
use chrono::Utc;
use futures_util::future::join_all;
use opensolar_automation::AutomationEngine;
use opensolar_core::TailscaleLoginManager;
use opensolar_core::{
    active_tou_rate, AppConfig, AutomationRule, BatteryBankMetrics, BatteryPackMetrics,
    DailyEnergyTotals, DeviceConfig, DeviceKind, DeviceSettingState, EnergyIntegrator,
    ForecastReport, InverterMetrics, SiteSnapshot, TotalsMetrics,
};
use opensolar_drivers::{
    poll_battery_bms_with_bus, poll_inverter_with_bus, ProfileRegistry, WritePipeline,
};
use opensolar_hal::BusArbitrator;
use opensolar_mqtt::MqttPublishCommand;
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_plugins::SpotTariffSchedule;
use opensolar_storage::{HistoryPoint, Storage};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch, RwLock};

/// Phase 1.2 (audit 2.3): lock-free-ish config cell — the ArcSwap
/// pattern without a new dependency. Readers clone an
/// `Arc<AppConfig>` under a brief std RwLock read (no `.await`, no
/// deep clone of the whole config per 2 s/5 s tick); writers
/// clone-on-write and swap the Arc, so in-flight readers keep a
/// consistent snapshot and never block behind a writer persisting
/// to SQLite.
pub struct ConfigCell {
    inner: std::sync::RwLock<Arc<AppConfig>>,
    /// Serializes config WRITERS against each other (the F2 claim /
    /// F4 PUT-config races): held across validate+persist+publish,
    /// while readers stay lock-free on the Arc snapshot.
    write_lock: tokio::sync::Mutex<()>,
}

impl ConfigCell {
    pub fn new(cfg: AppConfig) -> Self {
        Self {
            inner: std::sync::RwLock::new(Arc::new(cfg)),
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Take the writer-serialization lock. Every config mutation
    /// path holds this across its read-modify-persist-publish cycle.
    pub async fn lock_writes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.write_lock.lock().await
    }

    /// Current config snapshot (cheap Arc clone).
    pub fn load(&self) -> Arc<AppConfig> {
        Arc::clone(&self.inner.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Replace the whole config; returns the stored snapshot.
    pub fn store(&self, cfg: AppConfig) -> Arc<AppConfig> {
        let arc = Arc::new(cfg);
        *self.inner.write().unwrap_or_else(|e| e.into_inner()) = Arc::clone(&arc);
        arc
    }

    /// Clone-on-write update: mutate a private copy, swap it in,
    /// return `(closure result, stored snapshot)` for persistence.
    /// The write lock is held only for the swap, never across I/O.
    /// Test-only write guard with the old `RwLock<AppConfig>`
    /// ergonomics: mutate a private clone, publish on drop.
    #[cfg(test)]
    pub async fn write(&self) -> ConfigWriteGuard<'_> {
        ConfigWriteGuard {
            cell: self,
            cfg: (*self.load()).clone(),
        }
    }

    pub fn update<R, F>(&self, f: F) -> (R, Arc<AppConfig>)
    where
        F: FnOnce(&mut AppConfig) -> R,
    {
        let mut next = (*self.load()).clone();
        let out = f(&mut next);
        let arc = self.store(next);
        (out, arc)
    }
}

#[cfg(test)]
pub struct ConfigWriteGuard<'a> {
    cell: &'a ConfigCell,
    cfg: AppConfig,
}

#[cfg(test)]
impl std::ops::Deref for ConfigWriteGuard<'_> {
    type Target = AppConfig;
    fn deref(&self) -> &AppConfig {
        &self.cfg
    }
}

#[cfg(test)]
impl std::ops::DerefMut for ConfigWriteGuard<'_> {
    fn deref_mut(&mut self) -> &mut AppConfig {
        &mut self.cfg
    }
}

#[cfg(test)]
impl Drop for ConfigWriteGuard<'_> {
    fn drop(&mut self) {
        self.cell.store(self.cfg.clone());
    }
}

pub struct SharedState {
    pub config: ConfigCell,
    pub profiles: Arc<ProfileRegistry>,
    pub storage: Arc<Storage>,
    pub latest: RwLock<Option<Arc<SiteSnapshot>>>,
    /// Last tick's pre-serialized WS `snapshot` frame (audit 2.3:
    /// serialize once per tick into a shared `Arc<str>`, not once
    /// per WebSocket client). `(snapshot_ts, frame)`.
    pub latest_ws: RwLock<Option<(i64, Arc<str>)>>,
    pub ws_tx: broadcast::Sender<Arc<str>>,
    pub live_ring: RwLock<VecDeque<HistoryPoint>>,
    pub settings_cache: RwLock<Option<Vec<DeviceSettingState>>>,
    pub tx: broadcast::Sender<Arc<SiteSnapshot>>,
    pub mqtt_connected: Arc<AtomicBool>,
    pub write_pipeline: WritePipeline,
    pub automation_engine: RwLock<AutomationEngine>,
    pub automation_rules: RwLock<Vec<AutomationRule>>,
    pub forecast: RwLock<Option<ForecastReport>>,
    pub spot_schedule: RwLock<Option<SpotTariffSchedule>>,
    pub offgrid_ags: RwLock<AgsController>,
    pub offgrid_can_bms: RwLock<VirtualCanBmsEngine>,
    pub offgrid_loads: RwLock<OffGridLoadManager>,
    pub offgrid_local_alerts: RwLock<LocalAlertManager>,
    pub offgrid_hw_guard: Arc<StdMutex<HardwareGuardEngine>>,
    pub mqtt_pub_tx: mpsc::Sender<MqttPublishCommand>,
    pub http_client: Arc<reqwest::Client>,
    pub auth: Arc<EdgeAuthManager>,
    pub data_dir: PathBuf,
    /// Phase 2 detection wizard: in-memory scan records (`scan_id` ->
    /// status + ranked candidates). Scans are transient; only
    /// `POST /api/v1/detection/confirm` persists anything (a device in
    /// config). Never serialized to disk.
    pub detection_scans: RwLock<HashMap<String, crate::detection::DetectionScanRecord>>,
    /// Phase 1b #2: owns the one interactive `tailscale up` login at a time.
    pub tailscale_login: Arc<TailscaleLoginManager>,
    /// F3 race fix: serializes OTA apply vs rollback. Only one OTA
    /// operation runs at a time, so two concurrent applies (or an
    /// apply racing a rollback) cannot clobber the shared `current`
    /// symlink or `ota-state.json`.
    pub ota_lock: tokio::sync::Mutex<()>,
    /// Voice (offline-only): serializes `POST /api/v1/voice/turn`
    /// turns — the voice binary, the MCP server and the microphone
    /// are single-user resources, and concurrent turns would
    /// interleave audio.
    pub voice_turn_lock: tokio::sync::Mutex<()>,
    /// Actual TCP port the daemon bound (set from the listener in
    /// main; 8080 default until then). The onboarding QR must point
    /// at this port — a daemon serving on e.g. 18081 must not render
    /// an :8080 setup link.
    pub serving_port: AtomicU16,
}

impl SharedState {
    pub fn serving_port(&self) -> u16 {
        self.serving_port.load(Ordering::Relaxed)
    }
}

/// Group enabled devices by physical bus key and poll distinct buses concurrently.
/// Devices sharing the same physical RS485 or TCP gateway bus are polled sequentially
/// in config order, while devices on separate buses run in parallel.
pub(crate) async fn poll_devices_concurrent_by_bus(
    devices: &[DeviceConfig],
    profiles: &ProfileRegistry,
    arb: &BusArbitrator,
) -> (Vec<InverterMetrics>, Vec<BatteryPackMetrics>, Option<f64>) {
    let mut bus_groups: BTreeMap<
        String,
        Vec<(usize, &DeviceConfig, &opensolar_core::DeviceProfile)>,
    > = BTreeMap::new();

    for (idx, dev) in devices.iter().enumerate() {
        if !dev.enabled {
            continue;
        }
        let Some(profile) = profiles.get(&dev.profile_id) else {
            tracing::warn!(
                "Unknown profile '{}' for device '{}'",
                dev.profile_id,
                dev.id
            );
            continue;
        };
        let key = BusArbitrator::bus_key(&dev.transport);
        bus_groups.entry(key).or_default().push((idx, dev, profile));
    }

    enum DevicePollOut {
        Inverter(usize, Box<InverterMetrics>),
        BatteryBms(usize, Box<BatteryPackMetrics>),
        SmartMeter(Option<f64>),
    }

    let bus_futs = bus_groups.into_values().map(|group| async move {
        let mut results = Vec::with_capacity(group.len());
        for (idx, dev, profile) in group {
            match profile.kind {
                DeviceKind::Inverter => {
                    let m = poll_inverter_with_bus(dev, profile, Some(arb)).await;
                    results.push(DevicePollOut::Inverter(idx, Box::new(m)));
                }
                DeviceKind::BatteryBms => {
                    let b = poll_battery_bms_with_bus(dev, profile, Some(arb)).await;
                    results.push(DevicePollOut::BatteryBms(idx, Box::new(b)));
                }
                DeviceKind::SmartMeter => {
                    let meter = poll_inverter_with_bus(dev, profile, Some(arb)).await;
                    let grid_w = if meter.online {
                        Some(meter.grid_power_w)
                    } else {
                        None
                    };
                    results.push(DevicePollOut::SmartMeter(grid_w));
                }
            }
        }
        results
    });

    let all_bus_results = join_all(bus_futs).await;

    let mut inv_indexed: Vec<(usize, InverterMetrics)> = Vec::new();
    let mut bms_indexed: Vec<(usize, BatteryPackMetrics)> = Vec::new();
    let mut smart_meter_grid_w: Option<f64> = None;

    for group_res in all_bus_results {
        for item in group_res {
            match item {
                DevicePollOut::Inverter(idx, m) => inv_indexed.push((idx, *m)),
                DevicePollOut::BatteryBms(idx, b) => bms_indexed.push((idx, *b)),
                DevicePollOut::SmartMeter(Some(w)) => {
                    smart_meter_grid_w = Some(smart_meter_grid_w.unwrap_or(0.0) + w);
                }
                DevicePollOut::SmartMeter(None) => {}
            }
        }
    }

    inv_indexed.sort_by_key(|(idx, _)| *idx);
    bms_indexed.sort_by_key(|(idx, _)| *idx);

    (
        inv_indexed.into_iter().map(|(_, m)| m).collect(),
        bms_indexed.into_iter().map(|(_, b)| b).collect(),
        smart_meter_grid_w,
    )
}

/// Refresh cached device settings across all enabled devices (locking per Modbus transaction only).
/// Preserves the last good `current_value`/`current_label` per `(device_id, key)` when a transient
/// Modbus read fails so temporary bus glitches never wipe a warm settings cache.
pub async fn refresh_settings_cache(state: &SharedState) -> Vec<DeviceSettingState> {
    let cfg = state.config.load();
    // Phase 3 #19: live-scan verifications, loaded once per refresh so
    // the per-device `writable` flag reflects the scan that verified
    // each device's map (matched by device id + profile + transport).
    let verifications = {
        let storage = Arc::clone(&state.storage);
        tokio::task::spawn_blocking(move || storage.list_profile_verifications())
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
    };
    let prev_map: std::collections::HashMap<(String, String), (Option<f64>, Option<String>)> =
        state
            .settings_cache
            .read()
            .await
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|s| {
                        (
                            (s.device_id.clone(), s.key.clone()),
                            (s.current_value, s.current_label.clone()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

    let mut all_settings: Vec<DeviceSettingState> = Vec::new();
    for dev in &cfg.devices {
        if !dev.enabled {
            continue;
        }
        let Some(profile) = state.profiles.get(&dev.profile_id) else {
            continue;
        };
        if profile.settings.is_empty() {
            continue;
        }
        let map_verified_by_scan = verifications
            .iter()
            .any(|rec| rec.device_id == dev.id && rec.matches_device(dev));
        let mut dev_settings = state
            .write_pipeline
            .read_device_settings(dev, profile, &cfg, map_verified_by_scan)
            .await;
        for entry in &mut dev_settings {
            if entry.current_value.is_none() {
                if let Some((Some(prev_val), prev_lbl)) =
                    prev_map.get(&(entry.device_id.clone(), entry.key.clone()))
                {
                    entry.current_value = Some(*prev_val);
                    entry.current_label = prev_lbl.clone();
                }
            }
        }
        all_settings.append(&mut dev_settings);
    }
    *state.settings_cache.write().await = Some(all_settings.clone());
    all_settings
}

/// Spawn a 30-second background settings refresher so `GET /api/v1/settings` serves cached state immediately.
pub fn spawn_settings_cache_refresher(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // Brief startup delay so initial telemetry poll completes first
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let _ = refresh_settings_cache(&state).await;
        }
    })
}

/// Spawn a daily SQLite telemetry retention job:
/// keeps raw 2-second telemetry for 30 days, downsamples older rows into 5-minute buckets,
/// deletes raw rows older than 30 days, and reclaims freelist pages
/// incrementally every 7 days (Phase 1.1: watermark retention).
pub fn spawn_telemetry_retention_loop(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        const RAW_KEEP_DAYS: i64 = 30;
        let mut run_count: u64 = 0;
        // Wait 5 minutes after boot before first pass, then run every 24h
        tokio::time::sleep(Duration::from_secs(300)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(86_400));
        loop {
            interval.tick().await;
            run_count = run_count.saturating_add(1);
            let run_vacuum = run_count == 1 || run_count.is_multiple_of(7);
            let storage = Arc::clone(&state.storage);
            let now_ts = Utc::now().timestamp();
            match tokio::task::spawn_blocking(move || {
                storage.run_telemetry_retention(now_ts, RAW_KEEP_DAYS, run_vacuum)
            })
            .await
            {
                Ok(Ok(rep)) if rep.raw_deleted > 0 => {
                    tracing::info!(
                        "Telemetry retention complete: deleted {} raw rows, inserted {} 5-min buckets (vacuumed={})",
                        rep.raw_deleted,
                        rep.downsampled_inserted,
                        rep.vacuumed
                    );
                }
                Ok(Err(e)) => tracing::error!("Telemetry retention failed: {e}"),
                Err(e) => tracing::error!("Telemetry retention task join failed: {e}"),
                _ => {}
            }
        }
    })
}

/// Phase 1.1 (audit 2.2): telemetry flush decoupled from the poller.
///
/// The poller only buffers snapshots in RAM and `try_send`s a batch to
/// a dedicated flusher task when the configured flush interval has
/// elapsed — it never awaits SQLite, so an SD-card stall cannot stall
/// the 1-2s poll tick. The interval is respected as configured: the
/// old `pending >= 30` shortcut flushed every ~60s at a 2s poll (and
/// every 15s at 500ms) regardless of a longer configured interval.
/// If the bounded flusher queue is full (stall in progress), the
/// batch is re-queued into the buffer and retried next tick; the
/// buffer is capped, dropping oldest snapshots rather than growing
/// without bound during a long stall.
const MAX_PENDING_SNAPSHOTS: usize = 3600; // ~2h at a 2s poll
const FLUSH_QUEUE_CAP: usize = 4;

pub(crate) struct FlushBuffer {
    pending: Vec<SiteSnapshot>,
    last_flush: Instant,
    dropped: u64,
}

impl FlushBuffer {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            pending: Vec::with_capacity(64),
            last_flush: now,
            dropped: 0,
        }
    }

    /// Buffer one snapshot; returns the batch to flush iff the
    /// configured interval has elapsed (count alone never flushes).
    pub(crate) fn push(
        &mut self,
        snap: SiteSnapshot,
        now: Instant,
        flush_interval: Duration,
    ) -> Option<Vec<SiteSnapshot>> {
        self.pending.push(snap);
        self.trim();
        if now.duration_since(self.last_flush) >= flush_interval && !self.pending.is_empty() {
            self.last_flush = now;
            Some(std::mem::take(&mut self.pending))
        } else {
            None
        }
    }

    /// Flusher queue was full: put the batch back (ahead of newer
    /// snapshots) and make the next tick retry immediately.
    pub(crate) fn requeue(
        &mut self,
        mut batch: Vec<SiteSnapshot>,
        now: Instant,
        flush_interval: Duration,
    ) {
        batch.append(&mut self.pending);
        self.pending = batch;
        self.trim();
        self.last_flush = now.checked_sub(flush_interval).unwrap_or(now);
    }

    /// Phase 1.2 shutdown: take everything still buffered.
    pub(crate) fn take_pending(&mut self) -> Vec<SiteSnapshot> {
        std::mem::take(&mut self.pending)
    }

    fn trim(&mut self) {
        if self.pending.len() > MAX_PENDING_SNAPSHOTS {
            let excess = self.pending.len() - MAX_PENDING_SNAPSHOTS;
            self.pending.drain(..excess);
            self.dropped += excess as u64;
            tracing::warn!(
                "Telemetry flush buffer full (SD stall?); dropped {excess} oldest snapshots ({} total)",
                self.dropped
            );
        }
    }
}

pub(crate) enum FlushJob {
    Snapshots {
        batch: Vec<SiteSnapshot>,
        today: DailyEnergyTotals,
    },
    CompletedDay(DailyEnergyTotals),
}

/// Dedicated flusher task: the only place the poller's telemetry
/// writes are awaited, off the poll tick entirely.
fn spawn_flush_worker<F, Fut>(handler: F) -> (mpsc::Sender<FlushJob>, tokio::task::JoinHandle<()>)
where
    F: FnMut(FlushJob) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let (tx, mut rx) = mpsc::channel::<FlushJob>(FLUSH_QUEUE_CAP);
    let handle = tokio::spawn(async move {
        let mut handler = handler;
        while let Some(job) = rx.recv().await {
            handler(job).await;
        }
    });
    (tx, handle)
}

fn spawn_snapshot_flusher(
    storage: Arc<Storage>,
) -> (mpsc::Sender<FlushJob>, tokio::task::JoinHandle<()>) {
    spawn_flush_worker(move |job| {
        let storage = Arc::clone(&storage);
        async move {
            let result = tokio::task::spawn_blocking(move || match job {
                FlushJob::Snapshots { batch, today } => {
                    let r1 = storage.flush_snapshots(&batch);
                    let r2 = storage.upsert_daily_totals(&today);
                    (r1.map(|_| ()), r2)
                }
                FlushJob::CompletedDay(day) => (Ok(()), storage.upsert_daily_totals(&day)),
            })
            .await;
            match result {
                Ok((Err(e), _)) => {
                    tracing::error!("Failed flushing telemetry batch to SQLite: {e}")
                }
                Ok((_, Err(e))) => {
                    tracing::error!("Failed updating daily energy totals: {e}")
                }
                Err(e) => tracing::error!("Storage flush blocking task panicked: {e}"),
                Ok((Ok(()), Ok(()))) => {}
            }
        }
    })
}

/// Spawn the core 1-2s polling, hybrid battery fusion, energy integration,
/// with SD-safe batched storage flushing decoupled onto its own task.
pub fn spawn_poller(
    state: Arc<SharedState>,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let now = Utc::now();
        let initial_tz = state.config.load().tz_offset_hours;
        let mut integrator = EnergyIntegrator::new(now, initial_tz);

        // Restore today's kWh totals from SQLite via spawn_blocking if restarting mid-day
        let storage_init = Arc::clone(&state.storage);
        if let Ok(Ok(days)) =
            tokio::task::spawn_blocking(move || storage_init.query_daily_totals(1)).await
        {
            if let Some(last_day) = days.into_iter().last() {
                integrator.restore_today(last_day);
            }
        }

        let (flush_tx, flush_handle) = spawn_snapshot_flusher(Arc::clone(&state.storage));
        let mut flush_buffer = FlushBuffer::new(Instant::now());
        let mut pending_completed_day: Option<DailyEnergyTotals> = None;

        loop {
            if *shutdown.borrow() {
                break;
            }
            let cfg = state.config.load();
            // Phase 1.2: timezone changes apply without a restart.
            integrator.set_tz_offset_hours(cfg.tz_offset_hours);
            let poll_interval = Duration::from_millis(cfg.poll_interval_ms.clamp(500, 30_000));
            let flush_interval = Duration::from_secs(cfg.storage_flush_interval_s.clamp(5, 300));
            let tick_start = Instant::now();

            let arb = state.write_pipeline.arbitrator();
            let (inverters, bms_packs, smart_meter_grid_w) =
                poll_devices_concurrent_by_bus(&cfg.devices, &state.profiles, arb).await;

            let ts = Utc::now();
            let battery_bank =
                fuse_battery_bank(&inverters, bms_packs, cfg.offgrid.battery_bank_capacity_kwh);

            let pv_w: f64 = inverters.iter().map(|i| i.pv_total_power_w).sum();
            let inv_grid_w: f64 = inverters.iter().map(|i| i.grid_power_w).sum();
            let grid_w = smart_meter_grid_w.unwrap_or(inv_grid_w);
            let load_w: f64 = inverters.iter().map(|i| i.load_power_w).sum();
            let gen_w: f64 = inverters.iter().map(|i| i.gen_power_w).sum();
            let smart_load_w: f64 = inverters.iter().map(|i| i.smart_load_power_w).sum();
            let batt_w = battery_bank.power_w;

            if let Some(completed_day) =
                integrator.update(ts, pv_w, grid_w, load_w, batt_w, gen_w, &cfg.tariff)
            {
                pending_completed_day = Some(completed_day);
            }
            if let Some(day) = pending_completed_day.take() {
                // Queue full (SD stall): retry next tick, never block polling.
                if let Err(mpsc::error::TrySendError::Full(FlushJob::CompletedDay(day))) =
                    flush_tx.try_send(FlushJob::CompletedDay(day))
                {
                    pending_completed_day = Some(day);
                }
            }
            let today = integrator.totals();

            let (tou_tier, tou_import_rate, _) =
                active_tou_rate(ts, cfg.tz_offset_hours, &cfg.tariff);

            let totals = TotalsMetrics {
                pv_power_w: pv_w,
                grid_power_w: grid_w,
                load_power_w: load_w,
                battery_power_w: batt_w,
                battery_soc_pct: battery_bank.soc_pct,
                battery_voltage_v: battery_bank.voltage_v,
                battery_current_a: battery_bank.current_a,
                battery_temp_c: battery_bank.max_temp_c,
                generator_power_w: gen_w,
                smart_load_power_w: smart_load_w,
                pv_energy_today_kwh: today.pv_kwh,
                grid_import_today_kwh: today.grid_import_kwh,
                grid_export_today_kwh: today.grid_export_kwh,
                load_energy_today_kwh: today.load_kwh,
                battery_charge_today_kwh: today.battery_charge_kwh,
                battery_discharge_today_kwh: today.battery_discharge_kwh,
                generator_energy_today_kwh: today.generator_kwh,
                estimated_savings_today_usd: today.estimated_savings_usd,
            };

            let data_dir = state.data_dir.clone();
            let mqtt_ok = state.mqtt_connected.load(Ordering::Relaxed);
            let remote_cfg = cfg.remote.clone();
            let system = tokio::task::spawn_blocking(move || {
                read_system_metrics(&data_dir, mqtt_ok, &remote_cfg)
            })
            .await
            .unwrap_or_default();

            let snap = SiteSnapshot {
                site_id: cfg.site_id.clone(),
                site_name: cfg.site_name.clone(),
                timestamp: ts,
                stale: false,
                age_seconds: 0.0,
                totals,
                inverters,
                battery_bank,
                system,
                active_tou_tier: Some(tou_tier),
                active_tou_rate_usd: Some(tou_import_rate),
            };

            // Publish once, share everywhere (audit 2.3): one Arc
            // snapshot for latest/MQTT, one pre-serialized Arc<str>
            // WS frame for every "*" subscriber, and a compact
            // HistoryPoint (not a full snapshot clone) in the ring.
            let snap = Arc::new(snap);
            *state.latest.write().await = Some(Arc::clone(&snap));
            {
                let mut ring = state.live_ring.write().await;
                ring.push_back(HistoryPoint::from_snapshot(&snap));
                while ring.len() > 1800 {
                    ring.pop_front();
                }
            }
            if let Some(frame) = crate::handlers::ws::format_ws_snapshot(&snap, "*") {
                let frame: Arc<str> = Arc::from(frame);
                *state.latest_ws.write().await =
                    Some((snap.timestamp.timestamp(), Arc::clone(&frame)));
                let _ = state.ws_tx.send(frame);
            }
            let _ = state.tx.send(Arc::clone(&snap));
            let snap = (*snap).clone();

            // Cabin beacon announce (Phase 4 #31): keep the GPIO pattern
            // alive — critical steady on, warning blinking, normal /
            // silenced off. The tick only writes the pin when the target
            // level changed, so a steady state costs no GPIO traffic.
            // A host with no GPIO hardware records the failed drive in
            // the alert log instead of pretending the beacon sounded.
            {
                // Phase 1.2: plan under the lock, drive GPIO on the
                // blocking pool, record the outcome after — the
                // poller worker never blocks on gpioset/sysfs.
                let beacon_cfg = cfg.offgrid.local_alerts.clone();
                let target = {
                    let mut alerts = state.offgrid_local_alerts.write().await;
                    alerts.beacon_tick_target(&beacon_cfg, Instant::now())
                };
                if let Some((pin, level)) = target {
                    let ok =
                        opensolar_offgrid::dispatch_gpio_pin_async(pin.to_string(), level).await;
                    let mut alerts = state.offgrid_local_alerts.write().await;
                    alerts.note_beacon_drive(level, ok);
                }
            }

            // SD-safe batched persistence, decoupled: hand the batch
            // to the flusher task without awaiting it (Phase 1.1).
            if let Some(batch) = flush_buffer.push(snap, Instant::now(), flush_interval) {
                let job = FlushJob::Snapshots {
                    batch,
                    today: integrator.totals().clone(),
                };
                if let Err(e) = flush_tx.try_send(job) {
                    match e {
                        mpsc::error::TrySendError::Full(FlushJob::Snapshots { batch, .. }) => {
                            flush_buffer.requeue(batch, Instant::now(), flush_interval);
                        }
                        mpsc::error::TrySendError::Closed(_) => {
                            tracing::error!("Telemetry flusher task is gone; batch dropped");
                        }
                        _ => {}
                    }
                }
            }

            let elapsed = tick_start.elapsed();
            if elapsed < poll_interval {
                // Wake immediately on shutdown instead of sleeping
                // out the poll interval.
                tokio::select! {
                    _ = tokio::time::sleep(poll_interval - elapsed) => {}
                    _ = shutdown.changed() => {}
                }
            }
        }

        // Phase 1.2 graceful shutdown (audit 2.1): drain the flusher
        // queue, then flush whatever is still buffered (pending
        // snapshots, completed day, today's totals) and WAIT for it
        // — SIGTERM must not lose the last flush interval.
        tracing::info!("Poller shutting down: flushing telemetry");
        drop(flush_tx);
        let _ = tokio::time::timeout(Duration::from_secs(10), flush_handle).await;
        let pending = flush_buffer.take_pending();
        if !pending.is_empty() {
            if let Err(e) = state.storage.flush_snapshots_async(pending).await {
                tracing::error!("Final telemetry flush failed: {e}");
            }
        }
        if let Some(day) = pending_completed_day.take() {
            if let Err(e) = state.storage.upsert_daily_totals_async(day).await {
                tracing::error!("Final completed-day totals flush failed: {e}");
            }
        }
        if let Err(e) = state
            .storage
            .upsert_daily_totals_async(integrator.totals().clone())
            .await
        {
            tracing::error!("Final daily totals flush failed: {e}");
        }
        tracing::info!("Poller shutdown flush complete");
    })
}

/// Hybrid Battery Telemetry Fusion:
/// Uses inverter closed-loop bank power/voltage by default, and enriches with
/// direct RS485/CAN BMS pack SOC, capacity, and per-cell voltages when online.
fn fuse_battery_bank(
    inverters: &[InverterMetrics],
    packs: Vec<BatteryPackMetrics>,
    configured_bank_kwh: f64,
) -> BatteryBankMetrics {
    let online_packs: Vec<&BatteryPackMetrics> = packs.iter().filter(|p| p.online).collect();
    let online_invs: Vec<&InverterMetrics> = inverters.iter().filter(|i| i.online).collect();

    let inv_power_w: f64 = online_invs.iter().map(|i| i.battery_power_w).sum();
    let inv_current_a: f64 = online_invs.iter().map(|i| i.battery_current_a).sum();
    let inv_voltage_v = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_voltage_v).sum::<f64>() / online_invs.len() as f64
    };
    let inv_soc = if online_invs.is_empty() {
        0.0
    } else {
        online_invs.iter().map(|i| i.battery_soc_pct).sum::<f64>() / online_invs.len() as f64
    };
    let inv_temp = online_invs
        .iter()
        .map(|i| i.battery_temp_c)
        .fold(0.0f64, f64::max);

    let (source, soc_pct, soh_pct, voltage_v, current_a, power_w, full_kwh, rem_kwh, max_temp) =
        if !online_packs.is_empty() {
            let avg_soc =
                online_packs.iter().map(|p| p.soc_pct).sum::<f64>() / online_packs.len() as f64;
            let avg_soh =
                online_packs.iter().map(|p| p.soh_pct).sum::<f64>() / online_packs.len() as f64;
            let avg_v =
                online_packs.iter().map(|p| p.voltage_v).sum::<f64>() / online_packs.len() as f64;
            let pack_max_t = online_packs
                .iter()
                .flat_map(|p| p.temperatures_c.iter().copied())
                .fold(inv_temp, f64::max);
            let total_full_ah: f64 = online_packs.iter().map(|p| p.full_ah).sum();
            let total_rem_ah: f64 = online_packs.iter().map(|p| p.remaining_ah).sum();
            let nominal_v = if avg_v > 10.0 { avg_v } else { 51.2 };
            let full_kwh = (total_full_ah * nominal_v) / 1000.0;
            let rem_kwh = (total_rem_ah * nominal_v) / 1000.0;

            let src = if online_invs.is_empty() {
                "direct_bms"
            } else {
                "hybrid"
            };
            let power = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.voltage_v * p.current_a).sum()
            } else {
                inv_power_w
            };
            let current = if online_invs.is_empty() {
                online_packs.iter().map(|p| p.current_a).sum()
            } else {
                inv_current_a
            };
            (
                src.to_string(),
                avg_soc,
                avg_soh,
                avg_v,
                current,
                power,
                full_kwh,
                rem_kwh,
                pack_max_t,
            )
        } else {
            // Closed-loop fallback uses configured bank capacity; SOH=0.0 (unknown) without direct BMS
            let full_kwh = configured_bank_kwh.max(0.0);
            let rem_kwh = full_kwh * (inv_soc / 100.0);
            (
                "inverter_closed_loop".to_string(),
                inv_soc,
                0.0,
                inv_voltage_v,
                inv_current_a,
                inv_power_w,
                full_kwh,
                rem_kwh,
                inv_temp,
            )
        };

    let cell_min_mv = online_packs
        .iter()
        .filter(|p| p.cell_min_mv > 0)
        .map(|p| p.cell_min_mv)
        .min();
    let cell_max_mv = online_packs
        .iter()
        .filter(|p| p.cell_max_mv > 0)
        .map(|p| p.cell_max_mv)
        .max();
    let cell_delta_mv = match (cell_min_mv, cell_max_mv) {
        (Some(lo), Some(hi)) => Some(hi.saturating_sub(lo)),
        _ => None,
    };

    let estimated_runtime_min = if power_w < -50.0 {
        // Discharging: time until 10% reserve SOC
        let usable_kwh = (rem_kwh - full_kwh * 0.10).max(0.0);
        Some(((usable_kwh / (-power_w / 1000.0)) * 60.0).round() as u32)
    } else if power_w > 50.0 {
        // Charging: time until 100% SOC
        let needed_kwh = (full_kwh - rem_kwh).max(0.0);
        Some(((needed_kwh / (power_w / 1000.0)) * 60.0).round() as u32)
    } else {
        None
    };

    BatteryBankMetrics {
        source,
        soc_pct,
        soh_pct,
        voltage_v,
        current_a,
        power_w,
        remaining_kwh: (rem_kwh * 100.0).round() / 100.0,
        full_capacity_kwh: (full_kwh * 100.0).round() / 100.0,
        cell_min_mv,
        cell_max_mv,
        cell_delta_mv,
        max_temp_c: max_temp,
        estimated_runtime_min,
        packs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_core::TransportConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_delayed_modbus_tcp(first_req_delay: Duration) -> u16 {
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
    async fn poll_devices_runs_distinct_buses_concurrently() {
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
    async fn refresh_settings_cache_preserves_last_good_values_on_modbus_failure() {
        let dir = std::env::temp_dir().join(format!("osp_scache_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
        let profiles = Arc::new(ProfileRegistry::load(None).unwrap());
        let auth = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());

        // Point device at an unreachable local port (connection refused immediately)
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let mut cfg = AppConfig::default();
        cfg.devices = vec![DeviceConfig {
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
        }];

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
    fn bare_snap() -> SiteSnapshot {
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
    fn flush_buffer_respects_configured_interval_not_snapshot_count() {
        let t0 = Instant::now();
        let interval = Duration::from_secs(300);
        let mut buf = FlushBuffer::new(t0);
        // 100 snapshots inside the interval: old code flushed at 30.
        for i in 0..100 {
            assert!(buf
                .push(bare_snap(), t0 + Duration::from_secs(i), interval)
                .is_none());
        }
        let batch = buf
            .push(bare_snap(), t0 + interval, interval)
            .expect("interval elapsed flushes");
        assert_eq!(batch.len(), 101);
        // Requeue (flusher busy) retries on the very next tick.
        buf.requeue(batch, t0 + interval, interval);
        let retry = buf
            .push(
                bare_snap(),
                t0 + interval + Duration::from_secs(2),
                interval,
            )
            .expect("requeued batch retries immediately");
        assert_eq!(retry.len(), 102);
    }

    #[tokio::test]
    async fn poller_tick_not_blocked_by_simulated_sd_stall_flush() {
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
            batch: vec![bare_snap()],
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
}
