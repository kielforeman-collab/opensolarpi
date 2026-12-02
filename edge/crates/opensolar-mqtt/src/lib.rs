use anyhow::Result;
use opensolar_core::{MqttConfig, SiteSnapshot};
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// Spawn background MQTT publisher with Home Assistant MQTT Auto-Discovery.
pub fn spawn_mqtt_publisher(
    cfg: MqttConfig,
    site_id: String,
    site_name: String,
    mut rx: broadcast::Receiver<SiteSnapshot>,
    connected_flag: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if !cfg.enabled {
            connected_flag.store(false, Ordering::Relaxed);
            return;
        }

        let client_id = format!("opensolarpi-{site_id}");
        let mut opts = MqttOptions::new(client_id, &cfg.host, cfg.port);
        opts.set_keep_alive(Duration::from_secs(20));
        if let (Some(u), Some(p)) = (&cfg.username, &cfg.password) {
            opts.set_credentials(u, p);
        }
        let status_topic = format!("{}/status", cfg.topic_prefix);
        opts.set_last_will(LastWill::new(&status_topic, "offline", QoS::AtLeastOnce, true));

        let (client, mut eventloop) = AsyncClient::new(opts, 64);

        let flag_ev = Arc::clone(&connected_flag);
        let client_ev = client.clone();
        let prefix_ev = cfg.topic_prefix.clone();
        let ha_discovery = cfg.ha_discovery;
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
                        if ha_discovery {
                            let _ = publish_ha_discovery(
                                &client_ev,
                                &prefix_ev,
                                &sid_ev,
                                &sname_ev,
                            )
                            .await;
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

async fn publish_ha_discovery(
    client: &AsyncClient,
    prefix: &str,
    site_id: &str,
    site_name: &str,
) -> Result<()> {
    let device = json!({
        "identifiers": [format!("opensolarpi_{site_id}")],
        "name": format!("OpenSolarPi ({site_name})"),
        "manufacturer": "OpenSolarPi",
        "model": "Raspberry Pi Solar Monitor",
        "sw_version": env!("CARGO_PKG_VERSION"),
    });

    let sensors = [
        ("pv_power", "PV Power", "total/pv_power", "W", "power", "measurement"),
        ("grid_power", "Grid Power", "total/grid_power", "W", "power", "measurement"),
        ("load_power", "Load Power", "total/load_power", "W", "power", "measurement"),
        ("battery_power", "Battery Power", "total/battery_power", "W", "power", "measurement"),
        ("battery_soc", "Battery SOC", "total/battery_state_of_charge", "%", "battery", "measurement"),
        ("battery_voltage", "Battery Voltage", "total/battery_voltage", "V", "voltage", "measurement"),
        ("battery_current", "Battery Current", "total/battery_current", "A", "current", "measurement"),
        ("pv_energy_today", "PV Energy Today", "total/pv_energy_today", "kWh", "energy", "total_increasing"),
        ("grid_import_today", "Grid Import Today", "total/grid_import_today", "kWh", "energy", "total_increasing"),
        ("grid_export_today", "Grid Export Today", "total/grid_export_today", "kWh", "energy", "total_increasing"),
        ("load_energy_today", "Load Energy Today", "total/load_energy_today", "kWh", "energy", "total_increasing"),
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
    format!(
        r#"# Place in Home Assistant /share/mosquitto/opensolarpi.conf
connection opensolarpi
address {pi_ip}:{}
{auth}
topic {prefix}/# in 0 "" ""
topic homeassistant/# in 0 "" ""
# Uncomment below after enabling setting writes in OpenSolarPi Phase 2:
# topic {prefix}/+/+/set out 0 "" ""
"#,
        cfg.port
    )
}
