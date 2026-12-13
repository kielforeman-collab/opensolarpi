//! Wi-Fi station for the S3 CrowPanel — client only, never an AP.
//!
//! The P4 variants (slint/agc) have no Wi-Fi radio and are
//! Ethernet-only (see `eth`); the CrowPanel joins the house network
//! as a station so MQTT/OTA can reach the Pi daemon. There is
//! deliberately **no access-point mode** here: the configuration is
//! always `Configuration::Client`, and the CrowPanel sdkconfig also
//! compiles SoftAP support out (`CONFIG_ESP_WIFI_SOFTAP_SUPPORT=n`).
//!
//! Credentials come from the panel's own settings (NVS namespace
//! `osp32`, keys `wifi_en`/`wifi_ssid`/`wifi_pass` — see
//! `netsettings`), edited on the settings screen
//! (`WifiPanelSettings` in the model). ESP-IDF's own Wi-Fi NVS
//! storage is off: `EspWifi::new` is given no NVS partition, which
//! sets `nvs_enable = 0` in the driver init, so the IDF never
//! persists credentials behind our back. The password is never
//! logged (and `WifiCreds`' `Debug` redacts it).
//!
//! The pure half (credentials validation, auth-method choice,
//! status) is host-tested. The transport half is a dedicated thread
//! owning `BlockingWifi<EspWifi>`, mirroring `mqtt::spawn`: it idles
//! while Wi-Fi is disabled or unconfigured, connects when enabled,
//! and reconnects with backoff (`mqtt::backoff_ms`) when the link
//! drops or the settings change — so enabling Wi-Fi or fixing a
//! password in the UI needs no reboot. Nothing here can block the
//! UI/render loop.
//!
//! UNVERIFIED on hardware: no CrowPanel was available when this
//! landed. Host tests are the bar so far; the ESP-target build and
//! a live association still need the desktop + panel.

use core::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// Idle re-check cadence while disabled/unconfigured, matching the
/// MQTT thread's idle loop.
pub const IDLE_RECHECK_MS: u64 = 2_000;
/// Connected-monitor cadence: settings-change and link-drop checks.
pub const MONITOR_INTERVAL_MS: u64 = 1_000;

/// Wi-Fi credentials from the panel settings. Disabled by default
/// with an empty SSID: a panel that was never configured makes no
/// connection attempts (and never starts the radio) at all.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct WifiCreds {
    pub enabled: bool,
    pub ssid: String,
    /// Empty = open network.
    pub password: String,
}

// Manual Debug: the password must never reach a log line, even via
// a stray `{:?}` on the whole struct.
impl core::fmt::Debug for WifiCreds {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WifiCreds")
            .field("enabled", &self.enabled)
            .field("ssid", &self.ssid)
            .field(
                "password",
                &if self.password.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .finish()
    }
}

impl WifiCreds {
    /// Why these credentials cannot connect, or `None` if they can.
    /// Checked before the radio is touched so a bad NVS value fails
    /// safe and silent-ish (one log line) instead of
    /// reconnect-looping forever. Mirrors the model editor's rules:
    /// SSID 1-32 printable ASCII, password empty (open) or 8-63
    /// printable ASCII.
    pub fn validate(&self) -> Option<&'static str> {
        if !self.enabled {
            return Some("disabled");
        }
        if self.ssid.is_empty() {
            return Some("no SSID configured");
        }
        if self.ssid.len() > 32 || !self.ssid.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Some("SSID must be at most 32 printable characters");
        }
        if !self.password.is_empty()
            && (!(8..=63).contains(&self.password.len())
                || !self.password.bytes().all(|b| (0x20..=0x7e).contains(&b)))
        {
            return Some("password must be 8-63 printable characters, or empty for open");
        }
        None
    }

    /// The auth mode to request for these credentials.
    pub fn auth(&self) -> WifiAuth {
        auth_for_password(&self.password)
    }
}

/// Auth mode requested from the AP. Pure-logic mirror of the
/// `embedded_svc::wifi::AuthMethod` the transport maps it to, so
/// the choice is host-testable without ESP-IDF types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiAuth {
    /// Open network (empty password).
    Open,
    /// WPA2/WPA3 personal (transition mode): joins WPA2-only,
    /// WPA3-only and mixed APs with the same passphrase. PMF is
    /// advertised capable-but-not-required, which WPA3 needs and
    /// WPA2 tolerates.
    Wpa2Wpa3Personal,
}

