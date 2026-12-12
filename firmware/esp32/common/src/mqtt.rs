//! MQTT client for the ESP32 panels — client only, never a broker.
//!
//! The broker is Eclipse Mosquitto on the Pi (see `deploy/docker-compose.yml`
//! and the os-image); the Pi daemon (`edge/crates/opensolar-mqtt`) already
//! publishes site telemetry under `{prefix}/total/…` with `{prefix}/status`
//! as its retained online/offline LWT. A panel publishing to those same
//! topics would fight the daemon (and Home Assistant discovery points at
//! them), so the panel gets its own namespace under the same prefix:
//!
//! ```text
//! {prefix}/panel/{panel_id}/status            retained, QoS 1, "online"/"offline" (LWT)
//! {prefix}/panel/{panel_id}/pv_power          W,   QoS 0, only while fresh
//! {prefix}/panel/{panel_id}/load_power        W
//! {prefix}/panel/{panel_id}/battery_power     W   (+ charging / - discharging)
//! {prefix}/panel/{panel_id}/battery_state_of_charge  %
//! {prefix}/panel/{panel_id}/battery_voltage   V
//! {prefix}/panel/{panel_id}/generator_power   W
//! {prefix}/panel/{panel_id}/pv_energy_today   kWh
//! {prefix}/panel/{panel_id}/load_energy_today kWh
//! ```
//!
//! Field names and units mirror the daemon's `total/…` map so a consumer
//! can treat panel and daemon readings alike. The client also subscribes
//! to `{prefix}/status` (the daemon's availability) and tracks it in
//! [`MqttStatus`] — that is the only inbound topic.
//!
//! **No control path.** There is deliberately no `/set` subscription and
//! no generator command of any kind: generator Start/Stop stays locked
//! until a live Modbus scan verifies link and mapping (PLAN.md §7), and
//! MQTT must not become a back door around that lock. The daemon's opt-in
//! `{prefix}/{device}/{setting}/set` handling is unaffected — the panel
//! neither publishes nor subscribes to it.
//!
//! Staleness follows the model rule: a reading whose domain is stale (or
//! demo/sample data) is simply not published — never a frozen number
//! presented as live. Plain `mqtt://` on the LAN for now (the Pi's
//! Mosquitto is a local broker); TLS is future work.
//!
//! The pure half (settings validation, topics, telemetry extraction,
//! payload formatting, reconnect backoff) is host-tested. The transport
//! half is ESP-IDF's own MQTT client (`esp_idf_svc::mqtt`) on a dedicated
//! thread, so nothing here can block the UI/render loop. Buffers are
//! bounded: 1 KB in/out, at most [`MAX_FIELDS`] small publishes per cycle.
//!
//! UNVERIFIED on hardware: no broker or panel was available when this
//! landed. Host tests + ESP-target builds are the bar so far.

use open_solar_esp32_model::{valid_mqtt_segment, SystemState};

/// Default topic prefix — matches the daemon's `MqttConfig` default.
pub const DEFAULT_PREFIX: &str = "opensolar";
/// Default panel id when NVS has none.
pub const DEFAULT_PANEL_ID: &str = "panel";
/// Default Mosquitto port.
pub const DEFAULT_PORT: u16 = 1883;
/// Telemetry publish cadence. The Modbus poll runs at 1 Hz; 5 s keeps
/// broker traffic trivial while staying live enough for HA graphs.
pub const PUBLISH_INTERVAL_MS: u64 = 5_000;
/// Keep-alive, matching the daemon publisher.
pub const KEEP_ALIVE_S: u64 = 20;
/// Upper bound on fields per publish cycle (the fixed field list below).
pub const MAX_FIELDS: usize = 8;

/// Broker connection settings, persisted by the variants in NVS.
/// Disabled by default with an empty broker host: a panel that was never
/// configured makes no connection attempts at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MqttSettings {
    pub enabled: bool,
    /// Broker host name or IP (the Pi running Mosquitto).
    pub broker: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    /// This panel's id in the topic namespace (`panel/{panel_id}/…`).
    pub panel_id: String,
    /// Topic prefix, shared with the daemon (`opensolar` by default).
    pub topic_prefix: String,
}

