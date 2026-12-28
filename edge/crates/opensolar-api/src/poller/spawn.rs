#[allow(unused_imports)]
use super::*;

/// Spawn the core 1-2s polling, hybrid battery fusion, energy integration,
/// with SD-safe batched storage flushing decoupled onto its own task.
pub fn spawn_poller(
    state: Arc<SharedState>,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let now = Utc::now();
        let initial_tz = state.config.load().tz_offset_hours;
        let mut integrator = EnergyIntegrator::new(now, initial_tz);

        // Restore today's kWh totals from SQLite via spawn_blocking if restarting mid-day
        let storage_init = Arc::clone(&state.storage);
        if let Ok(Ok(days)) =
            tokio::task::spawn_blocking(move || storage_init.query_daily_totals(1)).await
        {
            if let Some(last_day) = days.into_iter().last() {
                integrator.restore_today(last_day);
            }
        }

        let (flush_tx, flush_handle) = spawn_snapshot_flusher(Arc::clone(&state.storage));
        let mut flush_buffer = FlushBuffer::new(Instant::now());
        let mut pending_completed_day: Option<DailyEnergyTotals> = None;

        loop {
            if *shutdown.borrow() {
                break;
            }
            let cfg = state.config.load();
            // Phase 1.2: timezone changes apply without a restart.
            integrator.set_tz_offset_hours(cfg.tz_offset_hours);
            let poll_interval = Duration::from_millis(cfg.poll_interval_ms.clamp(500, 30_000));
            let flush_interval = Duration::from_secs(cfg.storage_flush_interval_s.clamp(5, 300));
            let tick_start = Instant::now();

            let arb = state.write_pipeline.arbitrator();
            let (inverters, bms_packs, smart_meter_grid_w) =
                poll_devices_concurrent_by_bus(&cfg.devices, &state.profiles, arb).await;

            let ts = Utc::now();
            let battery_bank =
                fuse_battery_bank(&inverters, bms_packs, cfg.offgrid.battery_bank_capacity_kwh);

            let pv_w: f64 = inverters.iter().map(|i| i.pv_total_power_w).sum();
            let inv_grid_w: f64 = inverters.iter().map(|i| i.grid_power_w).sum();
            let grid_w = smart_meter_grid_w.unwrap_or(inv_grid_w);
            let load_w: f64 = inverters.iter().map(|i| i.load_power_w).sum();
            let gen_w: f64 = inverters.iter().map(|i| i.gen_power_w).sum();
            let smart_load_w: f64 = inverters.iter().map(|i| i.smart_load_power_w).sum();
            let batt_w = battery_bank.power_w;

            if let Some(completed_day) =
                integrator.update(ts, pv_w, grid_w, load_w, batt_w, gen_w, &cfg.tariff)
            {
                pending_completed_day = Some(completed_day);
            }
            if let Some(day) = pending_completed_day.take() {
                // Queue full (SD stall): retry next tick, never block polling.
                if let Err(mpsc::error::TrySendError::Full(FlushJob::CompletedDay(day))) =
                    flush_tx.try_send(FlushJob::CompletedDay(day))
                {
                    pending_completed_day = Some(day);
                }
            }
            let today = integrator.totals();

            let (tou_tier, tou_import_rate, _) =
                active_tou_rate(ts, cfg.tz_offset_hours, &cfg.tariff);

            let totals = TotalsMetrics {
                pv_power_w: pv_w,
                grid_power_w: grid_w,
                load_power_w: load_w,
                battery_power_w: batt_w,
                battery_soc_pct: battery_bank.soc_pct,
                battery_voltage_v: battery_bank.voltage_v,
                battery_current_a: battery_bank.current_a,
                battery_temp_c: battery_bank.max_temp_c,
                generator_power_w: gen_w,
                smart_load_power_w: smart_load_w,
                pv_energy_today_kwh: today.pv_kwh,
                grid_import_today_kwh: today.grid_import_kwh,
                grid_export_today_kwh: today.grid_export_kwh,
                load_energy_today_kwh: today.load_kwh,
                battery_charge_today_kwh: today.battery_charge_kwh,
                battery_discharge_today_kwh: today.battery_discharge_kwh,
                generator_energy_today_kwh: today.generator_kwh,
                estimated_savings_today_usd: today.estimated_savings_usd,
            };

            let data_dir = state.data_dir.clone();
            let mqtt_ok = state.mqtt_connected.load(Ordering::Relaxed);
            let remote_cfg = cfg.remote.clone();
            let system = tokio::task::spawn_blocking(move || {
                read_system_metrics(&data_dir, mqtt_ok, &remote_cfg)
            })
            .await
            .unwrap_or_default();

            let snap = SiteSnapshot {
                site_id: cfg.site_id.clone(),
                site_name: cfg.site_name.clone(),
                timestamp: ts,
                stale: false,
                age_seconds: 0.0,
                totals,
                inverters,
                battery_bank,
                system,
                active_tou_tier: Some(tou_tier),
                active_tou_rate_usd: Some(tou_import_rate),
            };

            // Publish once, share everywhere (audit 2.3): one Arc
            // snapshot for latest/MQTT, one pre-serialized Arc<str>
            // WS frame for every "*" subscriber, and a compact
            // HistoryPoint (not a full snapshot clone) in the ring.
            let snap = Arc::new(snap);
            *state.latest.write().await = Some(Arc::clone(&snap));
            // One projection serves both the ring and the flush
            // buffer (§3.7#7: no full-snapshot clone for flushing).
            let point = HistoryPoint::from_snapshot(&snap);
            {
                let mut ring = state.live_ring.write().await;
                ring.push_back(point.clone());
                while ring.len() > 1800 {
                    ring.pop_front();
                }
            }
            if let Some(frame) = crate::handlers::ws::format_ws_snapshot(&snap, "*") {
                let frame = axum::extract::ws::Utf8Bytes::from(frame);
                *state.latest_ws.write().await = Some((snap.timestamp.timestamp(), frame.clone()));
                let _ = state.ws_tx.send(frame);
            }
            let _ = state.tx.send(Arc::clone(&snap));

            // Cabin beacon announce (Phase 4 #31): keep the GPIO pattern
            // alive — critical steady on, warning blinking, normal /
            // silenced off. The tick only writes the pin when the target
            // level changed, so a steady state costs no GPIO traffic.
            // A host with no GPIO hardware records the failed drive in
            // the alert log instead of pretending the beacon sounded.
            {
                // Phase 1.2: plan under the lock, drive GPIO on the
                // blocking pool, record the outcome after — the
                // poller worker never blocks on gpioset/sysfs.
                let beacon_cfg = cfg.offgrid.local_alerts.clone();
                let target = {
                    let mut alerts = state.offgrid_local_alerts.write().await;
                    alerts.beacon_tick_target(&beacon_cfg, Instant::now())
                };
                if let Some((pin, level)) = target {
                    let ok =
                        opensolar_offgrid::dispatch_gpio_pin_async(pin.to_string(), level).await;
                    let mut alerts = state.offgrid_local_alerts.write().await;
                    alerts.note_beacon_drive(level, ok);
                }
            }

            // SD-safe batched persistence, decoupled: hand the batch
            // to the flusher task without awaiting it (Phase 1.1).
            if let Some(batch) = flush_buffer.push(point, Instant::now(), flush_interval) {
                let job = FlushJob::Snapshots {
                    batch,
                    today: integrator.totals().clone(),
                };
                if let Err(e) = flush_tx.try_send(job) {
                    match e {
                        mpsc::error::TrySendError::Full(FlushJob::Snapshots { batch, .. }) => {
                            flush_buffer.requeue(batch, Instant::now(), flush_interval);
                        }
                        mpsc::error::TrySendError::Closed(_) => {
                            tracing::error!("Telemetry flusher task is gone; batch dropped");
                        }
                        _ => {}
                    }
                }
            }

            let elapsed = tick_start.elapsed();
            if elapsed < poll_interval {
                // Wake immediately on shutdown instead of sleeping
                // out the poll interval.
                tokio::select! {
                    _ = tokio::time::sleep(poll_interval - elapsed) => {}
                    _ = shutdown.changed() => {}
                }
            }
        }

        // Phase 1.2 graceful shutdown (audit 2.1): drain the flusher
        // queue, then flush whatever is still buffered (pending
        // snapshots, completed day, today's totals) and WAIT for it
        // — SIGTERM must not lose the last flush interval.
        tracing::info!("Poller shutting down: flushing telemetry");
        drop(flush_tx);
        let _ = tokio::time::timeout(Duration::from_secs(10), flush_handle).await;
        let pending = flush_buffer.take_pending();
        if !pending.is_empty() {
            if let Err(e) = state.storage.flush_history_points_async(pending).await {
                tracing::error!("Final telemetry flush failed: {e}");
            }
        }
        if let Some(day) = pending_completed_day.take() {
            if let Err(e) = state.storage.upsert_daily_totals_async(day).await {
                tracing::error!("Final completed-day totals flush failed: {e}");
            }
        }
        if let Err(e) = state
            .storage
            .upsert_daily_totals_async(integrator.totals().clone())
            .await
        {
            tracing::error!("Final daily totals flush failed: {e}");
        }
        tracing::info!("Poller shutdown flush complete");
    })
}