/// Empty password = open network; anything else is WPA2/WPA3
/// personal. (WEP/WPA1 are deliberately not offered.)
pub fn auth_for_password(password: &str) -> WifiAuth {
    if password.is_empty() {
        WifiAuth::Open
    } else {
        WifiAuth::Wpa2Wpa3Personal
    }
}

/// Connection state shared with the variant (for a settings/status
/// line). The Wi-Fi thread writes, anyone may read.
#[derive(Debug, Default)]
pub struct WifiStatus {
    /// 0 = off (disabled/unconfigured), 1 = connecting (including
    /// reconnect backoff), 2 = connected with an IP.
    state: AtomicU8,
    ip: Mutex<Option<[u8; 4]>>,
}

impl WifiStatus {
    pub fn state(&self) -> u8 {
        self.state.load(Ordering::Relaxed)
    }

    /// Current IPv4 address while connected, `None` otherwise.
    pub fn ip(&self) -> Option<[u8; 4]> {
        *self.ip.lock().unwrap()
    }

    pub fn state_label(&self) -> &'static str {
        match self.state() {
            1 => "connecting",
            2 => "connected",
            _ => "off",
        }
    }

    // Written only by the transport thread (Xtensa/ESP-IDF); the
    // host build sees them only from tests.
    #[cfg_attr(
        not(all(target_os = "espidf", target_arch = "xtensa")),
        allow(dead_code)
    )]
    fn set_state(&self, state: u8) {
        self.state.store(state, Ordering::Relaxed);
    }

    #[cfg_attr(
        not(all(target_os = "espidf", target_arch = "xtensa")),
        allow(dead_code)
    )]
    fn set_ip(&self, ip: Option<[u8; 4]>) {
        *self.ip.lock().unwrap() = ip;
    }
}

// The transport exists only where the radio does: the S3 is Xtensa,
// the P4 (RISC-V) has no Wi-Fi peripheral and esp-idf-hal omits the
// `WifiModemPeripheral` trait there entirely.
#[cfg(all(target_os = "espidf", target_arch = "xtensa"))]
mod transport {
    use super::*;
    use esp_idf_hal::modem::WifiModemPeripheral;
    use esp_idf_svc::eventloop::EspSystemEventLoop;
    use esp_idf_svc::wifi::{
        AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi, PmfConfiguration,
    };
    use std::sync::Arc;
    use std::time::Duration;

    /// Spawn the Wi-Fi station thread. `modem` is the variant's
    /// modem peripheral (`peripherals.modem`); the thread owns it
    /// and the `BlockingWifi<EspWifi>` built on it for its whole
    /// life. `settings` is re-read while idle (every
    /// [`IDLE_RECHECK_MS`]), before every connect attempt, and once
    /// per [`MONITOR_INTERVAL_MS`] while connected, so
    /// settings-screen changes apply without a reboot (a changed
    /// config disconnects and reconnects with the new values;
    /// disabling stops the radio). It must be cheap and
    /// non-blocking (lock, copy, unlock) — it runs on this thread,
    /// never the UI thread. Returns `false` only when the thread
    /// itself cannot spawn; driver-init failure inside the thread
    /// is logged and leaves `status` at "off".
    ///
    /// Station only: the configuration is always
    /// `Configuration::Client`. No AP mode is ever configured.
    pub fn spawn<M>(
        modem: M,
        sysloop: EspSystemEventLoop,
        settings: impl Fn() -> WifiCreds + Send + 'static,
        status: Arc<WifiStatus>,
    ) -> bool
    where
        M: WifiModemPeripheral + Send + 'static,
    {
        let spawned = std::thread::Builder::new()
            .name("wifi".into())
            // IDF Wi-Fi calls + config structs on this stack;
            // 8 KB (the MQTT thread's size) is not much headroom.
            .stack_size(16384)
            .spawn(move || run(modem, sysloop, settings, status));
        match spawned {
            Ok(_) => true,
            Err(e) => {
                log::error!("wifi: thread spawn failed: {e}");
                false
            }
        }
    }