impl Default for MqttSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            broker: String::new(),
            port: DEFAULT_PORT,
            username: None,
            password: None,
            panel_id: DEFAULT_PANEL_ID.into(),
            topic_prefix: DEFAULT_PREFIX.into(),
        }
    }
}

impl MqttSettings {
    /// Why these settings cannot connect, or `None` if they can. Checked
    /// before any thread is spawned so a bad NVS value fails safe and
    /// silent-ish (one log line) instead of reconnect-looping forever.
    pub fn validate(&self) -> Option<&'static str> {
        if !self.enabled {
            return Some("disabled");
        }
        if self.broker.trim().is_empty() {
            return Some("no broker host configured");
        }
        if self.port == 0 {
            return Some("port is 0");
        }
        if !valid_mqtt_segment(&self.panel_id) {
            return Some("panel_id must be [a-z0-9_-], 1-32 chars");
        }
        if !valid_mqtt_segment(&self.topic_prefix) {
            return Some("topic_prefix must be [a-z0-9_-], 1-32 chars");
        }
        None
    }

    /// `mqtt://host:port` for the ESP-IDF client.
    pub fn broker_url(&self) -> String {
        format!("mqtt://{}:{}", self.broker.trim(), self.port)
    }

    /// MQTT client id, distinct from the daemon's `opensolarpi-{site_id}`.
    pub fn client_id(&self) -> String {
        format!("opensolarpi-panel-{}", self.panel_id)
    }

    fn panel_base(&self) -> String {
        format!("{}/panel/{}", self.topic_prefix, self.panel_id)
    }

    /// Retained availability topic (LWT "offline", "online" on connect) —
    /// same convention as the daemon's `{prefix}/status`.
    pub fn status_topic(&self) -> String {
        format!("{}/status", self.panel_base())
    }

    /// The daemon's availability topic — the one inbound subscription.
    pub fn daemon_status_topic(&self) -> String {
        format!("{}/status", self.topic_prefix)
    }

    pub fn field_topic(&self, field: &str) -> String {
        format!("{}/{field}", self.panel_base())
    }
}

/// One publish cycle's readings, already staleness-gated. `Copy` and
/// tiny so the UI/poll side can hand it to the MQTT thread cheaply.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Telemetry {
    pub pv_power_w: Option<f32>,
    pub load_power_w: Option<f32>,
    pub battery_power_w: Option<f32>,
    pub battery_soc_pct: Option<f32>,
    pub battery_voltage_v: Option<f32>,
    pub generator_power_w: Option<f32>,
    pub pv_energy_today_kwh: Option<f32>,
    pub load_energy_today_kwh: Option<f32>,
}

impl Telemetry {
    /// Extract publishable readings from the system state. Demo/sample
    /// data publishes nothing; stale domains publish nothing (the same
    /// rule the renderers apply — `gated_for_display` without the clone).
    pub fn from_state(s: &SystemState) -> Self {
        if s.demo_mode {
            return Self::default();
        }
        let inv = !s.inverter_is_stale();
        let packs = !s.packs_is_stale();
        Self {
            pv_power_w: inv.then(|| s.solar_kw.map(|kw| kw * 1000.0)).flatten(),
            load_power_w: inv.then(|| s.load_kw.map(|kw| kw * 1000.0)).flatten(),
            // batt_kw is + charging / - discharging, matching the
            // daemon's battery_power sign convention.
            battery_power_w: packs.then(|| s.batt_kw.map(|kw| kw * 1000.0)).flatten(),
            battery_soc_pct: packs.then_some(s.batt_soc).flatten(),
            battery_voltage_v: packs.then_some(s.batt_v).flatten(),
            generator_power_w: inv.then(|| s.gen_kw.map(|kw| kw * 1000.0)).flatten(),
            pv_energy_today_kwh: inv.then_some(s.solar_today_kwh).flatten(),
            load_energy_today_kwh: inv.then_some(s.load_today_kwh).flatten(),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `(field, payload)` pairs to publish, in a fixed order, skipping
    /// missing readings. Payloads are plain numbers, like the daemon's
    /// `total/…` values. At most [`MAX_FIELDS`] entries.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::with_capacity(MAX_FIELDS);
        let mut push = |name: &'static str, v: Option<f32>, decimals: usize| {
            if let Some(v) = v {
                if v.is_finite() {
                    out.push((name, format!("{v:.decimals$}")));
                }
            }
        };
        push("pv_power", self.pv_power_w, 1);
        push("load_power", self.load_power_w, 1);
        push("battery_power", self.battery_power_w, 1);
        push("battery_state_of_charge", self.battery_soc_pct, 1);
        push("battery_voltage", self.battery_voltage_v, 2);
        push("generator_power", self.generator_power_w, 1);
        push("pv_energy_today", self.pv_energy_today_kwh, 3);
        push("load_energy_today", self.load_energy_today_kwh, 3);
        out
    }
}

