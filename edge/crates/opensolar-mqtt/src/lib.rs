use anyhow::Result;
use opensolar_core::{MqttConfig, SettingBinding, SiteSnapshot};
use rumqttc::{AsyncClient, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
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

/// Next broadcast snapshot, skipping over `Lagged` instead of dying:
/// a slow publisher that falls behind the 64-deep snapshot channel
/// must drop stale snapshots and keep going, not terminate MQTT
/// publishing for the life of the process (the old `while let Ok(..)`
/// loop exited permanently on the first lag).
async fn next_snapshot<T: Clone>(rx: &mut broadcast::Receiver<T>) -> Option<T> {
    loop {
        match rx.recv().await {
            Ok(v) => return Some(v),
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::warn!("MQTT publisher lagged, dropped {n} stale snapshots");
                continue;
            }
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

/// How long an unchanged topic may go unpublished before it is
/// resent anyway (new subscribers / HA restart see fresh state
/// without waiting for a value change; topics are not retained).
pub const MQTT_DEDUP_HEARTBEAT: Duration = Duration::from_secs(60);

/// Change-deduplication for snapshot fanout (audit 2.4: 80+
/// topics republished every 2s unchanged). A topic is published
/// when its payload changed, when it is new, or when the heartbeat
/// elapsed; topics absent from the latest snapshot are forgotten
/// so the map stays bounded by the live topic set.
#[derive(Default)]
struct TopicDedup {
    last: HashMap<String, (String, Instant)>,
}

impl TopicDedup {
    /// Filter `topics` (full topic, payload) down to those due for
    /// publication at `now`, recording them as sent.
    fn due(&mut self, topics: Vec<(String, String)>, now: Instant) -> Vec<(String, String)> {
        let mut due = Vec::new();
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for (topic, payload) in &topics {
            seen.insert(topic.as_str());
            let changed = match self.last.get(topic) {
                Some((prev, sent_at)) => {
                    prev != payload || now.duration_since(*sent_at) >= MQTT_DEDUP_HEARTBEAT
                }
                None => true,
            };
            if changed {
                due.push((topic.clone(), payload.clone()));
                self.last.insert(topic.clone(), (payload.clone(), now));
            }
        }
        self.last.retain(|topic, _| seen.contains(topic.as_str()));
        due
    }

    fn reset(&mut self) {
        self.last.clear();
    }
}

/// Spawn background MQTT publisher with Home Assistant MQTT Auto-Discovery
/// and Phase 2 opt-in `{prefix}/{device_id}/{setting_key}/set` subscriber.
///
/// All sub-tasks (eventloop, ConnAck/discovery, outbound, snapshot) live
/// in one `JoinSet` owned by the returned handle's task: aborting the
/// handle (config reload / shutdown) tears every sub-task down instead
/// of leaking detached eventloop/outbound tasks that keep publishing
/// with the old config. Writes stay opt-in (`allow_setting_writes`,
/// default off) and are refused over plaintext to non-loopback brokers.
#[allow(clippy::too_many_arguments)]
pub fn spawn_mqtt_publisher(
    cfg: MqttConfig,
    site_id: String,
    site_name: String,
    mut rx: broadcast::Receiver<std::sync::Arc<SiteSnapshot>>,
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

        // 128-deep request channel: anything that publishes more than
        // 128 messages must not run on the eventloop task, or it blocks
        // waiting for channel space only the eventloop can free.
        let (client, mut eventloop) = AsyncClient::new(opts, 128);
        let writable_settings = Arc::new(writable_settings);
        // ConnAck is handed to a dedicated task (capacity 1: reconnect
        // flaps coalesce) so status/subscribe/discovery publishing —
        // easily >128 messages with writable settings — happens off
        // the eventloop while it keeps draining the request channel.
        let (connack_tx, mut connack_rx) = mpsc::channel::<()>(1);
        // Bumped on every (re)connect so the snapshot task resets
        // its dedup map and republishes full state to the broker.
        let connack_gen = Arc::new(AtomicU64::new(0));

        #[derive(PartialEq)]
        enum Task {
            Eventloop,
            ConnAck,
            Outbound,
            Snapshot,
        }
        let mut tasks = tokio::task::JoinSet::new();

        {
            let flag_ev = Arc::clone(&connected_flag);
            let allow_writes = cfg.allow_setting_writes;
            let prefix_ev = cfg.topic_prefix.clone();
            tasks.spawn(async move {
                loop {
                    match eventloop.poll().await {
                        Ok(Event::Incoming(Packet::ConnAck(_))) => {
                            flag_ev.store(true, Ordering::Relaxed);
                            tracing::info!("Connected to MQTT broker");
                            let _ = connack_tx.try_send(());
                        }
                        Ok(Event::Incoming(Packet::Publish(p))) => {
                            if allow_writes {
                                if let Some(cmd) = parse_set_topic(&prefix_ev, &p.topic, &p.payload)
                                {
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
                #[allow(unreachable_code)]
                Task::Eventloop
            });
        }

        {
            let client_ca = client.clone();
            let prefix_ca = cfg.topic_prefix.clone();
            let ha_discovery = cfg.ha_discovery;
            let allow_writes = cfg.allow_setting_writes;
            let sid_ca = site_id.clone();
            let sname_ca = site_name.clone();
            let settings_ca = Arc::clone(&writable_settings);
            let gen_ca = Arc::clone(&connack_gen);
            tasks.spawn(async move {
                while connack_rx.recv().await.is_some() {
                    gen_ca.fetch_add(1, Ordering::Relaxed);
                    let _ = client_ca
                        .publish(
                            format!("{prefix_ca}/status"),
                            QoS::AtLeastOnce,
                            true,
                            "online",
                        )
                        .await;
                    if allow_writes {
                        let set_filter = format!("{prefix_ca}/+/+/set");
                        if let Err(e) = client_ca.subscribe(&set_filter, QoS::AtLeastOnce).await {
                            tracing::warn!("Failed subscribing to {set_filter}: {e}");
                        } else {
                            tracing::info!("Subscribed to opt-in MQTT control topic {set_filter}");
                        }
                    }
                    if ha_discovery {
                        let _ = publish_ha_discovery(
                            &client_ca,
                            &prefix_ca,
                            &sid_ca,
                            &sname_ca,
                            allow_writes,
                            &settings_ca,
                        )
                        .await;
                    }
                }
                Task::ConnAck
            });
        }

        // Outbound ad-hoc publish task (automation actions + /set_result acknowledgements)
        if let Some(mut outbound) = pub_rx.take() {
            let client_pub = client.clone();
            let flag_pub = Arc::clone(&connected_flag);
            let prefix_pub = cfg.topic_prefix.clone();
            tasks.spawn(async move {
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
                Task::Outbound
            });
        }

        {
            let flag_snap = Arc::clone(&connected_flag);
            let prefix_snap = cfg.topic_prefix.clone();
            let gen_snap = Arc::clone(&connack_gen);
            tasks.spawn(async move {
                let mut dedup = TopicDedup::default();
                let mut seen_gen = 0u64;
                while let Some(snap) = next_snapshot(&mut rx).await {
                    if !flag_snap.load(Ordering::Relaxed) {
                        continue;
                    }
                    let gen = gen_snap.load(Ordering::Relaxed);
                    if gen != seen_gen {
                        seen_gen = gen;
                        dedup.reset();
                    }
                    let topics: Vec<(String, String)> = snap
                        .to_topic_map()
                        .into_iter()
                        .map(|(topic, val)| {
                            let payload = match val {
                                serde_json::Value::String(s) => s,
                                other => other.to_string(),
                            };
                            (format!("{prefix_snap}/{topic}"), payload)
                        })
                        .collect();
                    for (full_topic, payload) in dedup.due(topics, Instant::now()) {
                        if let Err(e) = client
                            .publish(full_topic, QoS::AtMostOnce, false, payload)
                            .await
                        {
                            tracing::debug!("MQTT publish failed: {e}");
                        }
                    }
                }
                Task::Snapshot
            });
        }

        // Supervise: the outbound channel closing only ends that task;
        // any other task ending (broadcast closed, eventloop gone)
        // tears the whole publisher down. Aborting this outer task
        // drops the JoinSet, which aborts every sub-task (reload).
        while let Some(done) = tasks.join_next().await {
            match done {
                Ok(Task::Outbound) => continue,
                _ => {
                    tasks.abort_all();
                    break;
                }
            }
        }
        connected_flag.store(false, Ordering::Relaxed);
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
                // BTreeMap: values are already in raw-value order.
                let options: Vec<String> = s.enum_values.values().cloned().collect();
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

    /// Regression (1.5): a lagged broadcast receiver must skip stale
    /// snapshots and keep receiving, not end the publisher.
    #[tokio::test]
    async fn lagged_receiver_skips_and_continues() {
        let (tx, mut rx) = broadcast::channel::<i32>(2);
        for i in 0..10 {
            let _ = tx.send(i);
        }
        // Receiver is far behind: first recv reports Lagged, the
        // helper must surface a recent value instead of None/death.
        let v = next_snapshot(&mut rx).await.expect("must not die on lag");
        assert!(v >= 8, "expected a recent snapshot, got {v}");
        tx.send(99).unwrap();
        // Drain any still-buffered values; 99 must arrive (the
        // receiver survived the lag).
        let mut seen = Vec::new();
        while seen.last() != Some(&99) {
            seen.push(next_snapshot(&mut rx).await.expect("receiver alive"));
        }
        drop(tx);
        assert_eq!(next_snapshot(&mut rx).await, None);
    }

    fn test_cfg(port: u16) -> MqttConfig {
        MqttConfig {
            enabled: true,
            host: "127.0.0.1".into(),
            port,
            username: None,
            password: None,
            topic_prefix: "opensolar".into(),
            ha_discovery: true,
            allow_setting_writes: true,
            use_tls: false,
        }
    }

    fn writable(n: usize) -> Vec<MqttSettingMeta> {
        (0..n)
            .map(|i| MqttSettingMeta {
                device_id: "inv1".into(),
                device_name: "Inverter".into(),
                setting: SettingBinding {
                    key: format!("setting_{i}"),
                    label: format!("Setting {i}"),
                    category: "test".into(),
                    unit: None,
                    description: None,
                    address: i as u16,
                    data_type: Default::default(),
                    scale: 1.0,
                    min: Some(0.0),
                    max: Some(10.0),
                    enum_values: Default::default(),
                    eeprom_cooldown_s: 30,
                    verify_delay_ms: 400,
                    daily_write_limit: 24,
                },
            })
            .collect()
    }

    /// Read one MQTT packet: returns (packet type, body).
    async fn read_packet(stream: &mut tokio::net::TcpStream) -> Option<(u8, u8, Vec<u8>)> {
        use tokio::io::AsyncReadExt;
        let mut first = [0u8; 1];
        stream.read_exact(&mut first).await.ok()?;
        let mut remaining: usize = 0;
        let mut shift = 0;
        loop {
            let mut b = [0u8; 1];
            stream.read_exact(&mut b).await.ok()?;
            remaining |= ((b[0] & 0x7f) as usize) << shift;
            shift += 7;
            if b[0] & 0x80 == 0 {
                break;
            }
        }
        let mut body = vec![0u8; remaining];
        stream.read_exact(&mut body).await.ok()?;
        Some((first[0] >> 4, first[0] & 0x0f, body))
    }

    /// Regression (1.5): ConnAck discovery with >128 writable settings
    /// must complete. Discovery used to run on the eventloop task and
    /// deadlock once the 128-deep request channel filled, because only
    /// the eventloop could drain it. A minimal fake broker counts the
    /// publishes: status + 11 sensors + 200 settings = 212.
    #[tokio::test]
    async fn connack_discovery_over_128_messages_completes() {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (snap_tx, snap_rx) = broadcast::channel::<std::sync::Arc<SiteSnapshot>>(4);
        let (pub_tx, pub_rx) = mpsc::channel::<MqttPublishCommand>(4);
        let flag = Arc::new(AtomicBool::new(false));
        let handle = spawn_mqtt_publisher(
            test_cfg(port),
            "site1".into(),
            "Site".into(),
            snap_rx,
            Arc::clone(&flag),
            None,
            Some(pub_rx),
            writable(200),
        );
        let broker = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            // CONNECT, then CONNACK (accepted).
            let (kind, _, _) = read_packet(&mut stream).await.unwrap();
            assert_eq!(kind, 1, "first packet must be CONNECT");
            stream.write_all(&[0x20, 0x02, 0x00, 0x00]).await.unwrap();
            let mut publishes = 0usize;
            while publishes < 212 {
                match tokio::time::timeout(Duration::from_secs(10), read_packet(&mut stream)).await
                {
                    Ok(Some((3, flags, body))) => {
                        publishes += 1; // PUBLISH
                                        // PUBACK QoS1 publishes or rumqttc's inflight
                                        // window (100) stalls the stream.
                        if flags & 0x06 != 0 {
                            let tlen = u16::from_be_bytes([body[0], body[1]]) as usize;
                            let id = &body[2 + tlen..4 + tlen];
                            stream.write_all(&[0x40, 0x02, id[0], id[1]]).await.unwrap();
                        }
                    }
                    Ok(Some((8, _, body))) => {
                        // SUBSCRIBE -> SUBACK granted QoS1.
                        stream
                            .write_all(&[0x90, 0x03, body[0], body[1], 0x01])
                            .await
                            .unwrap();
                    }
                    Ok(Some(_)) => {}
                    other => panic!("broker read failed at {publishes} publishes: {other:?}"),
                }
            }
            publishes
        });
        let publishes = tokio::time::timeout(Duration::from_secs(15), broker)
            .await
            .expect("discovery must not deadlock")
            .unwrap();
        assert_eq!(publishes, 212);
        assert!(flag.load(Ordering::Relaxed));
        handle.abort();
        drop(snap_tx);
        drop(pub_tx);
    }

    /// Regression (1.5): aborting the publisher handle (reload) must
    /// tear down every sub-task — the snapshot receiver and the
    /// outbound receiver are dropped, not leaked as detached tasks
    /// publishing with the old config.
    #[tokio::test]
    async fn aborting_handle_tears_down_all_subtasks() {
        // Nothing listening: eventloop sits in its retry sleep, the
        // other tasks idle on their channels.
        let (snap_tx, snap_rx) = broadcast::channel::<std::sync::Arc<SiteSnapshot>>(4);
        let (pub_tx, pub_rx) = mpsc::channel::<MqttPublishCommand>(4);
        let flag = Arc::new(AtomicBool::new(false));
        let handle = spawn_mqtt_publisher(
            test_cfg(1),
            "site1".into(),
            "Site".into(),
            snap_rx,
            flag,
            None,
            Some(pub_rx),
            writable(0),
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(snap_tx.receiver_count(), 1);
        assert!(!pub_tx.is_closed());
        handle.abort();
        let _ = handle.await;
        // JoinSet drop aborts sub-tasks; give them a moment to drop
        // their receivers.
        for _ in 0..50 {
            if snap_tx.receiver_count() == 0 && pub_tx.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(snap_tx.receiver_count(), 0, "snapshot task leaked");
        assert!(pub_tx.is_closed(), "outbound task leaked");
    }
    #[test]
    fn topic_dedup_publishes_changes_heartbeat_and_forgets_gone_topics() {
        let t0 = Instant::now();
        let mut dedup = TopicDedup::default();
        let snap = |a: &str, b: &str| {
            vec![
                ("opensolar/total/pv_power".to_string(), a.to_string()),
                ("opensolar/total/load_power".to_string(), b.to_string()),
            ]
        };
        // First snapshot: everything is new.
        assert_eq!(dedup.due(snap("100", "200"), t0).len(), 2);
        // Identical snapshot 2s later: nothing republished.
        assert!(dedup
            .due(snap("100", "200"), t0 + Duration::from_secs(2))
            .is_empty());
        // One change: only that topic.
        let due = dedup.due(snap("101", "200"), t0 + Duration::from_secs(4));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, "opensolar/total/pv_power");
        // Heartbeat: unchanged topics resent after 60s.
        let due = dedup.due(snap("101", "200"), t0 + Duration::from_secs(65));
        assert_eq!(due.len(), 2, "heartbeat republishes both: {due:?}");
        // Topic disappears then returns with same payload: forgotten,
        // so it publishes again immediately.
        let only_a = vec![("opensolar/total/pv_power".to_string(), "101".to_string())];
        assert!(dedup.due(only_a, t0 + Duration::from_secs(66)).is_empty());
        let due = dedup.due(snap("101", "200"), t0 + Duration::from_secs(68));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, "opensolar/total/load_power");
        // Reconnect reset: full republish.
        dedup.reset();
        assert_eq!(
            dedup
                .due(snap("101", "200"), t0 + Duration::from_secs(70))
                .len(),
            2
        );
    }
}