    fn run<M>(
        modem: M,
        sysloop: EspSystemEventLoop,
        settings_fn: impl Fn() -> WifiCreds,
        status: Arc<WifiStatus>,
    ) where
        M: WifiModemPeripheral + 'static,
    {
        // No NVS partition: credentials live in our own settings,
        // and passing None keeps the IDF driver's NVS storage off
        // (nvs_enable = 0) so it never persists them itself.
        let esp_wifi = match EspWifi::new(modem, sysloop.clone(), None) {
            Ok(w) => w,
            Err(e) => {
                log::error!("wifi: driver init failed ({e:?}) — Wi-Fi unavailable");
                status.set_state(0);
                status.set_ip(None);
                return;
            }
        };
        let mut wifi = match BlockingWifi::wrap(esp_wifi, sysloop) {
            Ok(w) => w,
            Err(e) => {
                log::error!("wifi: wrap failed ({e:?}) — Wi-Fi unavailable");
                status.set_state(0);
                status.set_ip(None);
                return;
            }
        };

        let mut attempt: u32 = 0;
        loop {
            // Fresh settings per attempt: UI changes apply on reconnect.
            let creds = settings_fn();
            if let Some(why) = creds.validate() {
                // Disabled/unconfigured/invalid: radio stopped, idle.
                stop_quietly(&mut wifi);
                status.set_state(0);
                status.set_ip(None);
                log::debug!("wifi: idle ({why})");
                attempt = 0;
                std::thread::sleep(Duration::from_millis(IDLE_RECHECK_MS));
                continue;
            }

            status.set_state(1);
            status.set_ip(None);
            match connect(&mut wifi, &creds) {
                Ok(ip) => {
                    attempt = 0;
                    status.set_ip(ip);
                    status.set_state(2);
                    log::info!(
                        "wifi: connected to {:?} ({})",
                        creds.ssid,
                        ip.map(open_solar_esp32_model::fmt_ip)
                            .unwrap_or_else(|| "no IP yet".to_string())
                    );
                    // Monitor until the settings change or the link
                    // drops; either way the outer loop re-reads the
                    // settings and reconnects (or idles) from there.
                    loop {
                        std::thread::sleep(Duration::from_millis(MONITOR_INTERVAL_MS));
                        if settings_fn() != creds {
                            log::info!("wifi: settings changed — reconnecting");
                            break;
                        }
                        match wifi.is_connected() {
                            Ok(true) => {
                                // DHCP renewal can move the address.
                                status.set_ip(current_ip(&wifi));
                            }
                            Ok(false) => {
                                log::warn!("wifi: link dropped");
                                break;
                            }
                            Err(e) => {
                                log::warn!("wifi: link check failed ({e:?})");
                                break;
                            }
                        }
                    }
                    disconnect_quietly(&mut wifi);
                    status.set_state(1);
                    status.set_ip(None);
                    // A settings change reconnects at once; a dropped
                    // link goes through the backoff below only when
                    // the settings are unchanged (the outer loop
                    // re-validates first, so disabling never waits).
                    if settings_fn() != creds {
                        attempt = 0;
                        continue;
                    }
                }
                Err(e) => {
                    log::warn!("wifi: connect to {:?} failed ({e})", creds.ssid);
                    disconnect_quietly(&mut wifi);
                    stop_quietly(&mut wifi);
                    status.set_state(1);
                    status.set_ip(None);
                    if settings_fn() != creds {
                        attempt = 0;
                        continue;
                    }
                }
            }

            let wait = crate::mqtt::backoff_ms(attempt);
            attempt = attempt.saturating_add(1);
            log::info!("wifi: retrying in {} ms", wait);
            std::thread::sleep(Duration::from_millis(wait));
        }
    }

    /// Configure (station only), start, associate, wait for the
    /// netif/IP. `BlockingWifi::connect` and `wait_netif_up` each
    /// carry esp-idf-svc's internal 15 s timeout, so a wrong
    /// password or absent AP fails in bounded time and the caller
    /// backs off. Never logs the password.
    fn connect(
        wifi: &mut BlockingWifi<EspWifi<'static>>,
        creds: &WifiCreds,
    ) -> Result<Option<[u8; 4]>, String> {
        // Reconfiguring a running driver is not reliable; the
        // caller leaves it stopped/disconnected, but be defensive.
        disconnect_quietly(wifi);
        stop_quietly(wifi);

        let (auth_method, pmf_cfg) = match creds.auth() {
            WifiAuth::Open => (AuthMethod::None, PmfConfiguration::NotCapable),
            // WPA3 association needs PMF advertised capable;
            // required = false keeps WPA2-only APs joinable.
            WifiAuth::Wpa2Wpa3Personal => (
                AuthMethod::WPA2WPA3Personal,
                PmfConfiguration::Capable { required: false },
            ),
        };
        // Built mutably from Default so the heapless SSID/password
        // fields need no direct heapless dependency here. Lengths
        // are validated (SSID <= 32, password <= 63), so push_str
        // cannot overflow; report rather than panic if it ever did.
        let mut conf = ClientConfiguration {
            auth_method,
            pmf_cfg,
            ..Default::default()
        };
        conf.ssid
            .push_str(&creds.ssid)
            .map_err(|_| "SSID too long".to_string())?;
        conf.password
            .push_str(&creds.password)
            .map_err(|_| "password too long".to_string())?;
        wifi.set_configuration(&Configuration::Client(conf))
            .map_err(|e| format!("set_configuration: {e:?}"))?;
        wifi.start().map_err(|e| format!("start: {e:?}"))?;
        wifi.connect().map_err(|e| format!("connect: {e:?}"))?;
        wifi.wait_netif_up()
            .map_err(|e| format!("wait_netif_up: {e:?}"))?;
        Ok(current_ip(wifi))
    }