/// Reconnect delay for attempt `n` (0-based): 1 s doubling to a 60 s cap.
/// ESP-IDF's client only offers a fixed reconnect interval, so the
/// transport recreates the client per attempt to get real backoff — a
/// down broker (Pi rebooting) must not be hammered by every panel.
pub fn backoff_ms(attempt: u32) -> u64 {
    (1_000u64 << attempt.min(6)).min(60_000)
}

/// Connection state shared with the variant (for a settings/status line).
/// Plain atomics: the MQTT thread writes, anyone may read.
#[derive(Debug, Default)]
pub struct MqttStatus {
    /// 0 = disabled/not started, 1 = connecting, 2 = connected.
    pub state: core::sync::atomic::AtomicU8,
    /// Daemon availability from `{prefix}/status`: 0 unknown, 1 online,
    /// 2 offline.
    pub daemon: core::sync::atomic::AtomicU8,
}

impl MqttStatus {
    pub fn state_label(&self) -> &'static str {
        match self.state.load(core::sync::atomic::Ordering::Relaxed) {
            1 => "connecting",
            2 => "connected",
            _ => "off",
        }
    }
}

#[cfg(target_os = "espidf")]
mod transport {
    use super::*;
    use core::sync::atomic::Ordering;
    use esp_idf_svc::mqtt::client::{
        EspMqttClient, EventPayload, LwtConfiguration, MqttClientConfiguration, QoS,
    };
    use std::sync::Arc;
    use std::time::Duration;

    /// Spawn the MQTT thread. `settings` is re-read on every reconnect
    /// attempt and once per publish cycle, so settings-screen changes
    /// apply on reconnect (a changed config drops the client and
    /// reconnects with the new values; disabling stops publishing).
    /// `snapshot` is called once per publish cycle. Both must be cheap
    /// and non-blocking (lock, copy, unlock) — they run on this thread,
    /// never the UI thread. The thread always spawns; while the
    /// settings are disabled/invalid it idles and re-checks, so
    /// enabling MQTT in the UI needs no reboot. Returns `false` only
    /// when the thread itself cannot spawn.
    ///
    /// The thread owns the whole connection lifecycle: connect, publish
    /// retained "online", subscribe to the daemon status topic, publish
    /// telemetry every [`PUBLISH_INTERVAL_MS`], and on disconnect drop
    /// the client and retry after [`backoff_ms`]. It never returns.
    pub fn spawn<S, F>(settings: S, status: Arc<MqttStatus>, snapshot: F) -> bool
    where
        S: Fn() -> MqttSettings + Send + 'static,
        F: Fn() -> Telemetry + Send + 'static,
    {
        let spawned = std::thread::Builder::new()
            .name("mqtt".into())
            .stack_size(8192)
            .spawn(move || run(settings, status, snapshot));
        match spawned {
            Ok(_) => true,
            Err(e) => {
                log::error!("mqtt: thread spawn failed: {e}");
                false
            }
        }
    }

