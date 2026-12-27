#[allow(unused_imports)]
use super::*;

/// Called by the daemon after binding & passing startup checks to confirm an OTA boot succeeded.
pub fn confirm_ota_boot_health(data_dir: &Path) -> Result<()> {
    let root = resolve_ota_root(data_dir);
    let meta_path = root.join("ota-state.json");
    if !meta_path.exists() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&meta_path)?;
    let mut meta: PersistedOtaMeta = serde_json::from_str(&raw)?;
    if meta.pending_health_confirm {
        meta.pending_health_confirm = false;
        meta.last_updated_at = Some(Utc::now().to_rfc3339());
        meta.last_event = format!("Health watchdog confirmed boot of {}", meta.active_version);
        save_meta(&root, &meta)?;
    }
    Ok(())
}
/// Enforces the OTA boot watchdog: if an upgrade slot is still `pending_health_confirm` past
/// `watchdog_seconds` without confirmation, automatically rolls back to the verified previous slot.
pub fn enforce_ota_boot_watchdog(
    data_dir: &Path,
    watchdog_seconds: u64,
    public_key_encoded: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<OtaActionResult>> {
    let root = resolve_ota_root(data_dir);
    let meta_path = root.join("ota-state.json");
    if !meta_path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&meta_path)?;
    let meta: PersistedOtaMeta = serde_json::from_str(&raw)?;
    if !meta.pending_health_confirm {
        return Ok(None);
    }
    if meta.last_updated_at.is_none() {
        let rolled = rollback_ota_version(data_dir, public_key_encoded)?;
        return Ok(Some(rolled));
    }
    if let Some(ts_str) = &meta.last_updated_at {
        if let Ok(updated) = DateTime::parse_from_rfc3339(ts_str) {
            let elapsed = (now - updated.with_timezone(&Utc)).num_seconds().max(0) as u64;
            if elapsed >= watchdog_seconds {
                let rolled = rollback_ota_version(data_dir, public_key_encoded)?;
                return Ok(Some(rolled));
            }
        }
    }
    Ok(None)
}
