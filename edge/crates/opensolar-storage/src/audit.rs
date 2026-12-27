#[allow(unused_imports)]
use super::*;

impl Storage {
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
}
