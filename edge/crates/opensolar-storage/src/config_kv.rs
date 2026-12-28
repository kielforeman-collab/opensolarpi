#[allow(unused_imports)]
use super::*;

impl Storage {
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
        let points: Vec<HistoryPoint> = batch.iter().map(HistoryPoint::from_snapshot).collect();
        self.flush_history_points(&points)
    }
    /// Flush pre-projected history points (§3.7#7): the poller's
    /// flush buffer stores only these 10 fields, not full
    /// `SiteSnapshot`s, so an SD stall cannot pin tens of MB.
    pub fn flush_history_points(&self, batch: &[HistoryPoint]) -> Result<usize> {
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
                for p in &batch {
                    stmt.execute(params![
                        p.ts,
                        p.pv_w,
                        p.grid_w,
                        p.load_w,
                        p.battery_w,
                        p.soc_pct,
                        p.battery_v,
                        p.load_l1_w,
                        p.load_l2_w,
                        p.cell_delta_mv,
                    ])?;
                }
            }
            tx.commit()?;
            Ok(batch.len())
        })
    }
}
