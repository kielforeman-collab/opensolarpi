#[allow(unused_imports)]
use super::*;

pub(super) struct StorageInner {
    pub(super) writer: WriterActor,
    pub(super) readers: ReadPool,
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
}
