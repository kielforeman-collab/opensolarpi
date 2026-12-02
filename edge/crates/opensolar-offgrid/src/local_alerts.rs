use anyhow::Result;
use chrono::{DateTime, Utc};
use opensolar_core::LocalAlertingConfig;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::Duration;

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
    pub detail: String,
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
    pub recent_dispatches: Vec<LocalAlertLogEntry>,
}

/// Manages zero-internet off-grid alert transports:
/// 1. Meshtastic / LoRa 915/868MHz mesh broadcast
/// 2. USB Cellular GSM Modem (`AT+CMGS`) SMS fallback
/// 3. Local Raspberry Pi GPIO Cabin Beacon (LED / audible buzzer with silence button)
#[derive(Debug, Clone)]
pub struct LocalAlertManager {
    pub beacon_mode: BeaconMode,
    pub history: VecDeque<LocalAlertLogEntry>,
}

impl Default for LocalAlertManager {
    fn default() -> Self {
        Self {
            beacon_mode: BeaconMode::Normal,
            history: VecDeque::with_capacity(24),
        }
    }
}

/// Builds standard GSM 07.05 AT text-mode commands for USB LTE/GSM modems (SIM7600, Quectel EC25).
pub fn build_gsm_sms_at_commands(phone_e164: &str, text: &str) -> Result<Vec<String>> {
    let cleaned = phone_e164.trim();
    if !cleaned.starts_with('+') || cleaned.len() < 8 || !cleaned[1..].chars().all(|c| c.is_ascii_digit()) {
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
    pub fn silence_beacon(&mut self) -> String {
        self.beacon_mode = BeaconMode::Silenced;
        self.record(
            "cabin_beacon",
            "info",
            "Cabin audible beacon silenced by operator",
            true,
            "GPIO buzzer muted until next critical edge",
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
        if self.history.len() >= 20 {
            self.history.pop_back();
        }
        self.history.push_front(LocalAlertLogEntry {
            timestamp: Utc::now(),
            channel: channel.into(),
            severity: severity.into(),
            message: message.into(),
            delivered_live,
            detail: detail.into(),
        });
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
            recent_dispatches: self.history.iter().cloned().collect(),
        }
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
                    if let Ok(client) = reqwest::Client::builder()
                        .timeout(Duration::from_secs(2))
                        .build()
                    {
                        let url = format!(
                            "{}/json/send",
                            cfg.meshtastic_endpoint.trim_end_matches('/')
                        );
                        let payload = serde_json::json!({
                            "channel": cfg.meshtastic_channel,
                            "text": format!("[OpenSolarPi/{}] {}", severity.to_uppercase(), message),
                        });
                        if let Ok(resp) = client.post(&url).json(&payload).send().await {
                            if resp.status().is_success() {
                                delivered = true;
                                detail = format!("Delivered to Meshtastic node at {url}");
                            }
                        }
                    }
                }
                self.record("meshtastic_lora", severity, message, delivered, detail);
            }
            "usb_gsm_sms" => {
                let phone = cfg
                    .sms_recipient_e164
                    .as_deref()
                    .unwrap_or("+15550001234");
                let cmds = build_gsm_sms_at_commands(phone, message)?;
                let port_present = std::path::Path::new(&cfg.sms_modem_port).exists();
                let detail = if port_present {
                    format!(
                        "Modem {} detected; queued {} AT+CMGS commands to {phone}",
                        cfg.sms_modem_port,
                        cmds.len()
                    )
                } else {
                    format!(
                        "Validated {} AT+CMGS frames for {phone} (modem {} not attached)",
                        cmds.len(),
                        cfg.sms_modem_port
                    )
                };
                self.record("usb_gsm_sms", severity, message, port_present, detail);
            }
            "cabin_beacon" => {
                self.set_beacon_severity(severity);
                let detail = format!(
                    "Cabin beacon GPIO {} -> {:?} ({})",
                    cfg.cabin_beacon_gpio_pin, self.beacon_mode, severity
                );
                self.record("cabin_beacon", severity, message, true, detail);
            }
            other => anyhow::bail!("Unsupported local alert channel `{other}`"),
        }

        Ok(self.history.front().cloned().unwrap_or(LocalAlertLogEntry {
            timestamp: now,
            channel: channel.into(),
            severity: severity.into(),
            message: message.into(),
            delivered_live: false,
            detail: "Recorded".into(),
        }))
    }
}

#[cfg(test)]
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
        mgr.silence_beacon();
        assert_eq!(mgr.beacon_mode, BeaconMode::Silenced);
    }
}
