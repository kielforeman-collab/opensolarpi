use chrono::{DateTime, Utc};
use opensolar_core::{SmartMeterKind, SmartMeterPluginConfig};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartMeterReading {
    pub kind: SmartMeterKind,
    pub endpoint: String,
    pub online: bool,
    pub timestamp: DateTime<Utc>,
    pub total_power_w: f64,
    pub phase_l1_w: f64,
    pub phase_l2_w: f64,
    pub phase_l3_w: f64,
    pub voltage_v: f64,
    pub frequency_hz: f64,
    pub note: String,
}

/// Polls a local CT smart meter (Shelly Pro 3EM Gen2 RPC, Shelly EM Gen1 HTTP, or Emporia Vue
/// local ESPHome/JSON endpoint). Gracefully returns offline metadata if unreachable.
pub async fn poll_smart_meter(cfg: &SmartMeterPluginConfig) -> SmartMeterReading {
    let now = Utc::now();
    if !cfg.enabled {
        return SmartMeterReading {
            kind: cfg.kind,
            endpoint: cfg.endpoint.clone(),
            online: false,
            timestamp: now,
            total_power_w: 0.0,
            phase_l1_w: 0.0,
            phase_l2_w: 0.0,
            phase_l3_w: 0.0,
            voltage_v: 0.0,
            frequency_hz: 0.0,
            note: "Smart meter plugin disabled in configuration.".into(),
        };
    }

    let base = cfg.endpoint.trim_end_matches('/');
    let client = opensolar_core::shared_http_client();

    match cfg.kind {
        SmartMeterKind::ShellyPro3Em => {
            let url = format!("{base}/rpc/EM.GetStatus?id=0");
            match client
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(v) = resp.json::<serde_json::Value>().await {
                        let a = v.get("a_act_power").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let b = v.get("b_act_power").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let c = v.get("c_act_power").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        let total = v
                            .get("total_act_power")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(a + b + c);
                        let volt = v.get("a_voltage").and_then(|x| x.as_f64()).unwrap_or(240.0);
                        let freq = v.get("a_freq").and_then(|x| x.as_f64()).unwrap_or(60.0);
                        return SmartMeterReading {
                            kind: cfg.kind,
                            endpoint: cfg.endpoint.clone(),
                            online: true,
                            timestamp: now,
                            total_power_w: total,
                            phase_l1_w: a,
                            phase_l2_w: b,
                            phase_l3_w: c,
                            voltage_v: volt,
                            frequency_hz: freq,
                            note: "Live Shelly Pro 3EM Gen2 RPC reading.".into(),
                        };
                    }
                    offline_reading(cfg, now, "Unexpected JSON from Shelly Pro 3EM".into())
                }
                Ok(r) => offline_reading(cfg, now, format!("Shelly Pro 3EM HTTP {}", r.status())),
                Err(e) => offline_reading(cfg, now, format!("Shelly Pro 3EM unreachable: {e}")),
            }
        }
        SmartMeterKind::ShellyEm => {
            let url = format!("{base}/status");
            match client
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(v) = resp.json::<serde_json::Value>().await {
                        let emeters = v.get("emeters").and_then(|x| x.as_array());
                        let l1 = emeters
                            .and_then(|a| a.first())
                            .and_then(|m| m.get("power"))
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0);
                        let l2 = emeters
                            .and_then(|a| a.get(1))
                            .and_then(|m| m.get("power"))
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0);
                        let volt = emeters
                            .and_then(|a| a.first())
                            .and_then(|m| m.get("voltage"))
                            .and_then(|x| x.as_f64())
                            .unwrap_or(120.0);
                        return SmartMeterReading {
                            kind: cfg.kind,
                            endpoint: cfg.endpoint.clone(),
                            online: true,
                            timestamp: now,
                            total_power_w: l1 + l2,
                            phase_l1_w: l1,
                            phase_l2_w: l2,
                            phase_l3_w: 0.0,
                            voltage_v: volt,
                            frequency_hz: 60.0,
                            note: "Live Shelly EM Gen1 HTTP reading.".into(),
                        };
                    }
                    offline_reading(cfg, now, "Unexpected JSON from Shelly EM".into())
                }
                Ok(r) => offline_reading(cfg, now, format!("Shelly EM HTTP {}", r.status())),
                Err(e) => offline_reading(cfg, now, format!("Shelly EM unreachable: {e}")),
            }
        }
        SmartMeterKind::EmporiaVue => {
            // Supports local ESPHome flashed Emporia Vue 2/3 REST API (`/sensor/total_power`)
            let url = format!("{base}/sensor/total_power");
            match client
                .get(&url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(v) = resp.json::<serde_json::Value>().await {
                        let total = v.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        return SmartMeterReading {
                            kind: cfg.kind,
                            endpoint: cfg.endpoint.clone(),
                            online: true,
                            timestamp: now,
                            total_power_w: total,
                            phase_l1_w: total / 2.0,
                            phase_l2_w: total / 2.0,
                            phase_l3_w: 0.0,
                            voltage_v: 240.0,
                            frequency_hz: 60.0,
                            note: "Live Emporia Vue (local ESPHome) reading.".into(),
                        };
                    }
                    offline_reading(cfg, now, "Unexpected JSON from Emporia Vue".into())
                }
                Ok(r) => offline_reading(cfg, now, format!("Emporia Vue HTTP {}", r.status())),
                Err(e) => offline_reading(cfg, now, format!("Emporia Vue unreachable: {e}")),
            }
        }
    }
}

fn offline_reading(
    cfg: &SmartMeterPluginConfig,
    now: DateTime<Utc>,
    note: String,
) -> SmartMeterReading {
    SmartMeterReading {
        kind: cfg.kind,
        endpoint: cfg.endpoint.clone(),
        online: false,
        timestamp: now,
        total_power_w: 0.0,
        phase_l1_w: 0.0,
        phase_l2_w: 0.0,
        phase_l3_w: 0.0,
        voltage_v: 0.0,
        frequency_hz: 0.0,
        note,
    }
}
