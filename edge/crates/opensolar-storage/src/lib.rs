use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use opensolar_core::{AppConfig, DailyEnergyTotals, SiteSnapshot};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEventRecord {
    pub id: i64,
    pub timestamp: String,
    pub severity: String,
    pub title: String,
    pub message: String,
    pub resolved: bool,
}

/// SD-card-friendly SQLite WAL store.
/// Live 1-2s snapshots buffer in RAM and flush in transactions every 60s.
pub struct Storage {
    conn: Mutex<Connection>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("Failed opening SQLite database at {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -4000;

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
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn load_config(&self) -> Result<Option<AppConfig>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT value FROM kv_config WHERE key = 'app_config'")?;
        let mut rows = stmt.query([])?;
        if let Some(row) = rows.next()? {
            let json: String = row.get(0)?;
            let cfg: AppConfig = serde_json::from_str(&json)?;
            return Ok(Some(cfg));
        }
        Ok(None)
    }

    pub fn save_config(&self, cfg: &AppConfig) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let json = serde_json::to_string(cfg)?;
        conn.execute(
            "INSERT INTO kv_config (key, value, updated_at) VALUES ('app_config', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![json, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    /// Flush a batch of RAM-buffered snapshots in a single SQLite transaction (SD-card safe).
    pub fn flush_snapshots(&self, batch: &[SiteSnapshot]) -> Result<usize> {
        if batch.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO telemetry_points
                 (ts, pv_w, grid_w, load_w, battery_w, soc_pct, battery_v, load_l1_w, load_l2_w, cell_delta_mv)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for snap in batch {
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
    }

    /// Query time-series history with optional bucket downsampling (`step_s`).
    pub fn query_history(
        &self,
        from_ts: i64,
        to_ts: i64,
        step_s: i64,
    ) -> Result<Vec<HistoryPoint>> {
        let conn = self.conn.lock().unwrap();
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

        let mut stmt = conn.prepare(sql)?;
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

    pub fn upsert_daily_totals(&self, d: &DailyEnergyTotals) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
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
            params![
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
            ],
        )?;
        Ok(())
    }

    pub fn query_daily_totals(&self, limit: usize) -> Result<Vec<DailyEnergyTotals>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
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
    }

    pub fn record_alert(&self, severity: &str, title: &str, message: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO alert_events (timestamp, severity, title, message, resolved) VALUES (?1,?2,?3,?4,0)",
            params![Utc::now().to_rfc3339(), severity, title, message],
        )?;
        Ok(())
    }

    pub fn recent_alerts(&self, limit: usize) -> Result<Vec<AlertEventRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_core::{BatteryBankMetrics, SystemMetrics, TotalsMetrics};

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

        let _ = std::fs::remove_file(&tmp);
    }
}
