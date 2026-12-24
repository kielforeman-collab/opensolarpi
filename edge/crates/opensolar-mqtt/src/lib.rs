use anyhow::Result;
use opensolar_core::{MqttConfig, SettingBinding, SiteSnapshot};
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// Incoming opt-in MQTT setting write command from `{prefix}/{device_id}/{setting_key}/set`.
#[derive(Debug, Clone)]
pub struct MqttSetCommand {
    pub device_id: String,
    pub setting_key: String,
    pub payload: String,
}

/// Outbound ad-hoc MQTT publish request (used by automation actions and `/set_result` replies).
#[derive(Debug, Clone)]
pub struct MqttPublishCommand {
    pub topic: String,
    pub payload: String,
    pub retain: bool,
}

/// Writable setting descriptor for Home Assistant MQTT Auto-Discovery (`number` / `select`).
#[derive(Debug, Clone)]
pub struct MqttSettingMeta {
    pub device_id: String,
    pub device_name: String,
    pub setting: SettingBinding,
}

/// Spawn background MQTT publisher with Home Assistant MQTT Auto-Discovery
/// and Phase 2 opt-in `{prefix}/{device_id}/{setting_key}/set` subscriber.
#[allow(clippy::too_many_arguments)]
pub fn spawn_mqtt_publisher(
    cfg: MqttConfig,
    site_id: String,
    site_name: String,
    mut rx: broadcast::Receiver<SiteSnapshot>,
    connected_flag: Arc<AtomicBool>,
    set_tx: Option<mpsc::Sender<MqttSetCommand>>,
    mut pub_rx: Option<mpsc::Receiver<MqttPublishCommand>>,
    writable_settings: Vec<MqttSettingMeta>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if !cfg.enabled {
            connected_flag.store(false, Ordering::Relaxed);
            return;
        }

        let loopback = matches!(cfg.host.as_str(), "127.0.0.1" | "::1" | "localhost");
        if !cfg.use_tls
            && !loopback
            && (cfg.username.is_some() || cfg.password.is_some() || cfg.allow_setting_writes)
        {
            tracing::error!("Refusing MQTT credentials/write topics over plaintext to non-loopback broker; enable use_tls");
            connected_flag.store(false, Ordering::Relaxed);
            return;
        }
        if cfg.topic_prefix.contains(['+', '#']) || cfg.topic_prefix.trim().is_empty() {
            tracing::error!("Invalid MQTT topic prefix");
            return;
        }
        let client_id = format!("opensolarpi-{site_id}");
        let mut opts = MqttOptions::new(client_id, &cfg.host, cfg.port);
        opts.set_keep_alive(Duration::from_secs(20));
        if cfg.use_tls {
            opts.set_transport(rumqttc::Transport::tls_with_default_config());
        }
        if let (Some(u), Some(p)) = (&cfg.username, &cfg.password) {
            opts.set_credentials(u, p);
        }
        let status_topic = format!("{}/status", cfg.topic_prefix);
        opts.set_last_will(LastWill::new(
            &status_topic,
            "offline",
            QoS::AtLeastOnce,
            true,
        ));

        let (client, mut eventloop) = AsyncClient::new(opts, 128);

        let flag_ev = Arc::clone(&connected_flag);
        let client_ev = client.clone();
        let prefix_ev = cfg.topic_prefix.clone();
        let ha_discovery = cfg.ha_discovery;
        let allow_writes = cfg.allow_setting_writes;
        let sid_ev = site_id.clone();
        let sname_ev = site_name.clone();

        tokio::spawn(async move {
            loop {
                match eventloop.poll().await {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        flag_ev.store(true, Ordering::Relaxed);
                        tracing::info!("Connected to MQTT broker");
                        let _ = client_ev
                            .publish(
                                format!("{prefix_ev}/status"),
                                QoS::AtLeastOnce,
                                true,
                                "online",
                            )
                            .await;
                        if allow_writes {
                            let set_filter = format!("{prefix_ev}/+/+/set");
                            if let Err(e) = client_ev.subscribe(&set_filter, QoS::AtLeastOnce).await
                            {
                                tracing::warn!("Failed subscribing to {set_filter}: {e}");
                            } else {
                                tracing::info!(
                                    "Subscribed to opt-in MQTT control topic {set_filter}"
                                );
                            }
                        }
                        if ha_discovery {
                            let _ = publish_ha_discovery(
                                &client_ev,
                                &prefix_ev,
                                &sid_ev,
                                &sname_ev,
                                allow_writes,
                                &writable_settings,
                            )
                            .await;
                        }
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => {
                        if allow_writes {
                            if let Some(cmd) = parse_set_topic(&prefix_ev, &p.topic, &p.payload) {
                                if let Some(tx) = &set_tx {
                                    let _ = tx.try_send(cmd);
                                }
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        flag_ev.store(false, Ordering::Relaxed);
                        tracing::warn!("MQTT connection error: {e} (retrying in 5s)");
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        });

        // Outbound ad-hoc publish task (automation actions + /set_result acknowledgements)
        if let Some(mut outbound) = pub_rx.take() {
            let client_pub = client.clone();
            let flag_pub = Arc::clone(&connected_flag);
            let prefix_pub = cfg.topic_prefix.clone();
            tokio::spawn(async move {
                while let Some(msg) = outbound.recv().await {
                    if !flag_pub.load(Ordering::Relaxed) {
                        continue;
                    }
                    let topic = if msg.topic.starts_with(&prefix_pub) {
                        msg.topic
                    } else {
                        format!("{prefix_pub}/{}", msg.topic.trim_start_matches('/'))
                    };
                    let _ = client_pub
                        .publish(topic, QoS::AtLeastOnce, msg.retain, msg.payload)
                        .await;
                }
            });
        }

        while let Ok(snap) = rx.recv().await {
            if !connected_flag.load(Ordering::Relaxed) {
                continue;
            }
            for (topic, val) in snap.to_topic_map() {
                let full_topic = format!("{}/{topic}", cfg.topic_prefix);
                let payload = match val {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                };
                if let Err(e) = client
                    .publish(full_topic, QoS::AtMostOnce, false, payload)
                    .await
                {
                    tracing::debug!("MQTT publish failed: {e}");
                }
            }
        }
    })
}

/// Parse `{prefix}/{device_id}/{setting_key}/set` into a structured `MqttSetCommand`.
pub fn parse_set_topic(prefix: &str, topic: &str, payload: &[u8]) -> Option<MqttSetCommand> {
    let trimmed = topic.strip_prefix(prefix)?.strip_prefix('/')?;
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 3 || parts[2] != "set" {
        return None;
    }
    let text = std::str::from_utf8(payload).ok()?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some(MqttSetCommand {
        device_id: parts[0].to_string(),
        setting_key: parts[1].to_string(),
        payload: text,
    })
}

async fn publish_ha_discovery(
    client: &AsyncClient,
    prefix: &str,
    site_id: &str,
    site_name: &str,
    allow_writes: bool,
    writable_settings: &[MqttSettingMeta],
) -> Result<()> {
    let device = json!({
        "identifiers": [format!("opensolarpi_{site_id}")],
        "name": format!("OpenSolarPi ({site_name})"),
        "manufacturer": "OpenSolarPi",
        "model": "Raspberry Pi Solar Monitor",
        "sw_version": env!("CARGO_PKG_VERSION"),
    });

    let sensors = [
        (
            "pv_power",
            "PV Power",
            "total/pv_power",
            "W",
            "power",
            "measurement",
        ),
        (
            "grid_power",
            "Grid Power",
            "total/grid_power",
            "W",
            "power",
            "measurement",
        ),
        (
            "load_power",
            "Load Power",
            "total/load_power",
            "W",
            "power",
            "measurement",
        ),
        (
            "battery_power",
            "Battery Power",
            "total/battery_power",
            "W",
            "power",
            "measurement",
        ),
        (
            "battery_soc",
            "Battery SOC",
            "total/battery_state_of_charge",
            "%",
            "battery",
            "measurement",
        ),
        (
            "battery_voltage",
            "Battery Voltage",
            "total/battery_voltage",
            "V",
            "voltage",
            "measurement",
        ),
        (
            "battery_current",
            "Battery Current",
            "total/battery_current",
            "A",
            "current",
            "measurement",
        ),
        (
            "pv_energy_today",
            "PV Energy Today",
            "total/pv_energy_today",
            "kWh",
            "energy",
            "total_increasing",
        ),
        (
            "grid_import_today",
            "Grid Import Today",
            "total/grid_import_today",
            "kWh",
            "energy",
            "total_increasing",
        ),
        (
            "grid_export_today",
            "Grid Export Today",
            "total/grid_export_today",
            "kWh",
            "energy",
            "total_increasing",
        ),
        (
            "load_energy_today",
            "Load Energy Today",
            "total/load_energy_today",
            "kWh",
            "energy",
            "total_increasing",
        ),
    ];

    for (key, name, state_sub, unit, dev_class, state_class) in sensors {
        let uid = format!("opensolarpi_{site_id}_{key}");
        let disc_topic = format!("homeassistant/sensor/{uid}/config");
        let payload = json!({
            "name": name,
            "unique_id": uid,
            "state_topic": format!("{prefix}/{state_sub}"),
            "availability_topic": format!("{prefix}/status"),
            "unit_of_measurement": unit,
            "device_class": dev_class,
            "state_class": state_class,
            "device": device,
        });
        client
            .publish(disc_topic, QoS::AtLeastOnce, true, payload.to_string())
            .await?;
    }

    if allow_writes {
        for meta in writable_settings {
            let s = &meta.setting;
            let uid = format!("opensolarpi_{site_id}_{}_{}", meta.device_id, s.key);
            let cmd_topic = format!("{prefix}/{}/{}/set", meta.device_id, s.key);
            let state_topic = format!("{prefix}/{}/{}/state", meta.device_id, s.key);

            if !s.enum_values.is_empty() {
                let mut opts: Vec<(&u16, &String)> = s.enum_values.iter().collect();
                opts.sort_by_key(|(k, _)| *k);
                let options: Vec<String> = opts.into_iter().map(|(_, v)| v.clone()).collect();
                let disc_topic = format!("homeassistant/select/{uid}/config");
                let payload = json!({
                    "name": format!("{} {}", meta.device_name, s.label),
                    "unique_id": uid,
                    "command_topic": cmd_topic,
                    "state_topic": state_topic,
                    "availability_topic": format!("{prefix}/status"),
                    "options": options,
                    "device": device,
                });
                let _ = client
                    .publish(disc_topic, QoS::AtLeastOnce, true, payload.to_string())
                    .await;
            } else {
                let disc_topic = format!("homeassistant/number/{uid}/config");
                let mut payload = json!({
                    "name": format!("{} {}", meta.device_name, s.label),
                    "unique_id": uid,
                    "command_topic": cmd_topic,
                    "state_topic": state_topic,
                    "availability_topic": format!("{prefix}/status"),
                    "min": s.min.unwrap_or(0.0),
                    "max": s.max.unwrap_or(100.0),
                    "step": s.scale.max(0.1),
                    "device": device,
                });
                if let Some(u) = &s.unit {
                    payload["unit_of_measurement"] = json!(u);
                }
                let _ = client
                    .publish(disc_topic, QoS::AtLeastOnce, true, payload.to_string())
                    .await;
            }
        }
    }

    Ok(())
}

/// Generate a copy-pasteable Mosquitto bridge configuration for Home Assistant users
/// who already run an MQTT broker on their Home Assistant instance.
pub fn generate_mosquitto_bridge_config(pi_ip: &str, cfg: &MqttConfig) -> String {
    let prefix = &cfg.topic_prefix;
    let auth = match (&cfg.username, &cfg.password) {
        (Some(u), Some(_)) => format!("remote_username {u}\nremote_password <YOUR_MQTT_PASSWORD>"),
        _ => "# remote_username opensolar\n# remote_password <OPTIONAL>".into(),
    };
    let set_line = if cfg.allow_setting_writes {
        format!("topic {prefix}/+/+/set out 0 \"\" \"\"")
    } else {
        format!("# Enable MQTT setting writes in Power & Control to allow:\n# topic {prefix}/+/+/set out 0 \"\" \"\"")
    };
    format!(
        r#"# Place in Home Assistant /share/mosquitto/opensolarpi.conf
connection opensolarpi
address {pi_ip}:{}
{auth}
topic {prefix}/# in 0 "" ""
topic homeassistant/# in 0 "" ""
{set_line}
"#,
        cfg.port
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mqtt_set_topic_cleanly() {
        let cmd = parse_set_topic("opensolar", "opensolar/inverter_1/work_mode/set", b"1").unwrap();
        assert_eq!(cmd.device_id, "inverter_1");
        assert_eq!(cmd.setting_key, "work_mode");
        assert_eq!(cmd.payload, "1");

        assert!(parse_set_topic("opensolar", "opensolar/total/pv_power", b"1200").is_none());
    }
}
