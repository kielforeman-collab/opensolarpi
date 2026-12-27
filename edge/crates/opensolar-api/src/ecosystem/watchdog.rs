#[allow(unused_imports)]
use super::*;

/// Evaluate the OTA boot watchdog once: if an upgrade slot is still `pending_health_confirm`
/// past `appliance.ota_watchdog_seconds`, roll back `versions/current` to the verified previous slot.
pub fn run_ota_boot_watchdog_check(
    data_dir: &std::path::Path,
    appliance: &ApplianceConfig,
    now: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<Option<opensolar_sys::OtaActionResult>> {
    opensolar_sys::enforce_ota_boot_watchdog(
        data_dir,
        appliance.ota_watchdog_seconds.max(15),
        appliance.ota_mldsa87_public_key_hex.as_deref(),
        now,
    )
}
/// Spawn a periodic 15-second OTA boot watchdog loop so any staged/booted slot that fails to
/// confirm healthy within `ota_watchdog_seconds` is automatically rolled back to the verified previous slot.
pub fn spawn_ota_boot_watchdog(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            interval.tick().await;
            let appliance = state.config.load().appliance.clone();
            let data_dir = state.data_dir.clone();
            let now = chrono::Utc::now();
            match tokio::task::spawn_blocking(move || {
                run_ota_boot_watchdog_check(&data_dir, &appliance, now)
            })
            .await
            {
                Ok(Ok(Some(res))) => {
                    tracing::error!(
                        "OTA boot watchdog rolled back unconfirmed slot to {}: {}",
                        res.active_version,
                        res.message
                    );
                    let _ = state
                        .storage
                        .record_alert_async("critical", "OTA Boot Watchdog Rollback", &res.message)
                        .await;
                }
                Ok(Err(e)) => {
                    tracing::warn!("OTA boot watchdog check error: {e}");
                }
                Err(e) => {
                    tracing::error!("OTA boot watchdog task join error: {e}");
                }
                Ok(Ok(None)) => {}
            }
        }
    })
}
