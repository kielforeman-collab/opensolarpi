#[allow(unused_imports)]
use super::*;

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
    pub async fn flush_history_points_async(&self, batch: Vec<HistoryPoint>) -> Result<usize> {
        self.blocking(move |s| s.flush_history_points(&batch)).await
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
