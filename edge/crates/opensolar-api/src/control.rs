use crate::poller::SharedState;
use chrono::Utc;
use opensolar_alerts::send_alert;
use opensolar_automation::{fetch_pv_forecast, TriggerEvent};
use opensolar_core::{RuleAction, WriteRequest, WriteResult, WriteSource, WriteStatus};
use opensolar_mqtt::{MqttPublishCommand, MqttSetCommand};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use uuid::Uuid;

/// Execute a verified setting write, persist the audit record to SQLite,
/// and publish state/result notifications to MQTT when enabled.
pub async fn execute_audited_write(state: &SharedState, req: WriteRequest) -> WriteResult {
    let cfg = state.config.read().await.clone();
    let Some(dev) = cfg.devices.iter().find(|d| d.id == req.device_id) else {
        let res = WriteResult {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            device_id: req.device_id,
            setting_key: req.setting_key,
            address: 0,
            previous_value: None,
            requested_value: req.value,
            verified_value: None,
            status: WriteStatus::Rejected,
            message: "Unknown device_id".into(),
            source: req.source,
            latency_ms: 0,
        };
        let storage = Arc::clone(&state.storage);
        let res_clone = res.clone();
        let _ = tokio::task::spawn_blocking(move || storage.record_write_audit(&res_clone)).await;
        return res;
    };

    let Some(profile) = state.profiles.get(&dev.profile_id) else {
        let res = WriteResult {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            device_id: req.device_id,
            setting_key: req.setting_key,
            address: 0,
            previous_value: None,
            requested_value: req.value,
            verified_value: None,
            status: WriteStatus::Rejected,
            message: format!("Unknown profile '{}'", dev.profile_id),
            source: req.source,
            latency_ms: 0,
        };
        let storage = Arc::clone(&state.storage);
        let res_clone = res.clone();
        let _ = tokio::task::spawn_blocking(move || storage.record_write_audit(&res_clone)).await;
        return res;
    };

    // Phase 3 #19: a live-scan verification for this exact device lifts
    // the unverified-map gate. The lookup is a blocking SQLite read, so
    // it runs off the async runtime like the audit write below.
    let map_verified_by_scan = {
        let storage = Arc::clone(&state.storage);
        let dev_clone = dev.clone();
        let hash = profile.content_hash().to_owned();
        tokio::task::spawn_blocking(move || storage.device_map_verified(&dev_clone, &hash))
            .await
            .unwrap_or(false)
    };

    let res = state
        .write_pipeline
        .execute_write(&req, &cfg, dev, profile, map_verified_by_scan)
        .await;

    {
        let storage = Arc::clone(&state.storage);
        let res_clone = res.clone();
        if let Ok(Err(e)) =
            tokio::task::spawn_blocking(move || storage.record_write_audit(&res_clone)).await
        {
            tracing::error!("Failed persisting write audit log: {e}");
        }
    }

    if res.status == WriteStatus::Applied {
        let verified_val = res.verified_value.unwrap_or(res.requested_value);
        let enum_label = profile
            .settings
            .iter()
            .find(|s| s.key == res.setting_key)
            .and_then(|s| {
                let raw = (verified_val / s.scale).round() as i64;
                if (0..=u16::MAX as i64).contains(&raw) {
                    s.enum_values.get(&(raw as u16)).cloned()
                } else {
                    None
                }
            });

        // Update cached settings in-place so GET /api/v1/settings reflects the new value immediately
        if let Some(cache) = state.settings_cache.write().await.as_mut() {
            if let Some(entry) = cache
                .iter_mut()
                .find(|s| s.device_id == res.device_id && s.key == res.setting_key)
            {
                entry.current_value = Some(verified_val);
                entry.current_label = enum_label.clone();
                entry.writes_today = entry.writes_today.saturating_add(1);
                entry.cooldown_remaining_s = entry.eeprom_cooldown_s;
            }
        }

        let state_payload = enum_label.unwrap_or_else(|| verified_val.to_string());

        let _ = state.mqtt_pub_tx.try_send(MqttPublishCommand {
            topic: format!("{}/{}/state", res.device_id, res.setting_key),
            payload: state_payload,
            retain: true,
        });
    }

    res
}

