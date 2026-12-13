//! Shared network settings persistence for all panel variants.
//!
//! One NVS namespace (`osp32`), one set of keys, one loader/saver
//! per settings group — so slint, agc and crowpanel cannot drift
//! apart on key names or defaults:
//!
//! ```text
//! Ethernet (P4 variants):  dhcp (u8), ip, mask, gw, dns (dotted strings)
//! Wi-Fi (S3 CrowPanel):    wifi_en (u8), wifi_ssid, wifi_pass
//! MQTT (all):              mqtt_en (u8), mqtt_host, mqtt_port (u16),
//!                          mqtt_user, mqtt_pass, mqtt_id, mqtt_pfx
//! OTA daemon host (all):   ota_host
//! ```
//!
//! The key names and defaults are exactly what slint shipped with;
//! this module is that code moved, not redesigned. Variants still
//! own their non-network settings (theme, sound, generator, brand
//! selection) and the NVS handle itself — they open the namespace
//! and pass it in.
//!
//! The pure half (panel-settings <-> client-settings conversions,
//! IPv4 parsing) is host-tested. The NVS half is ESP-only.

use open_solar_esp32_model as m;
use open_solar_esp32_model::NetworkSettings;

use crate::mqtt::MqttSettings;
use crate::wifi::WifiCreds;

/// NVS namespace for the panels' settings (all variants).
pub const NVS_NAMESPACE: &str = "osp32";

// ---------------------------------------------------------------------------
// Pure conversions (host-tested)
// ---------------------------------------------------------------------------

/// Parse a dotted-quad IPv4 string ("192.168.1.50"). Strict: four
/// 1-3 digit decimal parts, each 0-255, nothing else.
pub fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 {
            return None;
        }
        out[i] = p.parse().ok()?;
    }
    Some(out)
}

/// Saved MQTT settings from the shared state, for the client thread.
pub fn mqtt_settings_from_state(s: &m::SystemState) -> MqttSettings {
    MqttSettings {
        enabled: s.mqtt.enabled,
        broker: s.mqtt.host.clone(),
        port: s.mqtt.port,
        username: (!s.mqtt.username.is_empty()).then(|| s.mqtt.username.clone()),
        password: (!s.mqtt.password.is_empty()).then(|| s.mqtt.password.clone()),
        panel_id: s.mqtt.panel_id.clone(),
        topic_prefix: s.mqtt.prefix.clone(),
    }
}

/// Loaded MQTT settings into the settings-screen editor state.
pub fn apply_mqtt_to_state(settings: &MqttSettings, state: &mut m::SystemState) {
    state.mqtt.enabled = settings.enabled;
    state.mqtt.host = settings.broker.clone();
    state.mqtt.port = settings.port;
    state.mqtt.username = settings.username.clone().unwrap_or_default();
    state.mqtt.password = settings.password.clone().unwrap_or_default();
    state.mqtt.panel_id = settings.panel_id.clone();
    state.mqtt.prefix = settings.topic_prefix.clone();
    state.mqtt.sync_edit();
}

/// Saved Wi-Fi credentials from the shared state, for the Wi-Fi
/// thread. Never log the result's password (`WifiCreds`' `Debug`
/// redacts it).
pub fn wifi_creds_from_state(s: &m::SystemState) -> WifiCreds {
    WifiCreds {
        enabled: s.wifi.enabled,
        ssid: s.wifi.ssid.clone(),
        password: s.wifi.password.clone(),
    }
}

/// Loaded Wi-Fi credentials into the settings-screen editor state.
pub fn apply_wifi_to_state(creds: &WifiCreds, state: &mut m::SystemState) {
    state.wifi.enabled = creds.enabled;
    state.wifi.ssid = creds.ssid.clone();
    state.wifi.password = creds.password.clone();
    state.wifi.sync_edit();
}

/// Loaded Ethernet settings into the state, with the keypad edit
/// buffers mirroring the saved values.
pub fn apply_eth_to_state(net: &NetworkSettings, state: &mut m::SystemState) {
    state.net = *net;
    state.net_edit = [
        m::fmt_ip(net.ip),
        m::fmt_ip(net.mask),
        m::fmt_ip(net.gateway),
        m::fmt_ip(net.dns),
    ];
}

/// Loaded OTA daemon host into the state. A valid host arms the
/// UPDATE screen (`Idle`); empty/invalid leaves it unconfigured.
pub fn apply_ota_host_to_state(host: &str, state: &mut m::SystemState) {
    state.ota.host = host.to_string();
    state.ota.edit = state.ota.host.clone();
    if m::ota::valid_daemon_host(&state.ota.host) {
        state.ota.status = m::ota::OtaState::Idle;
    }
}

