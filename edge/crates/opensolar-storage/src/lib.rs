use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use opensolar_core::{
    AppConfig, AutomationAuditRecord, AutomationRule, DailyEnergyTotals, DeviceConfig,
    SiteSnapshot, WriteResult, WriteSource, WriteStatus,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

mod actor;
mod retention;

use actor::{ReadPool, WriterActor, READ_POOL_SIZE};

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
    inner: Arc<StorageInner>,
}

struct StorageInner {
    writer: WriterActor,
    readers: ReadPool,
}

impl Storage {
    pub(crate) fn write<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        self.inner.writer.run(f)
    }

    pub(crate) fn read<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        let conn = self.inner.readers.checkout();
        f(&conn)
    }
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        // Writer + readers are separate connections, so `:memory:`
        // needs a uniquely-named shared-cache URI or each connection
        // would see its own empty database.
        let memory_uri = (path.as_os_str() == ":memory:").then(|| {
            use std::sync::atomic::{AtomicU64, Ordering};
            static SEQ: AtomicU64 = AtomicU64::new(0);
            format!(
                "file:osp-mem-{}-{}?mode=memory&cache=shared",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            )
        });
        let open_conn = {
            let memory_uri = memory_uri.clone();
            let path = path.to_path_buf();
            move || -> Result<Connection> {
                match &memory_uri {
                    Some(uri) => Ok(Connection::open_with_flags(
                        uri,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                            | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                            | rusqlite::OpenFlags::SQLITE_OPEN_FULL_MUTEX
                            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
                    )?),
                    None => Ok(Connection::open(&path)?),
                }
            }
        };
        let conn = open_conn()
            .with_context(|| format!("Failed opening SQLite database at {}", path.display()))?;
        // Incremental auto-vacuum must be set before tables exist on a
        // fresh DB; legacy DBs migrate on their next retention vacuum.
        conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL;")?;
        actor::configure(&conn, false)?;
        conn.execute_batch(
            "

             CREATE TABLE IF NOT EXISTS kv_config (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS telemetry_points (
                 ts INTEGER PRIMARY KEY,
                 pv_w REAL NOT NULL,
                 grid_w REAL NOT NULL,
                 load_w REAL NOT NULL,
                 battery_w REAL NOT NULL,
                 soc_pct REAL NOT NULL,
                 battery_v REAL NOT NULL,
                 load_l1_w REAL NOT NULL,
                 load_l2_w REAL NOT NULL,
                 cell_delta_mv REAL NOT NULL
             );

             CREATE TABLE IF NOT EXISTS energy_daily (
                 date TEXT PRIMARY KEY,
                 pv_kwh REAL NOT NULL,
                 grid_import_kwh REAL NOT NULL,
                 grid_export_kwh REAL NOT NULL,
                 load_kwh REAL NOT NULL,
                 battery_charge_kwh REAL NOT NULL,
                 battery_discharge_kwh REAL NOT NULL,
                 generator_kwh REAL NOT NULL,
                 grid_import_cost_usd REAL NOT NULL,
                 grid_export_credit_usd REAL NOT NULL,
                 estimated_savings_usd REAL NOT NULL
             );

             CREATE TABLE IF NOT EXISTS alert_events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 severity TEXT NOT NULL,
                 title TEXT NOT NULL,
                 message TEXT NOT NULL,
                 resolved INTEGER NOT NULL DEFAULT 0
             );

             -- Phase 3 #19: one row per device whose register map a live
             -- detection scan matched. The shipped profile YAML stays
             -- `register_map_verified: false`; this row is what lifts the
             -- write gate for THAT device only, and only while the
             -- device's profile + transport fingerprint still match.
             CREATE TABLE IF NOT EXISTS profile_verifications (
                 device_id TEXT PRIMARY KEY,
                 profile_id TEXT NOT NULL,
                 transport_fingerprint TEXT NOT NULL,
                 scan_id TEXT NOT NULL,
                 confidence REAL NOT NULL,
                 evidence_json TEXT NOT NULL,
                 verified_at TEXT NOT NULL,
                 method TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS write_audit_log (
                 id TEXT PRIMARY KEY,
                 timestamp TEXT NOT NULL,
                 date_utc TEXT NOT NULL,
                 device_id TEXT NOT NULL,
                 setting_key TEXT NOT NULL,
                 address INTEGER NOT NULL,
                 previous_value REAL,
                 requested_value REAL NOT NULL,
                 verified_value REAL,
                 status TEXT NOT NULL,
                 message TEXT NOT NULL,
                 source TEXT NOT NULL,
                 latency_ms INTEGER NOT NULL
             );

             CREATE INDEX IF NOT EXISTS idx_write_audit_ts ON write_audit_log(timestamp DESC);
             -- EEPROM wear-guard recovery counts by (date, status, device, key)
             CREATE INDEX IF NOT EXISTS idx_write_audit_date_status
                 ON write_audit_log(date_utc, status, device_id, setting_key);

             CREATE TABLE IF NOT EXISTS automation_rules (
                 id TEXT PRIMARY KEY,
                 priority INTEGER NOT NULL DEFAULT 10,
                 rule_json TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS automation_audit_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 timestamp TEXT NOT NULL,
                 rule_id TEXT NOT NULL,
                 rule_name TEXT NOT NULL,
                 event_kind TEXT NOT NULL,
                 summary TEXT NOT NULL
             );

             CREATE INDEX IF NOT EXISTS idx_automation_audit_ts
                 ON automation_audit_log(timestamp DESC);",
        )?;
        // Schema exists before readers open, so query_only readers
        // never race table creation.
        let readers = ReadPool::open(open_conn, READ_POOL_SIZE)?;
        Ok(Self {
            inner: Arc::new(StorageInner {
                writer: WriterActor::spawn(conn),
                readers,
            }),
        })
    }

    pub fn load_config(&self) -> Result<Option<AppConfig>> {
        self.read(|conn| {
            let mut stmt =
                conn.prepare_cached("SELECT value FROM kv_config WHERE key = 'app_config'")?;
            let mut rows = stmt.query([])?;
            if let Some(row) = rows.next()? {
                let json: String = row.get(0)?;
                let cfg: AppConfig = serde_json::from_str(&json)?;
                return Ok(Some(cfg));
            }
            Ok(None)
        })
    }

    pub fn save_config(&self, cfg: &AppConfig) -> Result<()> {
        let json = serde_json::to_string(cfg)?;
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO kv_config (key, value, updated_at) VALUES ('app_config', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at")?.execute(                params![json, Utc::now().to_rfc3339()])?;
            Ok(())
        })
    }

    pub fn load_kv(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.read(move |conn| {
            let mut stmt = conn.prepare_cached("SELECT value FROM kv_config WHERE key = ?1")?;
            let mut rows = stmt.query(params![key])?;
            if let Some(row) = rows.next()? {
                let val: String = row.get(0)?;
                return Ok(Some(val));
            }
            Ok(None)
        })
    }

    pub fn save_kv(&self, key: &str, value: &str) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO kv_config (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at")?.execute(                params![key, value, Utc::now().to_rfc3339()])?;
            Ok(())
        })
    }

    /// Creates a consistent, compacted standalone SQLite snapshot using `VACUUM INTO`
    /// without blocking live readers (safe for WAL mode on Raspberry Pi).
    pub fn backup_to_file(&self, dest: &Path) -> Result<()> {
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        if dest.exists() {
            let _ = std::fs::remove_file(dest);
        }
        let dest = dest.to_path_buf();
        self.write(move |conn| {
            let escaped = dest.to_string_lossy().replace('\'', "''");
            conn.execute(&format!("VACUUM INTO '{escaped}'"), [])?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o600));
            }
            Ok(())
        })
    }

    /// Flushes and truncates the SQLite WAL journal safely prior to low-voltage poweroff.
    pub fn checkpoint_wal(&self) -> Result<()> {
        self.write(move |conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            Ok(())
        })
    }

    /// Flush a batch of RAM-buffered snapshots in a single SQLite transaction (SD-card safe).
    pub fn flush_snapshots(&self, batch: &[SiteSnapshot]) -> Result<usize> {
        if batch.is_empty() {
            return Ok(0);
        }
        let batch = batch.to_vec();
        self.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare_cached(
                    "INSERT OR REPLACE INTO telemetry_points
                     (ts, pv_w, grid_w, load_w, battery_w, soc_pct, battery_v, load_l1_w, load_l2_w, cell_delta_mv)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )?;
                for snap in &batch {
                    let l1: f64 = snap.inverters.iter().map(|i| i.load_power_l1_w).sum();
                    let l2: f64 = snap.inverters.iter().map(|i| i.load_power_l2_w).sum();
                    let delta = snap.battery_bank.cell_delta_mv.unwrap_or(0) as f64;
                    stmt.execute(params![
                        snap.timestamp.timestamp(),
                        snap.totals.pv_power_w,
                        snap.totals.grid_power_w,
                        snap.totals.load_power_w,
                        snap.totals.battery_power_w,
                        snap.totals.battery_soc_pct,
                        snap.totals.battery_voltage_v,
                        l1,
                        l2,
                        delta,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(batch.len())
        })
    }

    /// Query time-series history with optional bucket downsampling (`step_s`).
    pub fn query_history(
        &self,
        from_ts: i64,
        to_ts: i64,
        step_s: i64,
    ) -> Result<Vec<HistoryPoint>> {
        self.read(|conn| {
            let step = step_s.max(1);
            let sql = if step <= 2 {
                "SELECT ts, pv_w, grid_w, load_w, battery_w, soc_pct, battery_v, load_l1_w, load_l2_w, cell_delta_mv
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 ORDER BY ts ASC"
            } else {
                "SELECT (ts / ?3) * ?3 AS bucket,
                        AVG(pv_w), AVG(grid_w), AVG(load_w), AVG(battery_w),
                        AVG(soc_pct), AVG(battery_v), AVG(load_l1_w), AVG(load_l2_w), MAX(cell_delta_mv)
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 GROUP BY bucket
                 ORDER BY bucket ASC"
            };

            let mut stmt = conn.prepare_cached(sql)?;
            let mut out = Vec::new();
            let mut rows = if step <= 2 {
                stmt.query(params![from_ts, to_ts])?
            } else {
                stmt.query(params![from_ts, to_ts, step])?
            };
            while let Some(r) = rows.next()? {
                out.push(HistoryPoint {
                    ts: r.get(0)?,
                    pv_w: r.get(1)?,
                    grid_w: r.get(2)?,
                    load_w: r.get(3)?,
                    battery_w: r.get(4)?,
                    soc_pct: r.get(5)?,
                    battery_v: r.get(6)?,
                    load_l1_w: r.get(7)?,
                    load_l2_w: r.get(8)?,
                    cell_delta_mv: r.get(9)?,
                });
            }
            Ok(out)
        })
    }

    /// Return ordered raw telemetry tuples `(ts, pv_w, grid_w, load_w, battery_w, gen_w)` for Resample Totals.
    pub fn query_telemetry_for_resample(
        &self,
        from_ts: Option<i64>,
        to_ts: Option<i64>,
    ) -> Result<Vec<ResampleTelemetryRow>> {
        self.read(|conn| {
            let lo = from_ts.unwrap_or(0);
            let hi = to_ts.unwrap_or(i64::MAX);
            let mut stmt = conn.prepare_cached(
                "SELECT ts, pv_w, grid_w, load_w, battery_w
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 ORDER BY ts ASC",
            )?;
            let mut rows = stmt.query(params![lo, hi])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, 0.0));
            }
            Ok(out)
        })
    }

    /// Export history range as RFC 4180 CSV.
    pub fn export_history_csv(&self, from_ts: i64, to_ts: i64, step_s: i64) -> Result<String> {
        let pts = self.query_history(from_ts, to_ts, step_s)?;
        let mut csv = String::from(
            "timestamp_utc,pv_w,grid_w,load_w,battery_w,soc_pct,battery_v,load_l1_w,load_l2_w,cell_delta_mv\n",
        );
        for p in pts {
            let iso = DateTime::<Utc>::from_timestamp(p.ts, 0)
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| p.ts.to_string());
            csv.push_str(&format!(
                "{iso},{:.1},{:.1},{:.1},{:.1},{:.1},{:.2},{:.1},{:.1},{:.0}\n",
                p.pv_w,
                p.grid_w,
                p.load_w,
                p.battery_w,
                p.soc_pct,
                p.battery_v,
                p.load_l1_w,
                p.load_l2_w,
                p.cell_delta_mv
            ));
        }
        Ok(csv)
    }

    /// Export daily energy & TOU financial ledger as RFC 4180 CSV.
    pub fn export_daily_totals_csv(&self, limit: usize) -> Result<String> {
        let days = self.query_daily_totals(limit)?;
        let mut csv = String::from(
            "date,pv_kwh,load_kwh,grid_import_kwh,grid_export_kwh,battery_charge_kwh,battery_discharge_kwh,generator_kwh,grid_import_cost_usd,grid_export_credit_usd,estimated_savings_usd\n",
        );
        for d in &days {
            csv.push_str(&format!(
                "{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.2},{:.2},{:.2}\n",
                d.date,
                d.pv_kwh,
                d.load_kwh,
                d.grid_import_kwh,
                d.grid_export_kwh,
                d.battery_charge_kwh,
                d.battery_discharge_kwh,
                d.generator_kwh,
                d.grid_import_cost_usd,
                d.grid_export_credit_usd,
                d.estimated_savings_usd
            ));
        }
        Ok(csv)
    }

    pub fn upsert_daily_totals(&self, d: &DailyEnergyTotals) -> Result<()> {
        let d = d.clone();
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO energy_daily
                 (date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh, battery_charge_kwh,
                  battery_discharge_kwh, generator_kwh, grid_import_cost_usd, grid_export_credit_usd,
                  estimated_savings_usd)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(date) DO UPDATE SET
                   pv_kwh=excluded.pv_kwh,
                   grid_import_kwh=excluded.grid_import_kwh,
                   grid_export_kwh=excluded.grid_export_kwh,
                   load_kwh=excluded.load_kwh,
                   battery_charge_kwh=excluded.battery_charge_kwh,
                   battery_discharge_kwh=excluded.battery_discharge_kwh,
                   generator_kwh=excluded.generator_kwh,
                   grid_import_cost_usd=excluded.grid_import_cost_usd,
                   grid_export_credit_usd=excluded.grid_export_credit_usd,
                   estimated_savings_usd=excluded.estimated_savings_usd")?.execute(                params![
                    d.date,
                    d.pv_kwh,
                    d.grid_import_kwh,
                    d.grid_export_kwh,
                    d.load_kwh,
                    d.battery_charge_kwh,
                    d.battery_discharge_kwh,
                    d.generator_kwh,
                    d.grid_import_cost_usd,
                    d.grid_export_credit_usd,
                    d.estimated_savings_usd
                ])?;
            Ok(())
        })
    }

    /// Upsert a batch of resampled daily totals inside a single transaction.
    pub fn upsert_daily_totals_batch(&self, days: &[DailyEnergyTotals]) -> Result<usize> {
        let days = days.to_vec();
        self.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO energy_daily
                     (date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh, battery_charge_kwh,
                      battery_discharge_kwh, generator_kwh, grid_import_cost_usd, grid_export_credit_usd,
                      estimated_savings_usd)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                     ON CONFLICT(date) DO UPDATE SET
                       pv_kwh=excluded.pv_kwh,
                       grid_import_kwh=excluded.grid_import_kwh,
                       grid_export_kwh=excluded.grid_export_kwh,
                       load_kwh=excluded.load_kwh,
                       battery_charge_kwh=excluded.battery_charge_kwh,
                       battery_discharge_kwh=excluded.battery_discharge_kwh,
                       generator_kwh=excluded.generator_kwh,
                       grid_import_cost_usd=excluded.grid_import_cost_usd,
                       grid_export_credit_usd=excluded.grid_export_credit_usd,
                       estimated_savings_usd=excluded.estimated_savings_usd",
                )?;
                for d in &days {
                    stmt.execute(params![
                        d.date,
                        d.pv_kwh,
                        d.grid_import_kwh,
                        d.grid_export_kwh,
                        d.load_kwh,
                        d.battery_charge_kwh,
                        d.battery_discharge_kwh,
                        d.generator_kwh,
                        d.grid_import_cost_usd,
                        d.grid_export_credit_usd,
                        d.estimated_savings_usd
                    ])?;
                }
            }
            tx.commit()?;
            Ok(days.len())
        })
    }

    pub fn query_daily_totals(&self, limit: usize) -> Result<Vec<DailyEnergyTotals>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh,
                        battery_charge_kwh, battery_discharge_kwh, generator_kwh,
                        grid_import_cost_usd, grid_export_credit_usd, estimated_savings_usd
                 FROM energy_daily
                 ORDER BY date DESC
                 LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(DailyEnergyTotals {
                    date: r.get(0)?,
                    pv_kwh: r.get(1)?,
                    grid_import_kwh: r.get(2)?,
                    grid_export_kwh: r.get(3)?,
                    load_kwh: r.get(4)?,
                    battery_charge_kwh: r.get(5)?,
                    battery_discharge_kwh: r.get(6)?,
                    generator_kwh: r.get(7)?,
                    grid_import_cost_usd: r.get(8)?,
                    grid_export_credit_usd: r.get(9)?,
                    estimated_savings_usd: r.get(10)?,
                });
            }
            out.reverse();
            Ok(out)
        })
    }

    pub fn record_alert(&self, severity: &str, title: &str, message: &str) -> Result<()> {
        let (severity, title, message) =
            (severity.to_string(), title.to_string(), message.to_string());
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO alert_events (timestamp, severity, title, message, resolved) VALUES (?1,?2,?3,?4,0)")?.execute(params![Utc::now().to_rfc3339(), severity, title, message])?;
            Ok(())
        })
    }

    /// Mark one alert event resolved (Phase 3 #21: the alert log was
    /// read-only until this existed). Returns `Ok(true)` when this call
    /// flipped it, `Ok(false)` when it was already resolved, and an
    /// error when no event with that id exists. Resolving is one-way:
    /// there is no un-resolve; a re-occurring condition records a new
    /// event instead.
    pub fn resolve_alert(&self, id: i64) -> Result<bool> {
        self.write(move |conn| {
            let changed = conn
                .prepare_cached(
                    "UPDATE alert_events SET resolved = 1 WHERE id = ?1 AND resolved = 0",
                )?
                .execute(params![id])?;
            if changed > 0 {
                return Ok(true);
            }
            let exists: i64 = conn
                .prepare_cached("SELECT COUNT(*) FROM alert_events WHERE id = ?1")?
                .query_row(params![id], |r| r.get(0))?;
            if exists > 0 {
                Ok(false)
            } else {
                anyhow::bail!("no alert event with id {id}")
            }
        })
    }

    pub fn recent_alerts(&self, limit: usize) -> Result<Vec<AlertEventRecord>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, timestamp, severity, title, message, resolved
                 FROM alert_events ORDER BY id DESC LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(AlertEventRecord {
                    id: r.get(0)?,
                    timestamp: r.get(1)?,
                    severity: r.get(2)?,
                    title: r.get(3)?,
                    message: r.get(4)?,
                    resolved: r.get::<_, i64>(5)? != 0,
                });
            }
            Ok(out)
        })
    }

    // --- Phase 3 #19: live-scan register-map verifications ---

    /// Record (or replace) the live-scan verification for one device.
    /// Called only by the detection confirm step, with the scan that
    /// actually matched this device — never by a manual write path.
    pub fn record_profile_verification(&self, rec: &ProfileVerificationRecord) -> Result<()> {
        let rec = rec.clone();
        self.write(move |conn| {
            let mut ev = rec.evidence.clone();
            ev.push(format!("profile_content_hash:{}", rec.profile_content_hash));
            let evidence_json = serde_json::to_string(&ev)?;
            conn.prepare_cached(
                "INSERT OR REPLACE INTO profile_verifications
                 (device_id, profile_id, transport_fingerprint, scan_id, confidence,
                  evidence_json, verified_at, method)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            )?
            .execute(params![
                rec.device_id,
                rec.profile_id,
                rec.transport_fingerprint,
                rec.scan_id,
                rec.confidence,
                evidence_json,
                rec.verified_at,
                rec.method,
            ])?;
            Ok(())
        })
    }

    fn verification_from_row(r: &rusqlite::Row) -> rusqlite::Result<ProfileVerificationRecord> {
        let evidence_json: String = r.get(5)?;
        let mut evidence: Vec<String> = serde_json::from_str(&evidence_json).unwrap_or_default();
        let profile_content_hash = evidence
            .iter()
            .find_map(|e| {
                e.strip_prefix("profile_content_hash:")
                    .map(|s| s.to_string())
            })
            .unwrap_or_default();
        evidence.retain(|e| !e.starts_with("profile_content_hash:"));
        Ok(ProfileVerificationRecord {
            device_id: r.get(0)?,
            profile_id: r.get(1)?,
            transport_fingerprint: r.get(2)?,
            scan_id: r.get(3)?,
            confidence: r.get(4)?,
            evidence,
            verified_at: r.get(6)?,
            method: r.get(7)?,
            profile_content_hash,
        })
    }

    pub fn profile_verification(
        &self,
        device_id: &str,
    ) -> Result<Option<ProfileVerificationRecord>> {
        let device_id = device_id.to_string();
        self.read(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT device_id, profile_id, transport_fingerprint, scan_id, confidence,
                        evidence_json, verified_at, method
                 FROM profile_verifications WHERE device_id = ?1",
            )?;
            let mut rows = stmt.query(params![device_id])?;
            match rows.next()? {
                Some(r) => Ok(Some(Self::verification_from_row(r)?)),
                None => Ok(None),
            }
        })
    }

    pub fn list_profile_verifications(&self) -> Result<Vec<ProfileVerificationRecord>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT device_id, profile_id, transport_fingerprint, scan_id, confidence,
                        evidence_json, verified_at, method
                 FROM profile_verifications ORDER BY device_id",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(Self::verification_from_row(r)?);
            }
            Ok(out)
        })
    }

    /// Whether this device's register map is verified by a live scan:
    /// a verification row exists for it AND still matches its current
    /// profile + transport. This is the write-gate check the pipeline
    /// consults alongside the shipped `register_map_verified` flag.
    pub fn device_map_verified(&self, dev: &DeviceConfig, profile_content_hash: &str) -> bool {
        self.profile_verification(&dev.id)
            .ok()
            .flatten()
            .map(|rec| rec.matches_device(dev) && rec.profile_content_hash == profile_content_hash)
            .unwrap_or(false)
    }

    // --- Phase 2: Verified Settings Write Audit Log ---

    pub fn record_write_audit(&self, res: &WriteResult) -> Result<()> {
        let res = res.clone();
        self.write(move |conn| {
            let date_utc = res.timestamp.format("%Y-%m-%d").to_string();
            conn.prepare_cached(
                "INSERT OR REPLACE INTO write_audit_log
                 (id, timestamp, date_utc, device_id, setting_key, address, previous_value,
                  requested_value, verified_value, status, message, source, latency_ms)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            )?
            .execute(params![
                res.id,
                res.timestamp.to_rfc3339(),
                date_utc,
                res.device_id,
                res.setting_key,
                res.address as i64,
                res.previous_value,
                res.requested_value,
                res.verified_value,
                res.status.as_str(),
                res.message,
                res.source.as_str(),
                res.latency_ms as i64,
            ])?;
            Ok(())
        })
    }

    pub fn recent_write_audits(&self, limit: usize) -> Result<Vec<WriteResult>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, timestamp, device_id, setting_key, address, previous_value,
                        requested_value, verified_value, status, message, source, latency_ms
                 FROM write_audit_log
                 ORDER BY timestamp DESC
                 LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let ts_str: String = r.get(1)?;
                let ts = DateTime::parse_from_rfc3339(&ts_str)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                let status_str: String = r.get(8)?;
                let source_str: String = r.get(10)?;
                out.push(WriteResult {
                    id: r.get(0)?,
                    timestamp: ts,
                    device_id: r.get(2)?,
                    setting_key: r.get(3)?,
                    address: r.get::<_, i64>(4)? as u16,
                    previous_value: r.get(5)?,
                    requested_value: r.get(6)?,
                    verified_value: r.get(7)?,
                    status: parse_write_status(&status_str),
                    message: r.get(9)?,
                    source: parse_write_source(&source_str),
                    latency_ms: r.get::<_, i64>(11)? as u64,
                });
            }
            Ok(out)
        })
    }

    /// Count actual EEPROM writes (`APPLIED` or `MISMATCH`) executed today UTC for EEPROM wear guard recovery.
    pub fn today_eeprom_write_counts(&self) -> Result<Vec<(String, String, u32)>> {
        self.read(|conn| {
            let today = Utc::now().format("%Y-%m-%d").to_string();
            let mut stmt = conn.prepare_cached(
                "SELECT device_id, setting_key, COUNT(*)
                 FROM write_audit_log
                 WHERE date_utc = ?1 AND status IN ('APPLIED', 'MISMATCH')
                 GROUP BY device_id, setting_key",
            )?;
            let mut rows = stmt.query(params![today])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u32));
            }
            Ok(out)
        })
    }

    // --- Phase 2: Local Automation Rules & Audit Log ---

    pub fn load_automation_rules(&self) -> Result<Vec<AutomationRule>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT rule_json FROM automation_rules ORDER BY priority ASC, id ASC",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let json: String = r.get(0)?;
                if let Ok(rule) = serde_json::from_str::<AutomationRule>(&json) {
                    out.push(rule);
                }
            }
            Ok(out)
        })
    }

    pub fn upsert_automation_rule(&self, rule: &AutomationRule) -> Result<()> {
        let rule = rule.clone();
        self.write(move |conn| {
            let json = serde_json::to_string(&rule)?;
            conn.prepare_cached(
                "INSERT INTO automation_rules (id, priority, rule_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                   priority = excluded.priority,
                   rule_json = excluded.rule_json,
                   updated_at = excluded.updated_at",
            )?
            .execute(params![
                rule.id,
                rule.priority,
                json,
                Utc::now().to_rfc3339()
            ])?;
            Ok(())
        })
    }

    pub fn delete_automation_rule(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        self.write(move |conn| {
            let affected = conn
                .prepare_cached("DELETE FROM automation_rules WHERE id = ?1")?
                .execute(params![id])?;
            Ok(affected > 0)
        })
    }

    pub fn record_automation_audit(
        &self,
        rule_id: &str,
        rule_name: &str,
        event_kind: &str,
        summary: &str,
    ) -> Result<()> {
        let (rule_id, rule_name, event_kind, summary) = (
            rule_id.to_string(),
            rule_name.to_string(),
            event_kind.to_string(),
            summary.to_string(),
        );
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO automation_audit_log (timestamp, rule_id, rule_name, event_kind, summary)
                 VALUES (?1, ?2, ?3, ?4, ?5)")?.execute(                params![
                    Utc::now().to_rfc3339(),
                    rule_id,
                    rule_name,
                    event_kind,
                    summary
                ])?;
            Ok(())
        })
    }

    pub fn recent_automation_audits(&self, limit: usize) -> Result<Vec<AutomationAuditRecord>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT id, timestamp, rule_id, rule_name, event_kind, summary
                 FROM automation_audit_log
                 ORDER BY id DESC
                 LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(AutomationAuditRecord {
                    id: r.get(0)?,
                    timestamp: r.get(1)?,
                    rule_id: r.get(2)?,
                    rule_name: r.get(3)?,
                    event_kind: r.get(4)?,
                    summary: r.get(5)?,
                });
            }
            Ok(out)
        })
    }
}