/// Spawn opt-in MQTT `/set` command processor.
pub fn spawn_mqtt_set_handler(
    state: Arc<SharedState>,
    mut set_rx: mpsc::Receiver<MqttSetCommand>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(cmd) = set_rx.recv().await {
            let parsed_val = parse_mqtt_setting_payload(&state, &cmd).await;
            let result = match parsed_val {
                Ok(val) => {
                    let req = WriteRequest {
                        device_id: cmd.device_id.clone(),
                        setting_key: cmd.setting_key.clone(),
                        value: val,
                        source: WriteSource::Mqtt,
                        dry_run: false,
                        reason: Some("MQTT /set command".into()),
                    };
                    execute_audited_write(&state, req).await
                }
                Err(msg) => {
                    let r = WriteResult {
                        id: Uuid::new_v4().to_string(),
                        timestamp: Utc::now(),
                        device_id: cmd.device_id.clone(),
                        setting_key: cmd.setting_key.clone(),
                        address: 0,
                        previous_value: None,
                        requested_value: 0.0,
                        verified_value: None,
                        status: WriteStatus::Rejected,
                        message: msg,
                        source: WriteSource::Mqtt,
                        latency_ms: 0,
                    };
                    let storage = Arc::clone(&state.storage);
                    let r_clone = r.clone();
                    let _ =
                        tokio::task::spawn_blocking(move || storage.record_write_audit(&r_clone))
                            .await;
                    r
                }
            };

            if let Ok(json) = serde_json::to_string(&result) {
                let _ = state.mqtt_pub_tx.try_send(MqttPublishCommand {
                    topic: format!("{}/{}/set_result", cmd.device_id, cmd.setting_key),
                    payload: json,
                    retain: false,
                });
            }
        }
    })
}

async fn parse_mqtt_setting_payload(
    state: &SharedState,
    cmd: &MqttSetCommand,
) -> Result<f64, String> {
    let trimmed = cmd.payload.trim();
    // 1. Direct numeric value
    if let Ok(v) = trimmed.parse::<f64>() {
        return Ok(v);
    }
    // 2. JSON object {"value": ...}
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(v) = json.get("value").and_then(|v| v.as_f64()) {
            return Ok(v);
        }
    }
    // 3. Home Assistant `select` enum label lookup
    let cfg = state.config.read().await;
    if let Some(dev) = cfg.devices.iter().find(|d| d.id == cmd.device_id) {
        if let Some(profile) = state.profiles.get(&dev.profile_id) {
            if let Some(setting) = profile.settings.iter().find(|s| s.key == cmd.setting_key) {
                for (&raw, label) in &setting.enum_values {
                    if label.eq_ignore_ascii_case(trimmed) {
                        return Ok(raw as f64 * setting.scale);
                    }
                }
            }
        }
    }
    Err(format!(
        "Cannot parse MQTT /set payload '{}' as number or valid enum option",
        trimmed
    ))
}

/// Spawn 5-second local on-device automation rule engine loop (zero internet required).
pub fn spawn_automation_loop(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            let Some(snap) = state.latest.read().await.clone() else {
                continue;
            };
            // Phase 4 #24: never evaluate rules on stale telemetry — a
            // frozen snapshot must not trigger (or clear) any rule action.
            // Skipping the tick just delays evaluation; dwell timers
            // restart on the next fresh tick, which is the fail-safe
            // direction.
            if snap.is_stale() {
                tracing::debug!(
                    "Automation tick skipped: telemetry stale (last update {:.1}s ago)",
                    snap.age_at(Utc::now()).as_secs_f64()
                );
                continue;
            }
            let cfg = state.config.read().await.clone();
            let rules = state.automation_rules.read().await.clone();
            let forecast = state.forecast.read().await.clone();

            let events = {
                let mut engine = state.automation_engine.write().await;
                engine.evaluate_tick(
                    Utc::now(),
                    &rules,
                    &snap,
                    forecast.as_ref(),
                    &cfg.tariff,
                    cfg.tz_offset_hours,
                    cfg.control.global_dry_run,
                )
            };

            for ev in events {
                match ev {
                    TriggerEvent::Triggered {
                        rule_id,
                        rule_name,
                        dry_run,
                        actions,
                        reason,
                    } => {
                        let mut outcomes = Vec::new();
                        for action in actions {
                            let out =
                                execute_rule_action(&state, &cfg, &rule_name, dry_run, action)
                                    .await;
                            outcomes.push(out);
                        }
                        let summary = format!("{reason} => {}", outcomes.join("; "));
                        let kind = if dry_run { "dry_run" } else { "triggered" };
                        {
                            let storage = Arc::clone(&state.storage);
                            let rid = rule_id.clone();
                            let rname = rule_name.clone();
                            let sum = summary.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                storage.record_automation_audit(&rid, &rname, kind, &sum)
                            })
                            .await;
                        }
                        state
                            .automation_engine
                            .write()
                            .await
                            .record_outcome(&rule_id, summary);
                    }
                    TriggerEvent::Cleared {
                        rule_id,
                        rule_name,
                        dry_run,
                        clear_alerts,
                    } => {
                        if !dry_run {
                            for (severity, title, message) in clear_alerts {
                                dispatch_to_channels(&state, &cfg, &severity, &title, &message)
                                    .await;
                            }
                        }
                        let storage = Arc::clone(&state.storage);
                        let rid = rule_id.clone();
                        let rname = rule_name.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            storage.record_automation_audit(
                                &rid,
                                &rname,
                                "cleared",
                                "Rule condition cleared",
                            )
                        })
                        .await;
                    }
                }
            }
        }
    })
}