// ---------------------------------------------------------------------------
// NVS load/save (ESP only)
// ---------------------------------------------------------------------------

#[cfg(target_os = "espidf")]
mod nvs {
    use super::*;
    use esp_idf_svc::nvs::EspDefaultNvs;

    /// MQTT broker settings from NVS (edited on the Settings ->
    /// MQTT screen). Defaults are disabled with no broker, so an
    /// unconfigured panel makes no connection attempts.
    pub fn load_mqtt(nvs: &EspDefaultNvs) -> MqttSettings {
        let mut s = MqttSettings::default();
        if let Ok(Some(v)) = nvs.get_u8("mqtt_en") {
            s.enabled = v != 0;
        }
        if let Ok(Some(v)) = nvs.get_u16("mqtt_port") {
            s.port = v;
        }
        let mut buf = [0u8; 64];
        let mut get = |key: &str| {
            nvs.get_str(key, &mut buf)
                .ok()
                .flatten()
                .map(|v| v.to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(v) = get("mqtt_host") {
            s.broker = v;
        }
        s.username = get("mqtt_user");
        s.password = get("mqtt_pass");
        if let Some(v) = get("mqtt_id") {
            s.panel_id = v;
        }
        if let Some(v) = get("mqtt_pfx") {
            s.topic_prefix = v;
        }
        s
    }

    /// MQTT broker settings to NVS. Empty/absent fields are written
    /// as empty strings so clearing a field in the UI clears it in
    /// NVS too.
    pub fn save_mqtt(nvs: &EspDefaultNvs, s: &MqttSettings) {
        let _ = nvs.set_u8("mqtt_en", s.enabled as u8);
        let _ = nvs.set_str("mqtt_host", &s.broker);
        let _ = nvs.set_u16("mqtt_port", s.port);
        let _ = nvs.set_str("mqtt_user", s.username.as_deref().unwrap_or_default());
        let _ = nvs.set_str("mqtt_pass", s.password.as_deref().unwrap_or_default());
        let _ = nvs.set_str("mqtt_id", &s.panel_id);
        let _ = nvs.set_str("mqtt_pfx", &s.topic_prefix);
    }

    /// OTA daemon host from NVS (empty = check unavailable).
    pub fn load_ota_host(nvs: &EspDefaultNvs) -> String {
        let mut buf = [0u8; 64];
        match nvs.get_str("ota_host", &mut buf) {
            Ok(Some(host)) => host.to_string(),
            _ => String::new(),
        }
    }

    pub fn save_ota_host(nvs: &EspDefaultNvs, host: &str) {
        let _ = nvs.set_str("ota_host", host);
    }

    /// Wi-Fi station credentials from NVS (edited on the settings
    /// screen; CrowPanel only — the P4 variants never load these).
    /// Defaults are disabled with no SSID, so an unconfigured panel
    /// never starts the radio.
    pub fn load_wifi(nvs: &EspDefaultNvs) -> WifiCreds {
        let mut c = WifiCreds::default();
        if let Ok(Some(v)) = nvs.get_u8("wifi_en") {
            c.enabled = v != 0;
        }
        // SSID cap 32, password cap 63; +1 for the NUL get_str wants.
        let mut buf = [0u8; 64];
        if let Ok(Some(v)) = nvs.get_str("wifi_ssid", &mut buf) {
            c.ssid = v.to_string();
        }
        if let Ok(Some(v)) = nvs.get_str("wifi_pass", &mut buf) {
            c.password = v.to_string();
        }
        c
    }

    pub fn save_wifi(nvs: &EspDefaultNvs, c: &WifiCreds) {
        let _ = nvs.set_u8("wifi_en", c.enabled as u8);
        let _ = nvs.set_str("wifi_ssid", &c.ssid);
        let _ = nvs.set_str("wifi_pass", &c.password);
    }

    /// Ethernet settings from NVS (P4 variants; DHCP by default,
    /// static fields default to the model's 192.168.1.x values).
    pub fn load_eth(nvs: &EspDefaultNvs) -> NetworkSettings {
        let mut net = NetworkSettings::default();
        if let Ok(Some(v)) = nvs.get_u8("dhcp") {
            net.dhcp = v != 0;
        }
        let mut buf = [0u8; 32];
        for (key, slot) in [
            ("ip", &mut net.ip),
            ("mask", &mut net.mask),
            ("gw", &mut net.gateway),
            ("dns", &mut net.dns),
        ] {
            if let Ok(Some(s)) = nvs.get_str(key, &mut buf) {
                if let Some(ip) = parse_ipv4(s) {
                    *slot = ip;
                }
            }
        }
        net
    }

    pub fn save_eth(nvs: &EspDefaultNvs, net: &NetworkSettings) {
        let _ = nvs.set_u8("dhcp", net.dhcp as u8);
        let _ = nvs.set_str("ip", &m::fmt_ip(net.ip));
        let _ = nvs.set_str("mask", &m::fmt_ip(net.mask));
        let _ = nvs.set_str("gw", &m::fmt_ip(net.gateway));
        let _ = nvs.set_str("dns", &m::fmt_ip(net.dns));
    }
}

#[cfg(target_os = "espidf")]
pub use nvs::{
    load_eth, load_mqtt, load_ota_host, load_wifi, save_eth, save_mqtt, save_ota_host, save_wifi,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ipv4_strict() {
        assert_eq!(parse_ipv4("192.168.1.50"), Some([192, 168, 1, 50]));
        assert_eq!(parse_ipv4("255.255.255.0"), Some([255, 255, 255, 0]));
        assert_eq!(parse_ipv4("0.0.0.0"), Some([0, 0, 0, 0]));
        assert_eq!(parse_ipv4("192.168.1"), None);
        assert_eq!(parse_ipv4("192.168.1.1.1"), None);
        assert_eq!(parse_ipv4("192.168.1.256"), None);
        assert_eq!(parse_ipv4("192.168..1"), None);
        assert_eq!(parse_ipv4("192.168.1."), None);
        assert_eq!(parse_ipv4("a.b.c.d"), None);
        assert_eq!(parse_ipv4(""), None);
        assert_eq!(parse_ipv4(" 192.168.1.1"), None);
    }

    #[test]
    fn mqtt_state_round_trip() {
        let mut s = m::sample_state();
        let settings = mqtt_settings_from_state(&s);
        assert!(settings.enabled);
        assert_eq!(settings.broker, "192.168.1.10");
        assert_eq!(settings.username.as_deref(), Some("panel"));
        assert_eq!(settings.password.as_deref(), Some("panelpass"));

        let mut fresh = m::SystemState::empty();
        apply_mqtt_to_state(&settings, &mut fresh);
        assert_eq!(mqtt_settings_from_state(&fresh), settings);
        assert_eq!(fresh.mqtt.edit[0], "192.168.1.10");

        // Empty user/pass become None (no auth), and back to empty.
        s.mqtt.username.clear();
        s.mqtt.password.clear();
        let settings = mqtt_settings_from_state(&s);
        assert_eq!(settings.username, None);
        assert_eq!(settings.password, None);
        apply_mqtt_to_state(&settings, &mut fresh);
        assert!(fresh.mqtt.username.is_empty());
        assert!(fresh.mqtt.password.is_empty());
    }

    #[test]
    fn wifi_state_round_trip() {
        let s = m::sample_state();
        let creds = wifi_creds_from_state(&s);
        assert!(creds.enabled);
        assert_eq!(creds.ssid, "HomeWiFi");
        assert_eq!(creds.validate(), None);

        let mut fresh = m::SystemState::empty();
        apply_wifi_to_state(&creds, &mut fresh);
        assert_eq!(wifi_creds_from_state(&fresh), creds);
        assert_eq!(fresh.wifi.edit[0], "HomeWiFi");
        assert_eq!(fresh.wifi.password_display(), "********");
    }

    #[test]
    fn eth_apply_mirrors_edit_buffers() {
        let mut s = m::SystemState::empty();
        let net = NetworkSettings {
            dhcp: false,
            ip: [10, 0, 0, 50],
            mask: [255, 255, 0, 0],
            gateway: [10, 0, 0, 1],
            dns: [10, 0, 0, 2],
        };
        apply_eth_to_state(&net, &mut s);
        assert_eq!(s.net, net);
        assert_eq!(
            s.net_edit,
            ["10.0.0.50", "255.255.0.0", "10.0.0.1", "10.0.0.2"]
        );
    }

    #[test]
    fn ota_host_apply_arms_only_when_valid() {
        let mut s = m::SystemState::empty();
        apply_ota_host_to_state("192.168.1.10", &mut s);
        assert_eq!(s.ota.host, "192.168.1.10");
        assert_eq!(s.ota.edit, "192.168.1.10");
        assert_eq!(s.ota.status, m::ota::OtaState::Idle);

        let mut s = m::SystemState::empty();
        let before = s.ota.status.clone();
        apply_ota_host_to_state("", &mut s);
        assert!(s.ota.host.is_empty());
        assert_eq!(s.ota.status, before);
    }
}