/// Phase 1.2 (audit 2.1): async twins of the sync API. Each runs the
/// sync call on Tokio's blocking pool (the writer actor / read pool
/// still do the actual SQLite work on their own threads), so no
/// SQLite call ever executes on — or blocks — an async worker.
/// Arguments are owned clones; `Storage` itself is a cheap Arc clone.
impl Storage {
    /// Run any sync storage closure on the blocking pool.
    pub async fn blocking<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Storage) -> Result<T> + Send + 'static,
    {
        let storage = self.clone();
        tokio::task::spawn_blocking(move || f(&storage))
            .await
            .map_err(|e| anyhow::anyhow!("storage blocking task failed: {e}"))?
    }

    pub async fn load_config_async(&self) -> Result<Option<AppConfig>> {
        self.blocking(|s| s.load_config()).await
    }
    pub async fn save_config_async(&self, cfg: AppConfig) -> Result<()> {
        self.blocking(move |s| s.save_config(&cfg)).await
    }
    pub async fn save_config_arc_async(&self, cfg: Arc<AppConfig>) -> Result<()> {
        self.blocking(move |s| s.save_config(&cfg)).await
    }
    pub async fn load_kv_async(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.blocking(move |s| s.load_kv(&key)).await
    }
    pub async fn save_kv_async(&self, key: &str, value: &str) -> Result<()> {
        let (key, value) = (key.to_string(), value.to_string());
        self.blocking(move |s| s.save_kv(&key, &value)).await
    }
    /// Batch KV writes in ONE blocking hop (auth flows persist
    /// several keys per operation; one thread hop, not one per key).
    pub async fn save_kv_batch_async(&self, pairs: Vec<(String, String)>) -> Result<()> {
        self.blocking(move |s| {
            for (k, v) in &pairs {
                s.save_kv(k, v)?;
            }
            Ok(())
        })
        .await
    }
    pub async fn backup_to_file_async(&self, dest: std::path::PathBuf) -> Result<()> {
        self.blocking(move |s| s.backup_to_file(&dest)).await
    }
    pub async fn checkpoint_wal_async(&self) -> Result<()> {
        self.blocking(|s| s.checkpoint_wal()).await
    }
    pub async fn flush_snapshots_async(&self, batch: Vec<SiteSnapshot>) -> Result<usize> {
        self.blocking(move |s| s.flush_snapshots(&batch)).await
    }
    pub async fn query_history_async(
        &self,
        from_ts: i64,
        to_ts: i64,
        step_s: i64,
    ) -> Result<Vec<HistoryPoint>> {
        self.blocking(move |s| s.query_history(from_ts, to_ts, step_s))
            .await
    }
    pub async fn query_telemetry_for_resample_async(
        &self,
        from_ts: Option<i64>,
        to_ts: Option<i64>,
    ) -> Result<Vec<ResampleTelemetryRow>> {
        self.blocking(move |s| s.query_telemetry_for_resample(from_ts, to_ts))
            .await
    }
    pub async fn export_history_csv_async(
        &self,
        from_ts: i64,
        to_ts: i64,
        step_s: i64,
    ) -> Result<String> {
        self.blocking(move |s| s.export_history_csv(from_ts, to_ts, step_s))
            .await
    }
    pub async fn export_daily_totals_csv_async(&self, limit: usize) -> Result<String> {
        self.blocking(move |s| s.export_daily_totals_csv(limit))
            .await
    }
    pub async fn upsert_daily_totals_async(&self, d: DailyEnergyTotals) -> Result<()> {
        self.blocking(move |s| s.upsert_daily_totals(&d)).await
    }
    pub async fn upsert_daily_totals_batch_async(
        &self,
        days: Vec<DailyEnergyTotals>,
    ) -> Result<usize> {
        self.blocking(move |s| s.upsert_daily_totals_batch(&days))
            .await
    }
    pub async fn query_daily_totals_async(&self, limit: usize) -> Result<Vec<DailyEnergyTotals>> {
        self.blocking(move |s| s.query_daily_totals(limit)).await
    }
    pub async fn record_alert_async(
        &self,
        severity: &str,
        title: &str,
        message: &str,
    ) -> Result<()> {
        let (severity, title, message) =
            (severity.to_string(), title.to_string(), message.to_string());
        self.blocking(move |s| s.record_alert(&severity, &title, &message))
            .await
    }
    pub async fn resolve_alert_async(&self, id: i64) -> Result<bool> {
        self.blocking(move |s| s.resolve_alert(id)).await
    }
    pub async fn recent_alerts_async(&self, limit: usize) -> Result<Vec<AlertEventRecord>> {
        self.blocking(move |s| s.recent_alerts(limit)).await
    }
    pub async fn record_profile_verification_async(
        &self,
        rec: ProfileVerificationRecord,
    ) -> Result<()> {
        self.blocking(move |s| s.record_profile_verification(&rec))
            .await
    }
    pub async fn list_profile_verifications_async(&self) -> Result<Vec<ProfileVerificationRecord>> {
        self.blocking(|s| s.list_profile_verifications()).await
    }
    pub async fn device_map_verified_async(
        &self,
        dev: DeviceConfig,
        profile_content_hash: String,
    ) -> bool {
        self.blocking(move |s| Ok(s.device_map_verified(&dev, &profile_content_hash)))
            .await
            .unwrap_or(false)
    }
    pub async fn record_write_audit_async(&self, res: WriteResult) -> Result<()> {
        self.blocking(move |s| s.record_write_audit(&res)).await
    }
    pub async fn recent_write_audits_async(&self, limit: usize) -> Result<Vec<WriteResult>> {
        self.blocking(move |s| s.recent_write_audits(limit)).await
    }
    pub async fn load_automation_rules_async(&self) -> Result<Vec<AutomationRule>> {
        self.blocking(|s| s.load_automation_rules()).await
    }
    pub async fn upsert_automation_rule_async(&self, rule: AutomationRule) -> Result<()> {
        self.blocking(move |s| s.upsert_automation_rule(&rule))
            .await
    }
    pub async fn delete_automation_rule_async(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        self.blocking(move |s| s.delete_automation_rule(&id)).await
    }
    pub async fn record_automation_audit_async(
        &self,
        rule_id: &str,
        rule_name: &str,
        event_kind: &str,
        summary: &str,
    ) -> Result<()> {
        let (a, b, c, d) = (
            rule_id.to_string(),
            rule_name.to_string(),
            event_kind.to_string(),
            summary.to_string(),
        );
        self.blocking(move |s| s.record_automation_audit(&a, &b, &c, &d))
            .await
    }
    pub async fn recent_automation_audits_async(
        &self,
        limit: usize,
    ) -> Result<Vec<AutomationAuditRecord>> {
        self.blocking(move |s| s.recent_automation_audits(limit))
            .await
    }
    pub async fn run_telemetry_retention_async(
        &self,
        now_ts: i64,
        raw_keep_days: i64,
        run_vacuum: bool,
    ) -> Result<RetentionReport> {
        self.blocking(move |s| s.run_telemetry_retention(now_ts, raw_keep_days, run_vacuum))
            .await
    }
}

