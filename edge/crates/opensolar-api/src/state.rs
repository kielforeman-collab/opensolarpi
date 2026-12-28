//! Shared daemon state (Phase 2.1: extracted from poller.rs).
//!
//! `SharedState` field regrouping into sub-structs is deliberately NOT
//! done here: it would rewrite every `state.<field>` access in the API
//! crate, which is not a pure move. Instead, axum `FromRef` impls below
//! expose the `Arc` sub-states handlers actually need, so new handlers
//! can take `State<AuthState>` etc. without depending on the
//! whole `SharedState`.

use crate::auth::EdgeAuthManager;
use axum::extract::ws::Utf8Bytes;
use axum::extract::FromRef;
use opensolar_automation::AutomationEngine;
use opensolar_core::{AppConfig, AutomationRule, DeviceSettingState, ForecastReport, SiteSnapshot};
use opensolar_drivers::{ProfileRegistry, WritePipeline};
use opensolar_mqtt::MqttPublishCommand;
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_plugins::SpotTariffSchedule;
use opensolar_storage::{HistoryPoint, Storage};
use opensolar_sys::TailscaleLoginManager;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{broadcast, mpsc, RwLock};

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

    /// Clone-on-write candidate: mutate a private copy WITHOUT
    /// publishing it. Persist the candidate first, then
    /// [`store`](Self::store) it — publishing before the save
    /// succeeds leaves RAM and SQLite disagreeing on failure
    /// (and a restart silently reverts what the UI showed).
    /// Caller must hold [`lock_writes`](Self::lock_writes) across
    /// candidate + persist + publish.
    pub fn candidate<R, F>(&self, f: F) -> (R, AppConfig)
    where
        F: FnOnce(&mut AppConfig) -> R,
    {
        let mut next = (*self.load()).clone();
        let out = f(&mut next);
        (out, next)
    }

    /// Test-only write guard with the old `RwLock<AppConfig>`
    /// ergonomics: mutate a private clone, publish on drop.
    #[cfg(test)]
    pub async fn write(&self) -> ConfigWriteGuard<'_> {
        ConfigWriteGuard {
            cell: self,
            cfg: (*self.load()).clone(),
        }
    }

    /// Publish-immediately update. Test-only: production config
    /// writes must persist before publishing (see `candidate`).
    #[cfg(test)]
    pub fn update<R, F>(&self, f: F) -> (R, Arc<AppConfig>)
    where
        F: FnOnce(&mut AppConfig) -> R,
    {
        let (out, next) = self.candidate(f);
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
    /// serialize once per tick, not once per WebSocket client).
    /// `Utf8Bytes` clone is a Bytes refcount bump, so subscribers
    /// share the frame with no per-client copy (§3.7#7).
    /// `(snapshot_ts, frame)`.
    pub latest_ws: RwLock<Option<(i64, Utf8Bytes)>>,
    pub ws_tx: broadcast::Sender<Utf8Bytes>,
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

/// Sub-state extractors (axum `FromRef`): new handlers can take
/// `State<AuthState>` instead of the whole `Arc<SharedState>`.
/// Newtypes because the orphan rule forbids `FromRef` for `Arc<T>`
/// directly. `.0` is the shared handle.
pub struct AuthState(pub Arc<EdgeAuthManager>);
#[allow(dead_code)] // extractor for handlers as they migrate off SharedState
pub struct StorageState(pub Arc<Storage>);
#[allow(dead_code)]
pub struct ProfilesState(pub Arc<ProfileRegistry>);
#[allow(dead_code)]
pub struct TailscaleState(pub Arc<TailscaleLoginManager>);
#[allow(dead_code)]
pub struct HttpClientState(pub Arc<reqwest::Client>);

impl FromRef<Arc<SharedState>> for AuthState {
    fn from_ref(state: &Arc<SharedState>) -> Self {
        Self(Arc::clone(&state.auth))
    }
}

impl FromRef<Arc<SharedState>> for StorageState {
    fn from_ref(state: &Arc<SharedState>) -> Self {
        Self(Arc::clone(&state.storage))
    }
}

impl FromRef<Arc<SharedState>> for ProfilesState {
    fn from_ref(state: &Arc<SharedState>) -> Self {
        Self(Arc::clone(&state.profiles))
    }
}

impl FromRef<Arc<SharedState>> for TailscaleState {
    fn from_ref(state: &Arc<SharedState>) -> Self {
        Self(Arc::clone(&state.tailscale_login))
    }
}

impl FromRef<Arc<SharedState>> for HttpClientState {
    fn from_ref(state: &Arc<SharedState>) -> Self {
        Self(Arc::clone(&state.http_client))
    }
}