async fn execute_rule_action(
    state: &SharedState,
    cfg: &opensolar_core::AppConfig,
    rule_name: &str,
    dry_run: bool,
    action: RuleAction,
) -> String {
    match action {
        RuleAction::SetInverterSetting {
            device_id,
            setting_key,
            value,
        } => {
            let req = WriteRequest {
                device_id: device_id.clone(),
                setting_key: setting_key.clone(),
                value,
                source: WriteSource::Automation,
                dry_run,
                reason: Some(format!("Automation rule '{rule_name}'")),
            };
            let res = execute_audited_write(state, req).await;
            format!(
                "set {device_id}.{setting_key}={value} -> {} ({})",
                res.status.as_str(),
                res.message
            )
        }
        RuleAction::SendAlert {
            severity,
            title,
            message,
            ..
        } => {
            if dry_run {
                format!("would alert [{severity}] {title}")
            } else {
                dispatch_to_channels(state, cfg, &severity, &title, &message).await;
                format!("alerted [{severity}] {title}")
            }
        }
        RuleAction::Webhook {
            url,
            token,
            payload_note,
        } => {
            if !(url.starts_with("https://") || url.starts_with("http://"))
                || url.contains("169.254.169.254")
                || url.contains("metadata.google")
            {
                format!("webhook refused: invalid/metadata URL {url}")
            } else if dry_run {
                format!("would POST webhook {url}")
            } else {
                let mut req = state.http_client.post(&url).json(&serde_json::json!({
                    "source": "opensolarpi_automation",
                    "rule": rule_name,
                    "note": payload_note,
                    "timestamp": Utc::now().to_rfc3339(),
                }));
                if let Some(tok) = token {
                    if !tok.is_empty() {
                        req = req.bearer_auth(tok);
                    }
                }
                match req.send().await {
                    Ok(r) => format!("webhook {url} -> HTTP {}", r.status()),
                    Err(e) => format!("webhook {url} failed: {e}"),
                }
            }
        }
        RuleAction::MqttPublish { topic, payload } => {
            if topic.contains(['+', '#']) || topic.trim().is_empty() || topic.len() > 256 {
                format!("MQTT publish refused: invalid topic {topic}")
            } else if dry_run {
                format!("would MQTT publish {topic}={payload}")
            } else {
                let _ = state.mqtt_pub_tx.try_send(MqttPublishCommand {
                    topic: topic.clone(),
                    payload: payload.clone(),
                    retain: false,
                });
                format!("MQTT published {topic}={payload}")
            }
        }
    }
}

async fn dispatch_to_channels(
    state: &SharedState,
    cfg: &opensolar_core::AppConfig,
    severity: &str,
    title: &str,
    message: &str,
) {
    {
        let storage = Arc::clone(&state.storage);
        let sev = severity.to_string();
        let tit = title.to_string();
        let msg = message.to_string();
        let _ = tokio::task::spawn_blocking(move || storage.record_alert(&sev, &tit, &msg)).await;
    }
    for ch in &cfg.alert_channels {
        if ch.enabled {
            if let Err(e) = send_alert(ch, title, message, severity).await {
                tracing::warn!("Alert channel '{}' failed: {e}", ch.name);
            }
        }
    }
}

/// Spawn periodic per-MPPT PV forecast refresh loop (Open-Meteo / Solcast / clear-sky offline).
pub fn spawn_forecast_loop(state: Arc<SharedState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let (fc_cfg, tz) = {
                let cfg = state.config.read().await;
                (cfg.forecast.clone(), cfg.tz_offset_hours)
            };
            let report = fetch_pv_forecast(&fc_cfg, tz).await;
            *state.forecast.write().await = Some(report);

            let wait_mins = fc_cfg.refresh_interval_min.clamp(10, 360) as u64;
            tokio::time::sleep(Duration::from_secs(wait_mins * 60)).await;
        }
    })
}