fn parse_write_status(s: &str) -> WriteStatus {
    match s {
        "APPLIED" => WriteStatus::Applied,
        "UNCHANGED" => WriteStatus::Unchanged,
        "DRY_RUN" => WriteStatus::DryRun,
        "COOLDOWN_BLOCKED" => WriteStatus::CooldownBlocked,
        "DAILY_CAP_BLOCKED" => WriteStatus::DailyCapBlocked,
        "MISMATCH" => WriteStatus::Mismatch,
        "TRANSPORT_ERROR" => WriteStatus::TransportError,
        _ => WriteStatus::Rejected,
    }
}

fn parse_write_source(s: &str) -> WriteSource {
    match s {
        "ui" => WriteSource::Ui,
        "web_socket" => WriteSource::WebSocket,
        "mqtt" => WriteSource::Mqtt,
        "automation" => WriteSource::Automation,
        "cli" => WriteSource::Cli,
        _ => WriteSource::Rest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_core::{
        BatteryBankMetrics, CompareOp, LogicOp, RuleAction, RuleCondition, SystemMetrics,
        TotalsMetrics,
    };

    #[test]
    fn sqlite_wal_flush_and_query_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("osp_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let db = Storage::open(&tmp).unwrap();

        let now = Utc::now();
        let snap = SiteSnapshot {
            site_id: "home".into(),
            site_name: "Test".into(),
            timestamp: now,
            stale: false,
            age_seconds: 0.0,
            totals: TotalsMetrics {
                pv_power_w: 6420.0,
                grid_power_w: -1200.0,
                load_power_w: 3100.0,
                battery_power_w: 2120.0,
                battery_soc_pct: 78.5,
                battery_voltage_v: 53.2,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: Some("Off-Peak".into()),
            active_tou_rate_usd: Some(0.16),
        };

        assert_eq!(db.flush_snapshots(&[snap]).unwrap(), 1);
        let hist = db
            .query_history(now.timestamp() - 60, now.timestamp() + 60, 1)
            .unwrap();
        assert_eq!(hist.len(), 1);
        assert!((hist[0].pv_w - 6420.0).abs() < 1e-3);

        let csv = db
            .export_history_csv(now.timestamp() - 60, now.timestamp() + 60, 1)
            .unwrap();
        assert!(csv.contains("6420.0"));

        // Verify Phase 2 write audit + automation rule persistence
        let wr = WriteResult {
            id: "wr-1".into(),
            timestamp: now,
            device_id: "inverter_1".into(),
            setting_key: "work_mode".into(),
            address: 13824,
            previous_value: Some(0.0),
            requested_value: 1.0,
            verified_value: Some(1.0),
            status: WriteStatus::Applied,
            message: "ok".into(),
            source: WriteSource::Ui,
            latency_ms: 42,
        };
        db.record_write_audit(&wr).unwrap();
        let audits = db.recent_write_audits(10).unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].status, WriteStatus::Applied);
        let counts = db.today_eeprom_write_counts().unwrap();
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].2, 1);

        let rule = AutomationRule {
            id: "r1".into(),
            name: "Low SOC Alert".into(),
            description: "Alert below 20%".into(),
            enabled: true,
            priority: 5,
            logic: LogicOp::And,
            conditions: vec![RuleCondition::BatterySoc {
                op: CompareOp::Lt,
                value: 20.0,
                hysteresis: 2.0,
            }],
            actions: vec![RuleAction::SendAlert {
                severity: "warning".into(),
                title: "Low Battery".into(),
                message: "SOC < 20%".into(),
                notify_on_clear: true,
            }],
            min_dwell_s: 15,
            cooldown_s: 300,
            dry_run: true,
        };
        db.upsert_automation_rule(&rule).unwrap();
        assert_eq!(db.load_automation_rules().unwrap().len(), 1);
        db.record_automation_audit("r1", "Low SOC Alert", "dry_run", "would fire")
            .unwrap();
        assert_eq!(db.recent_automation_audits(5).unwrap().len(), 1);
        assert!(db.delete_automation_rule("r1").unwrap());
        assert!(db.load_automation_rules().unwrap().is_empty());

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn telemetry_retention_downsamples_old_rows_and_preserves_recent_raw_points() {
        let tmp =
            std::env::temp_dir().join(format!("osp_retention_test_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let db = Storage::open(&tmp).unwrap();

        let now_ts: i64 = 1_750_000_000;
        let old_bucket_a = ((now_ts - 35 * 86_400) / 300) * 300;
        let old_bucket_b = old_bucket_a + 300;
        let recent_base = now_ts - 3600;

        let make_snap = |ts: i64, pv_w: f64, cell_delta_mv: u16| SiteSnapshot {
            site_id: "home".into(),
            site_name: "Test".into(),
            timestamp: DateTime::<Utc>::from_timestamp(ts, 0).unwrap(),
            stale: false,
            age_seconds: 0.0,
            totals: TotalsMetrics {
                pv_power_w: pv_w,
                load_power_w: 1000.0,
                battery_soc_pct: 75.0,
                battery_voltage_v: 52.8,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: BatteryBankMetrics {
                cell_delta_mv: Some(cell_delta_mv),
                ..Default::default()
            },
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };

        let mut batch = Vec::new();
        // 10 high-frequency raw points in old bucket A (avg pv = 1000..1900 -> 1450, max delta = 39)
        for i in 0..10 {
            batch.push(make_snap(
                old_bucket_a + i * 2,
                1000.0 + (i as f64) * 100.0,
                30 + i as u16,
            ));
        }
        // 10 high-frequency raw points in old bucket B (pv = 2000)
        for i in 0..10 {
            batch.push(make_snap(old_bucket_b + i * 2, 2000.0, 18));
        }
        // 5 recent high-frequency raw points (must stay untouched)
        for i in 0..5 {
            batch.push(make_snap(recent_base + i * 2, 3500.0, 12));
        }
        db.flush_snapshots(&batch).unwrap();

        let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
        assert_eq!(rep.raw_deleted, 20);
        assert_eq!(rep.downsampled_inserted, 2);
        assert!(rep.vacuumed);

        let old_pts = db
            .query_history(old_bucket_a - 10, old_bucket_b + 300, 1)
            .unwrap();
        assert_eq!(
            old_pts.len(),
            2,
            "Old raw rows must be collapsed into 2 five-minute buckets"
        );
        assert_eq!(old_pts[0].ts, old_bucket_a);
        assert!((old_pts[0].pv_w - 1450.0).abs() < 1e-6);
        assert!((old_pts[0].cell_delta_mv - 39.0).abs() < 1e-6);
        assert_eq!(old_pts[1].ts, old_bucket_b);
        assert!((old_pts[1].pv_w - 2000.0).abs() < 1e-6);

        let recent_pts = db.query_history(recent_base - 10, now_ts, 1).unwrap();
        assert_eq!(
            recent_pts.len(),
            5,
            "Recent (<30d) raw 2s points must be preserved"
        );

        // Second run is a no-op (no unnecessary SD-card rewrite)
        let rep2 = db.run_telemetry_retention(now_ts, 30, true).unwrap();
        assert_eq!(rep2.raw_deleted, 0);
        assert_eq!(rep2.downsampled_inserted, 0);
        assert!(!rep2.vacuumed);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn resolve_alert_flips_resolved_once_and_404s_unknown_id() {
        let tmp = std::env::temp_dir().join(format!("osp_test_alerts_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let db = Storage::open(&tmp).unwrap();

        db.record_alert("warning", "Low SOC", "Battery below 20%")
            .unwrap();
        db.record_alert("info", "Test", "Just a test").unwrap();
        let events = db.recent_alerts(10).unwrap();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| !e.resolved));
        let first_id = events[0].id;

        // First resolve flips it; second is a no-op, not an error.
        assert!(db.resolve_alert(first_id).unwrap());
        assert!(!db.resolve_alert(first_id).unwrap());

        let events = db.recent_alerts(10).unwrap();
        let first = events.iter().find(|e| e.id == first_id).unwrap();
        assert!(first.resolved);
        assert!(events
            .iter()
            .filter(|e| e.id != first_id)
            .all(|e| !e.resolved));

        assert!(db.resolve_alert(first_id + 1000).is_err());

        let _ = std::fs::remove_file(&tmp);
    }

    fn test_verification_record(device_id: &str) -> ProfileVerificationRecord {
        ProfileVerificationRecord {
            device_id: device_id.into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            transport_fingerprint: serde_json::to_string(
                &DeviceConfig {
                    id: device_id.into(),
                    name: "RX-12K".into(),
                    profile_id: "ruixu_rx12k_saj_h2".into(),
                    enabled: true,
                    allow_writes: false,
                    transport: opensolar_core::TransportConfig::ModbusTcp {
                        host: "127.0.0.1".into(),
                        port: 15020,
                        unit_id: 1,
                    },
                }
                .transport,
            )
            .unwrap(),
            scan_id: "scan-1".into(),
            confidence: 0.93,
            evidence: vec!["holding@16384: 12/12 sane".into()],
            verified_at: "2026-12-07T00:00:00Z".into(),
            method: "live-scan".into(),
            profile_content_hash: "testhash".into(),
        }
    }

    #[test]
    fn profile_verification_roundtrips_and_matches_only_current_device() {
        let tmp = std::env::temp_dir().join(format!("osp_test_verify_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let db = Storage::open(&tmp).unwrap();

        let dev = DeviceConfig {
            id: "detected-ruixu_rx12k_saj_h2".into(),
            name: "RX-12K".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            enabled: true,
            allow_writes: false,
            transport: opensolar_core::TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port: 15020,
                unit_id: 1,
            },
        };
        assert!(!db.device_map_verified(&dev, "testhash"));

        let rec = test_verification_record(&dev.id);
        db.record_profile_verification(&rec).unwrap();
        assert!(db.device_map_verified(&dev, "testhash"));
        assert_eq!(db.list_profile_verifications().unwrap().len(), 1);

        // Same device, different transport (port moved) -> no longer verified.
        let mut moved = dev.clone();
        moved.transport = opensolar_core::TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port: 15021,
            unit_id: 1,
        };
        assert!(!db.device_map_verified(&moved, "testhash"));

        // Same transport, different profile -> no longer verified.
        let mut swapped = dev.clone();
        swapped.profile_id = "eg4_12000xp_luxpower".into();
        assert!(!db.device_map_verified(&swapped, "testhash"));

        // A re-scan replaces the row (INSERT OR REPLACE).
        let mut rec2 = rec.clone();
        rec2.confidence = 0.97;
        rec2.scan_id = "scan-2".into();
        db.record_profile_verification(&rec2).unwrap();
        assert_eq!(db.list_profile_verifications().unwrap().len(), 1);
        assert_eq!(
            db.profile_verification(&dev.id)
                .unwrap()
                .unwrap()
                .confidence,
            0.97
        );
        assert!(db.profile_verification("no-such-device").unwrap().is_none());

        let _ = std::fs::remove_file(&tmp);
    }
    fn temp_db(tag: &str) -> std::path::PathBuf {
        let tmp = std::env::temp_dir().join(format!(
            "osp_{tag}_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_file(&tmp);
        tmp
    }

    #[test]
    fn phase11_pragmas_indexes_and_writer_survives_panic() {
        let tmp = temp_db("pragmas");
        let db = Storage::open(&tmp).unwrap();
        let (busy, journal_limit, auto_vacuum, audit_idx, auto_idx) = db
            .read(|conn| {
                let pragma = |name: &str| -> Result<i64> {
                    Ok(conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?)
                };
                let idx = |name: &str| -> Result<i64> {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                        params![name],
                        |r| r.get(0),
                    )?)
                };
                Ok((
                    pragma("busy_timeout")?,
                    pragma("journal_size_limit")?,
                    pragma("auto_vacuum")?,
                    idx("idx_write_audit_date_status")?,
                    idx("idx_automation_audit_ts")?,
                ))
            })
            .unwrap();
        assert_eq!(busy, 5000);
        assert_eq!(journal_limit, 8 * 1024 * 1024);
        assert_eq!(auto_vacuum, 2, "INCREMENTAL auto-vacuum");
        assert_eq!(audit_idx, 1);
        assert_eq!(auto_idx, 1);

        // A panicking write job is an error for its caller, not a dead
        // writer / poisoned lock for everyone after it.
        let panicked: Result<()> = db.write(|_| panic!("simulated write panic"));
        assert!(panicked.is_err());
        db.save_kv("after_panic", "ok").unwrap();
        let mem = Storage::open(Path::new(":memory:")).unwrap();
        mem.save_kv("k", "v").unwrap();
        assert_eq!(mem.load_kv("k").unwrap().as_deref(), Some("v"));
        assert_eq!(db.load_kv("after_panic").unwrap().as_deref(), Some("ok"));
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn retention_two_year_history_rewrites_only_the_new_day() {
        let tmp = temp_db("retention2y");
        let db = Storage::open(&tmp).unwrap();
        // Day-aligned timeline: cutoff at `cutoff`, one newly-expired
        // raw day just below it, two years of 5-min buckets below that.
        let cutoff: i64 = 1_749_945_600; // divisible by 86400 and 300
        assert_eq!(cutoff % 86_400, 0);
        let new_day_start = cutoff - 86_400;
        let history_start = new_day_start - 730 * 86_400;
        let now_ts = cutoff + 30 * 86_400;
        db.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut ins = tx.prepare_cached(
                    "INSERT INTO telemetry_points VALUES (?1,?2,0,1000,0,75,52.8,0,0,10)",
                )?;
                let mut ts = history_start;
                while ts < new_day_start {
                    ins.execute(params![ts, 1000.0])?;
                    ts += 300;
                }
                // Newly-expired raw day at 30s spacing, distinct value.
                let mut ts = new_day_start;
                while ts < cutoff {
                    ins.execute(params![ts, 2000.0])?;
                    ts += 30;
                }
                // Recent raw points above the cutoff stay untouched.
                for i in 0..5 {
                    ins.execute(params![cutoff + i * 2, 3500.0])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();

        let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
        assert_eq!(rep.raw_deleted, 2880, "only the new raw day is deleted");
        assert_eq!(
            rep.downsampled_inserted, 288,
            "only its 288 buckets inserted"
        );
        assert!(rep.vacuumed);

        let (history_rows, history_pv, new_rows, recent_rows) = db
            .read(|conn| {
                let count = |lo: i64, hi: i64| -> Result<i64> {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM telemetry_points WHERE ts>=?1 AND ts<?2",
                        params![lo, hi],
                        |r| r.get(0),
                    )?)
                };
                Ok((
                    count(history_start, new_day_start)?,
                    conn.query_row(
                        "SELECT AVG(pv_w) FROM telemetry_points WHERE ts<?1",
                        params![new_day_start],
                        |r| r.get::<_, f64>(0),
                    )?,
                    count(new_day_start, cutoff)?,
                    count(cutoff, cutoff + 86_400)?,
                ))
            })
            .unwrap();
        assert_eq!(history_rows, 730 * 288, "2y of buckets untouched");
        assert!((history_pv - 1000.0).abs() < 1e-9);
        assert_eq!(new_rows, 288);
        assert_eq!(recent_rows, 5);

        // Next day: another raw day crosses; again only that day moves.
        db.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut ins = tx.prepare_cached(
                    "INSERT OR REPLACE INTO telemetry_points VALUES (?1,3000,0,1000,0,75,52.8,0,0,10)",
                )?;
                let mut ts = cutoff;
                while ts < cutoff + 86_400 {
                    ins.execute(params![ts])?;
                    ts += 30;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        let rep2 = db
            .run_telemetry_retention(now_ts + 86_400, 30, true)
            .unwrap();
        // 2880 grid points + 4 unaligned recent points from day one.
        assert_eq!(rep2.raw_deleted, 2884);
        assert_eq!(rep2.downsampled_inserted, 288);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn wal_readers_run_during_writer_transaction_and_backup() {
        let tmp = temp_db("walreader");
        let backup = temp_db("walbackup");
        let db = std::sync::Arc::new(Storage::open(&tmp).unwrap());
        db.save_kv("seed", "1").unwrap();

        // Writer holds an open transaction (simulated SD stall mid-flush);
        // WAL readers must still answer promptly with pre-tx data.
        let writer_db = std::sync::Arc::clone(&db);
        let writer = std::thread::spawn(move || {
            writer_db.write(|conn| {
                let tx = conn.transaction()?;
                tx.execute("INSERT INTO kv_config VALUES ('in_tx','x','now')", [])?;
                std::thread::sleep(std::time::Duration::from_millis(400));
                tx.commit()?;
                Ok(())
            })
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let t0 = std::time::Instant::now();
        assert_eq!(db.load_kv("seed").unwrap().as_deref(), Some("1"));
        assert!(db.load_kv("in_tx").unwrap().is_none());
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(200),
            "reader blocked behind writer tx: {:?}",
            t0.elapsed()
        );
        writer.join().unwrap().unwrap();
        assert_eq!(db.load_kv("in_tx").unwrap().as_deref(), Some("x"));

        // Readers also keep working while VACUUM INTO backup runs.
        let backup_db = std::sync::Arc::clone(&db);
        let backup_path = backup.clone();
        let backup_thread = std::thread::spawn(move || backup_db.backup_to_file(&backup_path));
        for _ in 0..20 {
            assert_eq!(db.load_kv("seed").unwrap().as_deref(), Some("1"));
        }
        backup_thread.join().unwrap().unwrap();
        let restored = Storage::open(&backup).unwrap();
        assert_eq!(restored.load_kv("seed").unwrap().as_deref(), Some("1"));
        drop(restored);
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&backup);
    }
    #[test]
    fn retention_vacuum_migrates_legacy_db_to_incremental_auto_vacuum() {
        let tmp = temp_db("legacyvac");
        // Legacy DB: a table exists before Storage::open, so the
        // auto_vacuum pragma at open cannot take effect.
        {
            let conn = Connection::open(&tmp).unwrap();
            conn.execute_batch("CREATE TABLE legacy_marker (x INTEGER);")
                .unwrap();
        }
        let db = Storage::open(&tmp).unwrap();
        let before: i64 = db
            .read(|c| Ok(c.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(before, 0);
        let now_ts: i64 = 1_750_000_000;
        let old = ((now_ts - 35 * 86_400) / 300) * 300;
        db.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut ins = tx.prepare_cached(
                    "INSERT INTO telemetry_points VALUES (?1,1000,0,1000,0,75,52.8,0,0,10)",
                )?;
                for i in 0..10 {
                    ins.execute(params![old + i * 2])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
        assert!(rep.vacuumed);
        // Via the writer: pooled readers opened pre-migration may
        // still report the header value they started with.
        let after: i64 = db
            .write(|c| Ok(c.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(after, 2, "one full VACUUM migrates to INCREMENTAL");
        let _ = std::fs::remove_file(&tmp);
    }
}
