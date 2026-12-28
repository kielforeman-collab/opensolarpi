#[allow(unused_imports)]
use super::*;

/// Refresh cached device settings across all enabled devices (locking per Modbus transaction only).
/// Preserves the last good `current_value`/`current_label` per `(device_id, key)` when a transient
/// Modbus read fails so temporary bus glitches never wipe a warm settings cache.
pub async fn refresh_settings_cache(state: &SharedState) -> Vec<DeviceSettingState> {
    let cfg = state.config.load();
    // Phase 3 #19: live-scan verifications, loaded once per refresh so
    // the per-device `writable` flag reflects the scan that verified
    // each device's map (matched by device id + profile + transport).
    let verifications = {
        let storage = Arc::clone(&state.storage);
        tokio::task::spawn_blocking(move || storage.list_profile_verifications())
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
    };
    let prev_map: std::collections::HashMap<(String, String), (Option<f64>, Option<String>)> =
        state
            .settings_cache
            .read()
            .await
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|s| {
                        (
                            (s.device_id.clone(), s.key.clone()),
                            (s.current_value, s.current_label.clone()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

    let mut all_settings: Vec<DeviceSettingState> = Vec::new();
    for dev in &cfg.devices {
        if !dev.enabled {
            continue;
        }
        let Some(profile) = state.profiles.get(&dev.profile_id) else {
            continue;
        };
        if profile.settings.is_empty() {
            continue;
        }
        // Must agree with the write gate (control.rs): a profile
        // YAML edit changes content_hash and voids the scan
        // verification, so `writable` must not stay true here.
        let map_verified_by_scan = verifications.iter().any(|rec| {
            rec.device_id == dev.id
                && rec.matches_device(dev)
                && rec.profile_content_hash == profile.content_hash()
        });
        let mut dev_settings = state
            .write_pipeline
            .read_device_settings(dev, profile, &cfg, map_verified_by_scan)
            .await;
        for entry in &mut dev_settings {
            if entry.current_value.is_none() {
                if let Some((Some(prev_val), prev_lbl)) =
                    prev_map.get(&(entry.device_id.clone(), entry.key.clone()))
                {
                    entry.current_value = Some(*prev_val);
                    entry.current_label = prev_lbl.clone();
                }
            }
        }
        all_settings.append(&mut dev_settings);
    }
    *state.settings_cache.write().await = Some(all_settings.clone());
    all_settings
}
/// Spawn a 30-second background settings refresher so `GET /api/v1/settings` serves cached state immediately.
pub fn spawn_settings_cache_refresher(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // Brief startup delay so initial telemetry poll completes first
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let _ = refresh_settings_cache(&state).await;
        }
    })
}
/// Spawn a daily SQLite telemetry retention job:
/// keeps raw 2-second telemetry for 30 days, downsamples older rows into 5-minute buckets,
/// deletes raw rows older than 30 days, and reclaims freelist pages
/// incrementally every 7 days (Phase 1.1: watermark retention).
pub fn spawn_telemetry_retention_loop(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        const RAW_KEEP_DAYS: i64 = 30;
        let mut run_count: u64 = 0;
        // Wait 5 minutes after boot before first pass, then run every 24h
        tokio::time::sleep(Duration::from_secs(300)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(86_400));
        loop {
            interval.tick().await;
            run_count = run_count.saturating_add(1);
            let run_vacuum = run_count == 1 || run_count.is_multiple_of(7);
            let storage = Arc::clone(&state.storage);
            let now_ts = Utc::now().timestamp();
            match tokio::task::spawn_blocking(move || {
                storage.run_telemetry_retention(now_ts, RAW_KEEP_DAYS, run_vacuum)
            })
            .await
            {
                Ok(Ok(rep)) if rep.raw_deleted > 0 => {
                    tracing::info!(
                        "Telemetry retention complete: deleted {} raw rows, inserted {} 5-min buckets (vacuumed={})",
                        rep.raw_deleted,
                        rep.downsampled_inserted,
                        rep.vacuumed
                    );
                }
                Ok(Err(e)) => tracing::error!("Telemetry retention failed: {e}"),
                Err(e) => tracing::error!("Telemetry retention task join failed: {e}"),
                _ => {}
            }
        }
    })
}