    fn run<S, F>(settings_fn: S, status: Arc<MqttStatus>, snapshot: F) -> !
    where
        S: Fn() -> MqttSettings,
        F: Fn() -> Telemetry,
    {
        let mut attempt: u32 = 0;

        loop {
            // Fresh settings per attempt: UI changes apply on reconnect.
            let settings = settings_fn();
            if let Some(why) = settings.validate() {
                status.state.store(0, Ordering::Relaxed);
                status.daemon.store(0, Ordering::Relaxed);
                log::debug!("mqtt: idle ({why})");
                attempt = 0;
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            let url = settings.broker_url();
            let client_id = settings.client_id();
            let status_topic = settings.status_topic();
            let daemon_topic = settings.daemon_status_topic();
            status.state.store(1, Ordering::Relaxed);
            let conf = MqttClientConfiguration {
                client_id: Some(&client_id),
                keep_alive_interval: Some(Duration::from_secs(KEEP_ALIVE_S)),
                // We manage reconnect ourselves for backoff; a zero
                // timeout disables IDF's fixed-interval auto-reconnect
                // only if the client is dropped — which we do below.
                reconnect_timeout: Some(Duration::from_secs(0)),
                lwt: Some(LwtConfiguration {
                    topic: &status_topic,
                    payload: b"offline",
                    qos: QoS::AtLeastOnce,
                    retain: true,
                }),
                username: settings.username.as_deref(),
                password: settings.password.as_deref(),
                buffer_size: 1024,
                out_buffer_size: 1024,
                task_stack: 4096,
                ..Default::default()
            };

            match EspMqttClient::new(&url, &conf) {
                Ok((mut client, mut conn)) => {
                    log::info!("mqtt: connecting to {url} as {client_id}");
                    let mut connected = false;
                    let mut last_publish =
                        std::time::Instant::now() - Duration::from_millis(PUBLISH_INTERVAL_MS);
                    // Poll events with a short sleep so telemetry cadence
                    // and disconnect detection share one loop. The IDF
                    // event channel is non-blocking from our side:
                    // `next()` errors when nothing is queued.
                    loop {
                        match conn.next() {
                            Ok(event) => match event.payload() {
                                EventPayload::Connected(_) => {
                                    connected = true;
                                    attempt = 0;
                                    status.state.store(2, Ordering::Relaxed);
                                    log::info!("mqtt: connected");
                                    let _ = client.publish(
                                        &status_topic,
                                        QoS::AtLeastOnce,
                                        true,
                                        b"online",
                                    );
                                    if let Err(e) =
                                        client.subscribe(&daemon_topic, QoS::AtLeastOnce)
                                    {
                                        log::warn!("mqtt: subscribe {daemon_topic}: {e:?}");
                                    }
                                }
                                EventPayload::Received { topic, data, .. } => {
                                    if topic == Some(daemon_topic.as_str()) {
                                        let v = match data {
                                            b"online" => 1,
                                            b"offline" => 2,
                                            _ => 0,
                                        };
                                        status.daemon.store(v, Ordering::Relaxed);
                                    }
                                    // Anything else is ignored by design:
                                    // no control topics are subscribed.
                                }
                                EventPayload::Disconnected => {
                                    log::warn!("mqtt: disconnected");
                                    break;
                                }
                                EventPayload::Error(e) => {
                                    log::warn!("mqtt: error {e:?}");
                                    break;
                                }
                                _ => {}
                            },
                            Err(_) => {
                                // No event queued right now.
                                if connected
                                    && last_publish.elapsed()
                                        >= Duration::from_millis(PUBLISH_INTERVAL_MS)
                                {
                                    // Settings changed in the UI: drop
                                    // and reconnect with the new values
                                    // (apply on reconnect, no backoff).
                                    if settings_fn() != settings {
                                        log::info!("mqtt: settings changed — reconnecting");
                                        attempt = 0;
                                        break;
                                    }
                                    last_publish = std::time::Instant::now();
                                    let telemetry = snapshot();
                                    for (field, payload) in telemetry.fields() {
                                        let topic = settings.field_topic(field);
                                        if let Err(e) = client.publish(
                                            &topic,
                                            QoS::AtMostOnce,
                                            false,
                                            payload.as_bytes(),
                                        ) {
                                            log::debug!("mqtt: publish {topic}: {e:?}");
                                            break;
                                        }
                                    }
                                }
                                std::thread::sleep(Duration::from_millis(100));
                            }
                        }
                    }
                    // Dropping the client closes the socket; the broker
                    // publishes the retained LWT "offline" for us.
                    drop(client);
                    drop(conn);
                }
                Err(e) => log::warn!("mqtt: client create failed: {e:?}"),
            }

            status.state.store(1, Ordering::Relaxed);
            let wait = backoff_ms(attempt);
            attempt = attempt.saturating_add(1);
            log::info!("mqtt: retrying in {} ms", wait);
            std::thread::sleep(Duration::from_millis(wait));
        }
    }
}

#[cfg(target_os = "espidf")]
pub use transport::spawn;

#[cfg(test)]
mod tests {
    use super::*;
    use open_solar_esp32_model::sample_state;

