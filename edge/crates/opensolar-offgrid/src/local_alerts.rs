use anyhow::Result;
use chrono::{DateTime, Utc};
use opensolar_core::LocalAlertingConfig;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeaconMode {
    Normal,
    Warning,
    Critical,
    Silenced,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAlertLogEntry {
    pub timestamp: DateTime<Utc>,
    pub channel: String, // "meshtastic_lora" | "usb_gsm_sms" | "cabin_beacon"
    pub severity: String,
    pub message: String,
    pub delivered_live: bool,
    /// Honest dispatch outcome (audit 1.10): `"delivered"` only when a
    /// transport actually carried the alert; `"not_dispatched"` when
    /// nothing was sent (unimplemented SMS path, disabled/failed
    /// beacon, unreachable Meshtastic node). Never fabricated.
    #[serde(default = "default_dispatch_status")]
    pub dispatch_status: String,
    pub detail: String,
}

fn default_dispatch_status() -> String {
    "not_dispatched".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAlertingStatus {
    pub meshtastic_enabled: bool,
    pub meshtastic_endpoint: String,
    pub meshtastic_channel: u8,
    pub sms_modem_enabled: bool,
    pub sms_modem_port: String,
    pub sms_recipient_e164: Option<String>,
    pub cabin_beacon_mode: BeaconMode,
    pub cabin_beacon_gpio_pin: u8,
    /// Whether the last GPIO drive of the beacon pin succeeded.
    /// False on first boot / never driven, and false on any host with
    /// no GPIO hardware (VM, `gpioset` + sysfs both absent) — the
    /// announce is then recorded as not delivered, never faked live.
    pub cabin_beacon_gpio_ok: bool,
    pub recent_dispatches: Vec<LocalAlertLogEntry>,
}

/// Manages zero-internet off-grid alert transports:
/// 1. Meshtastic / LoRa 915/868MHz mesh broadcast
/// 2. USB Cellular GSM Modem (`AT+CMGS`) SMS fallback
/// 3. Local Raspberry Pi GPIO Cabin Beacon (LED / audible buzzer with silence button)
///
/// The beacon announce is REAL, not in-memory-only: `dispatch` drives the
/// configured GPIO pin through the shared `crate::ags::dispatch_gpio_pin`
/// abstraction (libgpiod `gpioset`, sysfs fallback) and `tick_beacon` —
/// called once per daemon poll tick — keeps the pattern alive
/// (critical = steady on, warning = ~2 s blink at the poll cadence,
/// normal/silenced = off). `delivered_live` on a beacon record is the
/// actual GPIO drive result, so a host with no GPIO hardware reports
/// the announce as undelivered instead of pretending it sounded.
#[derive(Debug, Clone)]
pub struct LocalAlertManager {
    pub beacon_mode: BeaconMode,
    pub history: VecDeque<LocalAlertLogEntry>,
    /// Last commanded beacon pin level (what we asked the pin to be).
    beacon_pin_level: bool,
    /// When the warning blink last toggled; `None` until the first tick.
    beacon_last_toggle: Option<Instant>,
    /// Whether the last GPIO drive succeeded.
    beacon_gpio_ok: bool,
}

impl Default for LocalAlertManager {
    fn default() -> Self {
        Self {
            beacon_mode: BeaconMode::Normal,
            history: VecDeque::with_capacity(24),
            beacon_pin_level: false,
            beacon_last_toggle: None,
            beacon_gpio_ok: false,
        }
    }
}

/// Builds standard GSM 07.05 AT text-mode commands for USB LTE/GSM modems (SIM7600, Quectel EC25).
pub fn build_gsm_sms_at_commands(phone_e164: &str, text: &str) -> Result<Vec<String>> {
    let cleaned = phone_e164.trim();
    if !cleaned.starts_with('+')
        || cleaned.len() < 8
        || !cleaned[1..].chars().all(|c| c.is_ascii_digit())
    {
        anyhow::bail!("Recipient phone must be valid E.164 format (e.g. +15551234567)");
    }
    let truncated: String = text.chars().take(160).collect();
    Ok(vec![
        "AT\r\n".into(),
        "AT+CMGF=1\r\n".into(),
        format!("AT+CMGS=\"{cleaned}\"\r\n"),
        format!("{truncated}\x1A"),
    ])
}

impl LocalAlertManager {
    /// Drive the beacon pin to `level` through the shared GPIO
    /// abstraction and remember the commanded level + drive result.
    /// Returns whether the drive actually reached hardware.
    fn drive_beacon_pin(&mut self, pin: u8, level: bool) -> bool {
        let ok = crate::ags::dispatch_gpio_pin(&pin.to_string(), level);
        self.beacon_pin_level = level;
        self.beacon_gpio_ok = ok;
        ok
    }

    /// Current commanded beacon pin level (for tests / status).
    pub fn beacon_pin_level(&self) -> bool {
        self.beacon_pin_level
    }

    /// Keep the beacon pattern alive. Called once per daemon poll tick
    /// (see `spawn_poller`): critical holds the pin high, warning
    /// toggles it at most once per second (so ~2 s on/off at the
    /// default 2 s poll cadence), normal/silenced holds it low, and a
    /// disabled beacon is never driven. The pin is only written when
    /// the target level changed, so a steady state costs no GPIO
    /// traffic. `now` is a parameter (not `Instant::now()`) so tests
    /// can step the blink clock.
    pub fn tick_beacon(&mut self, cfg: &LocalAlertingConfig, now: Instant) {
        if let Some((pin, level)) = self.beacon_tick_target(cfg, now) {
            let ok = crate::ags::dispatch_gpio_pin(&pin.to_string(), level);
            self.note_beacon_drive(level, ok);
        }
    }

    /// Phase 1.2 (audit 2.1): compute the beacon tick's target level
    /// WITHOUT driving GPIO, so async callers can drop the manager
    /// lock, drive the pin on the blocking pool, then report back
    /// via [`Self::note_beacon_drive`]. Returns `(pin, level)` when
    /// a drive is needed.
    pub fn beacon_tick_target(
        &mut self,
        cfg: &LocalAlertingConfig,
        now: Instant,
    ) -> Option<(u8, bool)> {
        if !cfg.cabin_beacon_enabled {
            return self
                .beacon_pin_level
                .then_some((cfg.cabin_beacon_gpio_pin, false));
        }
        let target = match self.beacon_mode {
            BeaconMode::Critical => true,
            BeaconMode::Warning => {
                let due = self
                    .beacon_last_toggle
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1));
                if due {
                    self.beacon_last_toggle = Some(now);
                    !self.beacon_pin_level
                } else {
                    self.beacon_pin_level
                }
            }
            BeaconMode::Normal | BeaconMode::Silenced => false,
        };
        (target != self.beacon_pin_level).then_some((cfg.cabin_beacon_gpio_pin, target))
    }

    /// Record the outcome of an off-lock beacon GPIO drive.
    pub fn note_beacon_drive(&mut self, level: bool, ok: bool) {
        self.beacon_pin_level = level;
        self.beacon_gpio_ok = ok;
    }

    pub fn silence_beacon(&mut self, pin: u8) -> String {
        // Silence is immediate: drop the pin now, don't wait for the
        // next poll tick. A failed drive is recorded honestly.
        let driven = if self.begin_silence() {
            self.drive_beacon_pin(pin, false)
        } else {
            true
        };
        self.finish_silence(driven)
    }

    /// Phase 1.2: mark silenced; returns whether the pin still needs
    /// an (off-lock) drive low. Pair with [`Self::finish_silence`].
    pub fn begin_silence(&mut self) -> bool {
        self.beacon_mode = BeaconMode::Silenced;
        self.beacon_pin_level
    }

    /// Record the silence outcome after the pin drive.
    pub fn finish_silence(&mut self, driven: bool) -> String {
        let detail = if driven {
            "GPIO buzzer muted until next critical edge".to_string()
        } else {
            "GPIO buzzer mute requested but the pin drive failed (no GPIO hardware?) — mode is Silenced, pin state unconfirmed".to_string()
        };
        self.record(
            "cabin_beacon",
            "info",
            "Cabin audible beacon silenced by operator",
            driven,
            detail,
        );
        "Cabin beacon silenced.".into()
    }

    pub fn set_beacon_severity(&mut self, severity: &str) {
        match severity {
            "critical" => self.beacon_mode = BeaconMode::Critical,
            "warning" if self.beacon_mode != BeaconMode::Critical => {
                self.beacon_mode = BeaconMode::Warning
            }
            "normal" => self.beacon_mode = BeaconMode::Normal,
            _ => {}
        }
    }

    fn record(
        &mut self,
        channel: &str,
        severity: &str,
        message: &str,
        delivered_live: bool,
        detail: impl Into<String>,
    ) {
        self.record_dispatch(channel, severity, message, delivered_live, detail.into());
    }

    /// Phase 1.2: record a dispatch whose transport ran WITHOUT the
    /// manager lock held (Meshtastic HTTP / GPIO drive), returning
    /// the stored entry.
    pub fn record_dispatch(
        &mut self,
        channel: &str,
        severity: &str,
        message: &str,
        delivered_live: bool,
        detail: String,
    ) -> LocalAlertLogEntry {
        if self.history.len() >= 20 {
            self.history.pop_back();
        }
        self.history.push_front(LocalAlertLogEntry {
            timestamp: Utc::now(),
            channel: channel.into(),
            severity: severity.into(),
            message: message.into(),
            delivered_live,
            dispatch_status: if delivered_live {
                "delivered".into()
            } else {
                "not_dispatched".into()
            },
            detail,
        });
        self.history.front().cloned().unwrap()
    }

    pub fn status(&self, cfg: &LocalAlertingConfig) -> LocalAlertingStatus {
        LocalAlertingStatus {
            meshtastic_enabled: cfg.meshtastic_enabled,
            meshtastic_endpoint: cfg.meshtastic_endpoint.clone(),
            meshtastic_channel: cfg.meshtastic_channel,
            sms_modem_enabled: cfg.sms_modem_enabled,
            sms_modem_port: cfg.sms_modem_port.clone(),
            sms_recipient_e164: cfg.sms_recipient_e164.clone(),
            cabin_beacon_mode: self.beacon_mode,
            cabin_beacon_gpio_pin: cfg.cabin_beacon_gpio_pin,
            cabin_beacon_gpio_ok: self.beacon_gpio_ok,
            recent_dispatches: self.history.iter().cloned().collect(),
        }
    }

    /// Synchronous cabin-beacon announce (the async `dispatch` wrapper
    /// delegates here). Drives the GPIO pin now and records the actual
    /// drive result — never claims the beacon sounded when it didn't.
    pub fn dispatch_beacon(
        &mut self,
        cfg: &LocalAlertingConfig,
        severity: &str,
        message: &str,
    ) -> LocalAlertLogEntry {
        let plan = self.beacon_announce_plan(cfg, severity);
        let driven = plan.map(|(pin, level)| self.drive_beacon_pin(pin, level));
        self.finish_beacon_announce(cfg, severity, message, driven)
    }

    /// Phase 1.2: set beacon severity and compute the announce drive
    /// WITHOUT touching GPIO, so async callers drive off-lock.
    /// `None` = beacon disabled, nothing to drive.
    pub fn beacon_announce_plan(
        &mut self,
        cfg: &LocalAlertingConfig,
        severity: &str,
    ) -> Option<(u8, bool)> {
        self.set_beacon_severity(severity);
        if !cfg.cabin_beacon_enabled {
            return None;
        }
        // Announce NOW (don't wait for the next poll tick): critical
        // holds the pin high, warning starts the blink on, normal
        // drops it. The tick keeps the pattern alive afterwards.
        let level = matches!(self.beacon_mode, BeaconMode::Critical | BeaconMode::Warning);
        if level {
            self.beacon_last_toggle = Some(Instant::now());
        }
        Some((cfg.cabin_beacon_gpio_pin, level))
    }

    /// Record the announce after its (possibly off-lock) GPIO drive.
    /// `driven: None` means the beacon is disabled in config.
    pub fn finish_beacon_announce(
        &mut self,
        cfg: &LocalAlertingConfig,
        severity: &str,
        message: &str,
        driven: Option<bool>,
    ) -> LocalAlertLogEntry {
        let pin = cfg.cabin_beacon_gpio_pin;
        let (delivered, detail) = match driven {
            None => (
                false,
                format!("Cabin beacon disabled in config — GPIO {pin} not driven ({severity})"),
            ),
            Some(ok) => {
                // Sync path already noted the drive via
                // drive_beacon_pin; off-lock callers rely on this.
                self.beacon_gpio_ok = ok;
                (
                    ok,
                    format!(
                        "Cabin beacon GPIO {pin} -> {:?} ({severity}) — GPIO drive {}",
                        self.beacon_mode,
                        if ok {
                            "succeeded"
                        } else {
                            "FAILED (no GPIO hardware on this host?)"
                        }
                    ),
                )
            }
        };
        self.record_dispatch("cabin_beacon", severity, message, delivered, detail)
    }

    /// Dispatches a zero-internet alert across Meshtastic LoRa, GSM SMS, and/or Cabin Beacon.
    pub async fn dispatch(
        &mut self,
        cfg: &LocalAlertingConfig,
        channel: &str,
        severity: &str,
        message: &str,
    ) -> Result<LocalAlertLogEntry> {
        let now = Utc::now();
        match channel {
            "meshtastic_lora" => {
                let (delivered, detail) = dispatch_meshtastic(cfg, severity, message).await;
                self.record("meshtastic_lora", severity, message, delivered, detail);
            }
            "usb_gsm_sms" => {
                // Audit 1.10: no serial modem is ever opened here, so
                // NOTHING is dispatched — port presence is not
                // delivery. Report not_dispatched honestly until a
                // real AT+CMGS exchange (with modem OK/+CMGS ack)
                // exists.
                let phone = cfg.sms_recipient_e164.as_deref().unwrap_or("+15550001234");
                let cmds = build_gsm_sms_at_commands(phone, message)?;
                let port_present = std::path::Path::new(&cfg.sms_modem_port).exists();
                let detail = format!(
                    "not_dispatched: SMS transport not implemented — validated {} AT+CMGS commands for {phone}, modem {} {}, no message sent",
                    cmds.len(),
                    cfg.sms_modem_port,
                    if port_present { "present" } else { "not attached" }
                );
                self.record("usb_gsm_sms", severity, message, false, detail);
            }
            "cabin_beacon" => {
                self.dispatch_beacon(cfg, severity, message);
            }
            other => anyhow::bail!("Unsupported local alert channel `{other}`"),
        }

        Ok(self.history.front().cloned().unwrap_or(LocalAlertLogEntry {
            timestamp: now,
            channel: channel.into(),
            severity: severity.into(),
            message: message.into(),
            delivered_live: false,
            dispatch_status: "not_dispatched".into(),
            detail: "Recorded".into(),
        }))
    }
}

