#[allow(unused_imports)]
use super::*;

/// 5-second background off-grid supervisor loop:
/// Evaluates AND actuates Generator AGS (Shelly / Pi GPIO / dedicated Inverter dry-contact),
/// Virtual CAN-BMS (`can0` TX + battery warming-pad relay), hardware watchdog & LVD WAL checkpoint,
/// and cistern-gated load shedding / opportunity dump loads on state edge transitions.
///
/// Safety invariant: `last_*` desired states are ONLY updated when actuation succeeds;
/// failures remain un-acknowledged so the supervisor retries on the next tick and alerts once at N failures.
pub fn spawn_offgrid_supervisor(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick_count: u64 = 0;
        let mut last_ags_relay: Option<bool> = None;
        let mut unsupported_dry_contact_latched: Option<String> = None;
        let mut last_heater_state: Option<bool> = None;
        let mut heater_failures: u32 = 0;
        let mut last_tier_shed: HashMap<String, bool> = HashMap::new();
        let mut tier_failures: HashMap<String, u32> = HashMap::new();
        let mut last_dump_active: HashMap<String, bool> = HashMap::new();
        let mut dump_failures: HashMap<String, u32> = HashMap::new();

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            tick_count += 1;

            let cfg = state.config.load();
            let snap = state.latest.read().await.clone();
            let now = Utc::now();

            // Poll homestead sensors first so live fuel level feeds AGS interlocks honestly
            let homestead =
                poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
            let (fuel_pct, gen_temp_c, interlock_warnings) =
                resolve_ags_interlock_inputs(&cfg, &homestead);

            // Phase 4 #24: the AGS evaluation below takes the raw snapshot
            // and applies the staleness fail-safe itself (a stale input
            // never satisfies a start condition), so it keeps the age for
            // its reason string. The CAN-BMS heater and load-shedding
            // evaluations instead get a staleness-filtered snapshot: with
            // None they fall back to documented-safe defaults (22 °C min
            // cell temp → heater off; 75% SOC / 0 W load → no shed),
            // instead of actuating on frozen readings.
            let snap_for_control = snap.as_deref().filter(|s| !s.is_stale_at(now));

            // 1. Generator Auto-Start (AGS) evaluation (with hard safety interlocks) & actuation
            let (ags_status, stats_snapshot) = {
                let mut ags = state.offgrid_ags.write().await;
                ags.set_interlock_warnings(interlock_warnings);
                let st = ags.evaluate_with_interlocks(
                    &cfg.offgrid.ags,
                    snap.as_deref(),
                    cfg.tz_offset_hours,
                    now,
                    fuel_pct,
                    gen_temp_c,
                );
                (st, ags.stats.clone())
            };

            run_ags_actuation_tick(
                &state,
                &cfg,
                &ags_status,
                now,
                &mut last_ags_relay,
                &mut unsupported_dry_contact_latched,
            )
            .await;

            // 2. Virtual CAN-BMS evaluation + live SocketCAN TX + battery heater pad relay
            let can_status = {
                let mut can_bms = state.offgrid_can_bms.write().await;
                can_bms.evaluate(&cfg.offgrid.can_bms, snap_for_control)
            };

            if let Some(heater_ep) = cfg
                .offgrid
                .can_bms
                .heater_relay_endpoint
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                if (!can_status.heater_pad_active || automation_actuation_allowed(&cfg))
                    && last_heater_state != Some(can_status.heater_pad_active)
                {
                    let ok = dispatch_shelly_relay(heater_ep, can_status.heater_pad_active).await;
                    if ok {
                        tracing::info!(
                            "Battery warming pad {} -> on={}",
                            heater_ep,
                            can_status.heater_pad_active
                        );
                        last_heater_state = Some(can_status.heater_pad_active);
                        heater_failures = 0;
                    } else {
                        heater_failures = heater_failures.saturating_add(1);
                        tracing::error!(
                            "Battery warming pad {} actuation FAILED (attempt #{heater_failures})",
                            heater_ep
                        );
                        if heater_failures == ACTUATION_ALERT_FAILURE_THRESHOLD {
                            let storage = Arc::clone(&state.storage);
                            let msg = format!(
                                "Failed actuating battery warming pad at {heater_ep} {heater_failures} times"
                            );
                            let _ = tokio::task::spawn_blocking(move || {
                                storage.record_alert(
                                    "critical",
                                    "Battery Heater Relay Failure",
                                    &msg,
                                )
                            })
                            .await;
                        }
                    }
                }
            }

            {
                let hw_lock = Arc::clone(&state.offgrid_hw_guard);
                let hw_cfg = cfg.offgrid.hardware_guard.clone();
                let can_iface = cfg.offgrid.can_bms.interface.clone();
                let frames = if cfg.offgrid.can_bms.enabled
                    && cfg.offgrid.hardware_guard.socketcan_tx_enabled
                    && automation_actuation_allowed(&cfg)
                    && snap_for_control.is_some()
                {
                    can_status.frames.clone()
                } else {
                    Vec::new()
                };
                // Phase 4 #24: the LVD safe-shutdown dwell guard reads bus
                // voltage from this snapshot — a frozen low voltage must
                // not arm a shutdown countdown, so it gets the filtered
                // snapshot too (None → healthy 52.8 V default → no trip).
                let snap_clone = snap.clone().filter(|s| !s.is_stale_at(now));
                let storage = Arc::clone(&state.storage);
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(mut hw) = hw_lock.lock() {
                        let _ = hw.tick(
                            &hw_cfg,
                            &can_iface,
                            &frames,
                            snap_clone.as_deref(),
                            Some(&storage),
                            now,
                        );
                    }
                })
                .await;
            }

            // 3. Homestead cistern gate + Load Shedding & Opportunity Dump Load actuation
            let load_status = {
                let mut loads = state.offgrid_loads.write().await;
                loads.evaluate_with_cistern(
                    &cfg.offgrid.load_shedding,
                    snap_for_control,
                    now,
                    Some(homestead.well_pump_allowed_by_cistern),
                )
            };

            if cfg.offgrid.load_shedding.enabled && snap_for_control.is_some() {
                for tier in &load_status.tiers {
                    if (tier.shed || automation_actuation_allowed(&cfg))
                        && last_tier_shed.get(&tier.id).copied() != Some(tier.shed)
                    {
                        let energized = !tier.shed;
                        let ok = if tier.relay_kind == "inverter_smart_load" {
                            let req = WriteRequest {
                                device_id: tier.endpoint.clone(),
                                setting_key: "smart_load_enable".into(),
                                value: if energized { 1.0 } else { 0.0 },
                                source: WriteSource::Automation,
                                dry_run: false,
                                reason: Some(format!(
                                    "LoadShed tier `{}`: {}",
                                    tier.id, tier.reason
                                )),
                            };
                            let res = execute_audited_write(&state, req).await;
                            matches!(
                                res.status,
                                opensolar_core::WriteStatus::Applied
                                    | opensolar_core::WriteStatus::Unchanged
                            )
                        } else {
                            actuate_circuit_relay(&tier.relay_kind, &tier.endpoint, energized).await
                        };
                        if ok {
                            tracing::info!(
                                "LoadShed tier {} ({} {}) -> powered={energized}",
                                tier.id,
                                tier.relay_kind,
                                tier.endpoint
                            );
                            last_tier_shed.insert(tier.id.clone(), tier.shed);
                            tier_failures.remove(&tier.id);
                        } else {
                            let cnt = tier_failures.entry(tier.id.clone()).or_insert(0);
                            *cnt = cnt.saturating_add(1);
                            tracing::error!(
                                "LoadShed tier {} ({} {}) actuation FAILED (attempt #{cnt}, will retry)",
                                tier.id,
                                tier.relay_kind,
                                tier.endpoint
                            );
                            if *cnt == ACTUATION_ALERT_FAILURE_THRESHOLD {
                                let storage = Arc::clone(&state.storage);
                                let msg =
                                    format!("Tier `{}` failed actuation {cnt} times", tier.id);
                                let _ = tokio::task::spawn_blocking(move || {
                                    storage.record_alert(
                                        "warning",
                                        "Load Shedding Relay Failure",
                                        &msg,
                                    )
                                })
                                .await;
                            }
                        }
                    }
                }
                for dl in &load_status.dump_loads {
                    if (!dl.active || automation_actuation_allowed(&cfg))
                        && last_dump_active.get(&dl.id).copied() != Some(dl.active)
                    {
                        let ok =
                            actuate_circuit_relay(&dl.relay_kind, &dl.endpoint, dl.active).await;
                        if ok {
                            tracing::info!(
                                "DumpLoad {} ({} {}) -> active={}",
                                dl.id,
                                dl.relay_kind,
                                dl.endpoint,
                                dl.active
                            );
                            last_dump_active.insert(dl.id.clone(), dl.active);
                            dump_failures.remove(&dl.id);
                        } else {
                            let cnt = dump_failures.entry(dl.id.clone()).or_insert(0);
                            *cnt = cnt.saturating_add(1);
                            tracing::error!(
                                "DumpLoad {} ({} {}) actuation FAILED (attempt #{cnt}, will retry)",
                                dl.id,
                                dl.relay_kind,
                                dl.endpoint
                            );
                            if *cnt == ACTUATION_ALERT_FAILURE_THRESHOLD {
                                let storage = Arc::clone(&state.storage);
                                let msg =
                                    format!("Dump load `{}` failed actuation {cnt} times", dl.id);
                                let _ = tokio::task::spawn_blocking(move || {
                                    storage.record_alert("warning", "Dump Load Relay Failure", &msg)
                                })
                                .await;
                            }
                        }
                    }
                }
            }

            // Persist AGS runtime/fuel/oil counters every 60s (12 ticks)
            if tick_count.is_multiple_of(12) {
                let storage = Arc::clone(&state.storage);
                let _ =
                    tokio::task::spawn_blocking(move || save_ags_stats(&storage, &stats_snapshot))
                        .await;
            }
        }
    })
}