    fn enabled() -> MqttSettings {
        MqttSettings {
            enabled: true,
            broker: "192.168.1.10".into(),
            ..Default::default()
        }
    }

    #[test]
    fn defaults_are_disabled_and_safe() {
        let s = MqttSettings::default();
        assert_eq!(s.validate(), Some("disabled"));
        assert_eq!(s.port, 1883);
        assert_eq!(s.topic_prefix, "opensolar");
    }

    #[test]
    fn validation_rejects_bad_namespace_segments() {
        let mut s = enabled();
        assert_eq!(s.validate(), None);
        s.panel_id = "panel/#".into();
        assert!(s.validate().is_some());
        s.panel_id = "Panel 1".into();
        assert!(s.validate().is_some());
        s.panel_id = "p4-panel_1".into();
        assert_eq!(s.validate(), None);
        s.broker = "  ".into();
        assert!(s.validate().is_some());
    }

    #[test]
    fn topics_stay_in_panel_namespace() {
        let s = enabled();
        assert_eq!(s.status_topic(), "opensolar/panel/panel/status");
        assert_eq!(s.daemon_status_topic(), "opensolar/status");
        assert_eq!(s.field_topic("pv_power"), "opensolar/panel/panel/pv_power");
        assert_eq!(s.broker_url(), "mqtt://192.168.1.10:1883");
        assert_eq!(s.client_id(), "opensolarpi-panel-panel");
        // Never the daemon's telemetry or control topics.
        assert!(!s.field_topic("pv_power").contains("/total/"));
        assert!(!s.status_topic().ends_with("/set"));
    }

    #[test]
    fn demo_data_publishes_nothing() {
        let mut s = sample_state();
        s.demo_mode = true;
        assert!(Telemetry::from_state(&s).is_empty());
    }

    #[test]
    fn fresh_state_maps_to_daemon_field_names_and_units() {
        let mut s = sample_state();
        s.demo_mode = false;
        s.now_ms = 10_000;
        s.inverter_ts_ms = Some(9_500);
        s.packs_ts_ms = Some(9_500);
        let t = Telemetry::from_state(&s);
        let fields = t.fields();
        assert!(fields.len() <= MAX_FIELDS);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        };
        // sample_state: solar 6.42 kW -> 6420.0 W, SOC 78%.
        assert_eq!(get("pv_power").as_deref(), Some("6420.0"));
        assert_eq!(get("battery_state_of_charge").as_deref(), Some("78.0"));
        assert!(get("battery_voltage").is_some());
    }

    #[test]
    fn stale_domains_are_omitted_not_frozen() {
        let mut s = sample_state();
        s.demo_mode = false;
        s.now_ms = 60_000;
        s.inverter_ts_ms = Some(1_000); // stale
        s.packs_ts_ms = Some(59_500); // fresh
        let fields = Telemetry::from_state(&s).fields();
        let names: Vec<_> = fields.iter().map(|(n, _)| *n).collect();
        assert!(!names.contains(&"pv_power"));
        assert!(!names.contains(&"generator_power"));
        assert!(names.contains(&"battery_state_of_charge"));
    }

    #[test]
    fn non_finite_readings_are_dropped() {
        let t = Telemetry {
            pv_power_w: Some(f32::NAN),
            load_power_w: Some(f32::INFINITY),
            battery_soc_pct: Some(50.0),
            ..Default::default()
        };
        let fields = t.fields();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].0, "battery_state_of_charge");
    }

    #[test]
    fn backoff_doubles_to_a_cap() {
        assert_eq!(backoff_ms(0), 1_000);
        assert_eq!(backoff_ms(1), 2_000);
        assert_eq!(backoff_ms(5), 32_000);
        assert_eq!(backoff_ms(6), 60_000);
        assert_eq!(backoff_ms(100), 60_000);
    }
}