/// Phase 1.2 (audit 2.1): Meshtastic HTTP dispatch with NO manager
/// lock held — callers run this first, then record the outcome via
/// [`LocalAlertManager::record_dispatch`]. Returns
/// `(delivered_live, detail)`; delivery is claimed only on HTTP
/// success from the node.
pub async fn dispatch_meshtastic(
    cfg: &LocalAlertingConfig,
    severity: &str,
    message: &str,
) -> (bool, String) {
    let mut delivered = false;
    let mut detail = format!(
        "Formatted LoRa ch{} packet ({} bytes) for {}",
        cfg.meshtastic_channel,
        message.len(),
        cfg.meshtastic_endpoint
    );
    if cfg.meshtastic_endpoint.starts_with("http://")
        || cfg.meshtastic_endpoint.starts_with("https://")
    {
        let client = crate::shared_http_client();
        let url = format!(
            "{}/json/send",
            cfg.meshtastic_endpoint.trim_end_matches('/')
        );
        let payload = serde_json::json!({
            "channel": cfg.meshtastic_channel,
            "text": format!("[OpenSolarPi/{}] {}", severity.to_uppercase(), message),
        });
        if let Ok(resp) = client
            .post(&url)
            .timeout(crate::LAN_TIMEOUT)
            .json(&payload)
            .send()
            .await
        {
            if resp.status().is_success() {
                delivered = true;
                detail = format!("Delivered to Meshtastic node at {url}");
            }
        }
    }
    (delivered, detail)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test setup mutates Default configs
mod tests {
    use super::*;

    #[test]
    fn gsm_at_commands_and_cabin_beacon_silence_work() {
        let cmds = build_gsm_sms_at_commands("+15551234567", "Battery SOC 14%!").unwrap();
        assert_eq!(cmds.len(), 4);
        assert!(cmds[2].contains("+15551234567"));
        assert!(cmds[3].ends_with('\x1A'));

        assert!(build_gsm_sms_at_commands("invalid", "hi").is_err());

        let mut mgr = LocalAlertManager::default();
        mgr.set_beacon_severity("critical");
        assert_eq!(mgr.beacon_mode, BeaconMode::Critical);
        mgr.silence_beacon(17);
        assert_eq!(mgr.beacon_mode, BeaconMode::Silenced);
    }

    fn beacon_cfg(enabled: bool) -> LocalAlertingConfig {
        let mut cfg = LocalAlertingConfig::default();
        cfg.cabin_beacon_enabled = enabled;
        cfg.cabin_beacon_gpio_pin = 17;
        cfg
    }

    #[test]
    fn cabin_beacon_dispatch_drives_gpio_and_reports_honestly_without_hardware() {
        // This VM / CI host has no gpiochip0 and no /sys/class/gpio, so
        // the drive must fail — and the record must say so, never claim
        // the beacon sounded.
        let cfg = beacon_cfg(true);
        let mut mgr = LocalAlertManager::default();
        let entry = mgr.dispatch_beacon(&cfg, "critical", "Battery critical");
        assert_eq!(mgr.beacon_mode, BeaconMode::Critical);
        assert!(mgr.beacon_pin_level());
        assert!(!entry.delivered_live);
        assert!(entry.detail.contains("FAILED"), "detail: {}", entry.detail);
        assert!(!mgr.status(&cfg).cabin_beacon_gpio_ok);
    }

    #[test]
    fn cabin_beacon_dispatch_when_disabled_drives_nothing() {
        let cfg = beacon_cfg(false);
        let mut mgr = LocalAlertManager::default();
        let entry = mgr.dispatch_beacon(&cfg, "critical", "Battery critical");
        assert_eq!(mgr.beacon_mode, BeaconMode::Critical);
        assert!(!mgr.beacon_pin_level());
        assert!(!entry.delivered_live);
        assert!(
            entry.detail.contains("disabled"),
            "detail: {}",
            entry.detail
        );
    }

    #[test]
    fn beacon_tick_blinks_warning_holds_critical_and_silence_drops_pin() {
        let cfg = beacon_cfg(true);
        let mut mgr = LocalAlertManager::default();
        let t0 = Instant::now();

        mgr.set_beacon_severity("warning");
        mgr.tick_beacon(&cfg, t0);
        assert!(mgr.beacon_pin_level(), "warning starts the blink ON");
        mgr.tick_beacon(&cfg, t0 + Duration::from_millis(500));
        assert!(mgr.beacon_pin_level(), "no toggle before 1 s");
        mgr.tick_beacon(&cfg, t0 + Duration::from_secs(2));
        assert!(!mgr.beacon_pin_level(), "warning toggles OFF after 1 s");
        mgr.tick_beacon(&cfg, t0 + Duration::from_secs(4));
        assert!(mgr.beacon_pin_level(), "warning toggles back ON");

        mgr.set_beacon_severity("critical");
        mgr.tick_beacon(&cfg, t0 + Duration::from_secs(5));
        assert!(mgr.beacon_pin_level(), "critical holds the pin high");
        mgr.tick_beacon(&cfg, t0 + Duration::from_secs(9));
        assert!(mgr.beacon_pin_level(), "critical never blinks off");

        mgr.silence_beacon(17);
        assert_eq!(mgr.beacon_mode, BeaconMode::Silenced);
        assert!(!mgr.beacon_pin_level(), "silence drops the pin immediately");
        mgr.tick_beacon(&cfg, t0 + Duration::from_secs(10));
        assert!(!mgr.beacon_pin_level(), "silenced stays off");
    }

    #[test]
    fn beacon_tick_never_drives_when_disabled() {
        let cfg = beacon_cfg(false);
        let mut mgr = LocalAlertManager::default();
        mgr.set_beacon_severity("critical");
        mgr.tick_beacon(&cfg, Instant::now());
        assert!(!mgr.beacon_pin_level());
    }
    #[tokio::test]
    async fn sms_dispatch_is_not_dispatched_even_when_port_exists() {
        // Audit 1.10 regression: /dev/null exists, but no modem is
        // opened, so delivered_live must stay false.
        let cfg = LocalAlertingConfig {
            sms_modem_port: "/dev/null".into(),
            sms_recipient_e164: Some("+15551234567".into()),
            ..Default::default()
        };
        let mut mgr = LocalAlertManager::default();
        let entry = mgr
            .dispatch(&cfg, "usb_gsm_sms", "critical", "Battery critical")
            .await
            .unwrap();
        assert!(!entry.delivered_live);
        assert_eq!(entry.dispatch_status, "not_dispatched");
        assert!(entry.detail.contains("not_dispatched"), "{}", entry.detail);
    }
}
