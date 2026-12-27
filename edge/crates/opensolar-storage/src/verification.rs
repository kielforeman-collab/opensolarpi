#[allow(unused_imports)]
use super::*;

impl Storage {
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
    pub(super) fn verification_from_row(
        r: &rusqlite::Row,
    ) -> rusqlite::Result<ProfileVerificationRecord> {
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
}
