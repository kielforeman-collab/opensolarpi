#[allow(unused_imports)]
use super::*;

/// Compact historical point returned to native uPlot charts and CSV export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryPoint {
    pub ts: i64,
    pub pv_w: f64,
    pub grid_w: f64,
    pub load_w: f64,
    pub battery_w: f64,
    pub soc_pct: f64,
    pub battery_v: f64,
    pub load_l1_w: f64,
    pub load_l2_w: f64,
    pub cell_delta_mv: f64,
}
impl HistoryPoint {
    /// Compact projection of a live snapshot for the in-RAM ring
    /// (audit 2.3: 1,800 full `SiteSnapshot`s were ~10-25 MB; 1,800
    /// `HistoryPoint`s are ~160 KB).
    pub fn from_snapshot(snap: &SiteSnapshot) -> Self {
        Self {
            ts: snap.timestamp.timestamp(),
            pv_w: snap.totals.pv_power_w,
            grid_w: snap.totals.grid_power_w,
            load_w: snap.totals.load_power_w,
            battery_w: snap.totals.battery_power_w,
            soc_pct: snap.totals.battery_soc_pct,
            battery_v: snap.totals.battery_voltage_v,
            load_l1_w: snap.inverters.iter().map(|i| i.load_power_l1_w).sum(),
            load_l2_w: snap.inverters.iter().map(|i| i.load_power_l2_w).sum(),
            cell_delta_mv: snap.battery_bank.cell_delta_mv.unwrap_or(0) as f64,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEventRecord {
    pub id: i64,
    pub timestamp: String,
    pub severity: String,
    pub title: String,
    pub message: String,
    pub resolved: bool,
}
/// Phase 3 #19 — a live-scan verification of ONE device's register map.
/// Recorded by the detection wizard's confirm step (scan → match), never
/// by hand: `method` is always `live-scan` today. The shipped profile
/// YAML is untouched (`register_map_verified` stays `false`); this row
/// lifts the write gate for this device only, and only while
/// [`matches_device`](Self::matches_device) still holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileVerificationRecord {
    pub device_id: String,
    pub profile_id: String,
    pub transport_fingerprint: String,
    pub scan_id: String,
    pub confidence: f64,
    pub evidence: Vec<String>,
    pub verified_at: String,
    pub method: String,
    #[serde(default)]
    pub profile_content_hash: String,
}
impl ProfileVerificationRecord {
    /// Whether this verification still applies to `dev`: same profile
    /// on the same transport it was scanned on. A profile swap or a
    /// transport edit (host/port/unit/baud) voids it — the device must
    /// be re-scanned, not trusted on stale evidence.
    pub fn matches_device(&self, dev: &DeviceConfig) -> bool {
        self.device_id == dev.id
            && self.profile_id == dev.profile_id
            && self.transport_fingerprint == dev.transport.fingerprint()
            && self.confidence >= 0.6
            && !self.profile_content_hash.is_empty()
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionReport {
    pub cutoff_ts: i64,
    pub raw_deleted: usize,
    pub downsampled_inserted: usize,
    pub vacuumed: bool,
}
/// Ordered raw telemetry tuple `(ts, pv_w, grid_w, load_w, battery_w, gen_w)` for daily resampling.
pub type ResampleTelemetryRow = (i64, f64, f64, f64, f64, f64);
/// SD-card-friendly SQLite WAL store (Phase 1.1, audit 2.2).
/// Live 1-2s snapshots buffer in RAM and flush in transactions on the
/// configured interval. Writes serialize on a bounded-mpsc writer
/// actor thread; reads use a small WAL read pool, so history/audit
/// queries never queue behind a flush and a poisoned lock can never
/// panic the daemon.
///
/// Phase 1.2 (audit 2.1): `Storage` is a cheap `Arc` clone, and every
/// operation has an `*_async` twin that runs the sync call on
/// Tokio's blocking pool — async callers must use those (or
/// [`Storage::blocking`]) so SQLite never runs on an async worker.
/// The sync API stays for startup, CLI, and already-blocking code.
#[derive(Clone)]
pub struct Storage {
    pub(super) inner: Arc<StorageInner>,
}