    fn current_ip(wifi: &BlockingWifi<EspWifi<'static>>) -> Option<[u8; 4]> {
        wifi.wifi()
            .sta_netif()
            .get_ip_info()
            .ok()
            .map(|info| info.ip.octets())
            .filter(|ip| *ip != [0, 0, 0, 0])
    }

    fn disconnect_quietly(wifi: &mut BlockingWifi<EspWifi<'static>>) {
        if matches!(wifi.is_connected(), Ok(true)) {
            if let Err(e) = wifi.disconnect() {
                log::debug!("wifi: disconnect: {e:?}");
            }
        }
    }

    fn stop_quietly(wifi: &mut BlockingWifi<EspWifi<'static>>) {
        if matches!(wifi.is_started(), Ok(true)) {
            if let Err(e) = wifi.stop() {
                log::debug!("wifi: stop: {e:?}");
            }
        }
    }
}

#[cfg(all(target_os = "espidf", target_arch = "xtensa"))]
pub use transport::spawn;

#[cfg(test)]
mod tests {
    use super::*;

    fn creds(ssid: &str, password: &str) -> WifiCreds {
        WifiCreds {
            enabled: true,
            ssid: ssid.into(),
            password: password.into(),
        }
    }

    #[test]
    fn defaults_are_disabled_and_safe() {
        let c = WifiCreds::default();
        assert_eq!(c.validate(), Some("disabled"));
        assert_eq!(c.auth(), WifiAuth::Open);
    }

    #[test]
    fn validation_mirrors_editor_rules() {
        assert_eq!(creds("HomeWiFi", "correct horse").validate(), None);
        // Empty password = open network, allowed.
        assert_eq!(creds("CafeWiFi", "").validate(), None);
        assert!(creds("", "correct horse").validate().is_some());
        assert!(creds(&"x".repeat(33), "correct horse").validate().is_some());
        assert_eq!(creds(&"x".repeat(32), "12345678").validate(), None);
        // WPA passphrase bounds: 8..=63.
        assert!(creds("HomeWiFi", "1234567").validate().is_some());
        assert_eq!(creds("HomeWiFi", &"p".repeat(63)).validate(), None);
        assert!(creds("HomeWiFi", &"p".repeat(64)).validate().is_some());
        // Non-printable / non-ASCII rejected in both fields.
        assert!(creds("Home\tWiFi", "correct horse").validate().is_some());
        assert!(creds("HomeWiFi", "pässword123").validate().is_some());
        // Spaces are significant and allowed.
        assert_eq!(
            creds("My Home WiFi", "correct horse battery").validate(),
            None
        );
    }

    #[test]
    fn auth_choice_open_vs_wpa2_wpa3() {
        assert_eq!(auth_for_password(""), WifiAuth::Open);
        assert_eq!(auth_for_password("12345678"), WifiAuth::Wpa2Wpa3Personal);
        assert_eq!(creds("CafeWiFi", "").auth(), WifiAuth::Open);
        assert_eq!(
            creds("HomeWiFi", "correct horse").auth(),
            WifiAuth::Wpa2Wpa3Personal
        );
    }

    #[test]
    fn debug_never_shows_password() {
        let shown = format!("{:?}", creds("HomeWiFi", "correct horse"));
        assert!(shown.contains("HomeWiFi"));
        assert!(!shown.contains("correct horse"));
        assert!(shown.contains("<redacted>"));
        let shown = format!("{:?}", creds("CafeWiFi", ""));
        assert!(shown.contains("<empty>"));
    }

    #[test]
    fn status_defaults_off_and_round_trips() {
        let s = WifiStatus::default();
        assert_eq!(s.state(), 0);
        assert_eq!(s.state_label(), "off");
        assert_eq!(s.ip(), None);
        s.set_state(1);
        assert_eq!(s.state_label(), "connecting");
        s.set_state(2);
        s.set_ip(Some([192, 168, 1, 142]));
        assert_eq!(s.state(), 2);
        assert_eq!(s.state_label(), "connected");
        assert_eq!(s.ip(), Some([192, 168, 1, 142]));
    }
}
