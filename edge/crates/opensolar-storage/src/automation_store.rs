#[allow(unused_imports)]
use super::*;

impl Storage {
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
