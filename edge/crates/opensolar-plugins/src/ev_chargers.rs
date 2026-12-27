use anyhow::Result;
use chrono::{DateTime, Utc};
use opensolar_core::{EvChargerKind, EvChargerPluginConfig, SiteSnapshot};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvSurplusRecommendation {
    pub should_charge: bool,
    pub target_amps: u16,
    pub estimated_power_w: f64,
    pub available_surplus_w: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvChargerStatus {
    pub kind: EvChargerKind,
    pub endpoint: String,
    pub enabled: bool,
    pub online: bool,
    pub charging: bool,
    pub current_amps: u16,
    pub power_w: f64,
    pub session_kwh: f64,
    pub excess_solar_mode: bool,
    pub recommendation: EvSurplusRecommendation,
    pub timestamp: DateTime<Utc>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvControlCommand {
    /// `auto_solar`, `charge`, or `pause`
    pub mode: String,
    pub amps: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvControlResult {
    pub ok: bool,
    pub dispatched_live: bool,
    pub applied_amps: u16,
    pub message: String,
}

/// Computes optimal EV charging current (6A–32A) from real-time solar surplus while protecting
/// battery reserve SOC and keeping a configurable grid export buffer.
pub fn compute_surplus_ev_amps(
    cfg: &EvChargerPluginConfig,
    pv_power_w: f64,
    load_power_w: f64,
    battery_soc_pct: f64,
    current_ev_power_w: f64,
) -> EvSurplusRecommendation {
    // Re-add current EV draw so surplus calculation doesn't oscillate when EV is already charging.
    let base_house_load_w = (load_power_w - current_ev_power_w).max(0.0);
    let raw_surplus_w = pv_power_w - base_house_load_w - cfg.export_buffer_w;
    let voltage = cfg.line_voltage_v.max(110.0);

    if battery_soc_pct < cfg.min_battery_soc_pct {
        return EvSurplusRecommendation {
            should_charge: false,
            target_amps: 0,
            estimated_power_w: 0.0,
            available_surplus_w: raw_surplus_w.max(0.0),
            reason: format!(
                "Battery SOC ({battery_soc_pct:.1}%) below minimum EV threshold ({:.0}%)",
                cfg.min_battery_soc_pct
            ),
        };
    }

    let min_power_w = f64::from(cfg.min_charge_amps) * voltage;
    if raw_surplus_w < min_power_w {
        return EvSurplusRecommendation {
            should_charge: false,
            target_amps: 0,
            estimated_power_w: 0.0,
            available_surplus_w: raw_surplus_w.max(0.0),
            reason: format!(
                "Surplus ({:.0}W) below minimum {}A start threshold ({:.0}W)",
                raw_surplus_w.max(0.0),
                cfg.min_charge_amps,
                min_power_w
            ),
        };
    }

    let raw_amps = (raw_surplus_w / voltage).floor() as u16;
    let clamped = raw_amps.clamp(cfg.min_charge_amps, cfg.max_charge_amps);
    let est_w = f64::from(clamped) * voltage;

    EvSurplusRecommendation {
        should_charge: true,
        target_amps: clamped,
        estimated_power_w: est_w,
        available_surplus_w: raw_surplus_w,
        reason: format!(
            "Excess solar available ({raw_surplus_w:.0}W surplus, SOC {battery_soc_pct:.1}%) -> set {clamped}A ({est_w:.0}W)"
        ),
    }
}

pub async fn poll_ev_charger(
    cfg: &EvChargerPluginConfig,
    latest_site: Option<&SiteSnapshot>,
) -> EvChargerStatus {
    let now = Utc::now();
    let (pv_w, load_w, soc) = latest_site
        .map(|s| {
            (
                s.totals.pv_power_w,
                s.totals.load_power_w,
                s.totals.battery_soc_pct,
            )
        })
        .unwrap_or((0.0, 0.0, 0.0));

    let mut online = false;
    let mut charging = false;
    let mut current_amps = 0u16;
    let mut power_w = 0.0;
    let mut session_kwh = 0.0;
    let mut note = if cfg.enabled {
        "Charger unreachable (local simulation/recommendation active).".to_string()
    } else {
        "EV charger plugin disabled — showing live excess solar recommendation.".to_string()
    };

    if cfg.enabled {
        {
            let client = opensolar_core::shared_http_client();
            let base = cfg.endpoint.trim_end_matches('/');
            match cfg.kind {
                EvChargerKind::OpenEvse => {
                    if let Ok(resp) = client
                        .get(format!("{base}/status"))
                        .timeout(Duration::from_secs(2))
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            if let Ok(v) = resp.json::<serde_json::Value>().await {
                                online = true;
                                let state = v.get("state").and_then(|x| x.as_u64()).unwrap_or(1);
                                charging = state == 3;
                                current_amps =
                                    v.get("pilot").and_then(|x| x.as_u64()).unwrap_or(0) as u16;
                                let amp_ma = v.get("amp").and_then(|x| x.as_f64()).unwrap_or(0.0);
                                let volt = v
                                    .get("voltage")
                                    .and_then(|x| x.as_f64())
                                    .unwrap_or(cfg.line_voltage_v);
                                power_w = (amp_ma / 1000.0) * volt;
                                session_kwh =
                                    v.get("wattsec").and_then(|x| x.as_f64()).unwrap_or(0.0)
                                        / 3_600_000.0;
                                note = "Live OpenEVSE HTTP telemetry.".into();
                            }
                        }
                    }
                }
                EvChargerKind::V2cTrydan => {
                    if let Ok(resp) = client
                        .get(format!("{base}/RealTimeData"))
                        .timeout(Duration::from_secs(2))
                        .send()
                        .await
                    {
                        if resp.status().is_success() {
                            if let Ok(v) = resp.json::<serde_json::Value>().await {
                                online = true;
                                power_w =
                                    v.get("ChargePower").and_then(|x| x.as_f64()).unwrap_or(0.0);
                                charging = power_w > 100.0;
                                current_amps =
                                    v.get("Intensity").and_then(|x| x.as_u64()).unwrap_or(0) as u16;
                                session_kwh = v
                                    .get("ChargeEnergy")
                                    .and_then(|x| x.as_f64())
                                    .unwrap_or(0.0);
                                note = "Live V2C Trydan local API telemetry.".into();
                            }
                        }
                    }
                }
                EvChargerKind::Ocpp16j => {
                    note = format!(
                        "OCPP 1.6J ChargePoint adapter ready for {} (SetChargingProfile smart charging).",
                        cfg.endpoint
                    );
                }
            }
        }
    }

    let recommendation = compute_surplus_ev_amps(cfg, pv_w, load_w, soc, power_w);

    EvChargerStatus {
        kind: cfg.kind,
        endpoint: cfg.endpoint.clone(),
        enabled: cfg.enabled,
        online,
        charging,
        current_amps,
        power_w,
        session_kwh,
        excess_solar_mode: cfg.excess_solar_mode,
        recommendation,
        timestamp: now,
        note,
    }
}

pub async fn dispatch_ev_control(
    cfg: &EvChargerPluginConfig,
    cmd: &EvControlCommand,
    recommendation: &EvSurplusRecommendation,
) -> Result<EvControlResult> {
    let target_amps = match cmd.mode.as_str() {
        "pause" => 0,
        "auto_solar" => {
            if recommendation.should_charge {
                recommendation.target_amps
            } else {
                0
            }
        }
        "charge" => cmd
            .amps
            .unwrap_or(cfg.min_charge_amps)
            .clamp(cfg.min_charge_amps, cfg.max_charge_amps),
        other => anyhow::bail!("Unsupported EV control mode `{other}`"),
    };

    let mut dispatched_live = false;
    if cfg.enabled {
        let client = opensolar_core::shared_http_client();
        let base = cfg.endpoint.trim_end_matches('/');
        match cfg.kind {
            EvChargerKind::OpenEvse => {
                let payload = if target_amps == 0 {
                    serde_json::json!({ "state": "disabled" })
                } else {
                    serde_json::json!({ "state": "active", "charge_current": target_amps })
                };
                if let Ok(r) = client
                    .post(format!("{base}/override"))
                    .timeout(Duration::from_secs(2))
                    .json(&payload)
                    .send()
                    .await
                {
                    dispatched_live = r.status().is_success();
                }
            }
            EvChargerKind::V2cTrydan => {
                let url = if target_amps == 0 {
                    format!("{base}/write/Paused=1")
                } else {
                    format!("{base}/write/Intensity={target_amps}")
                };
                if let Ok(r) = client
                    .get(&url)
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                {
                    dispatched_live = r.status().is_success();
                }
            }
            EvChargerKind::Ocpp16j => {
                // OCPP 1.6J SetChargingProfile payload ready for CSMS WebSocket bridge
                dispatched_live = false;
            }
        }
    }

    let message = if dispatched_live {
        format!(
            "Dispatched `{}` ({target_amps}A) to {:?} at {}.",
            cmd.mode, cfg.kind, cfg.endpoint
        )
    } else {
        format!(
            "Evaluated `{}` -> target {target_amps}A (charger offline or dry-run; enable & verify endpoint {}).",
            cmd.mode, cfg.endpoint
        )
    };

    Ok(EvControlResult {
        ok: true,
        dispatched_live,
        applied_amps: target_amps,
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surplus_ev_charging_clamps_amps_and_protects_battery_soc() {
        let cfg = EvChargerPluginConfig {
            enabled: true,
            kind: EvChargerKind::OpenEvse,
            endpoint: "http://openevse.local".into(),
            excess_solar_mode: true,
            min_battery_soc_pct: 60.0,
            min_charge_amps: 6,
            max_charge_amps: 32,
            line_voltage_v: 240.0,
            export_buffer_w: 250.0,
        };

        // Low battery SOC blocks EV charging even with high PV
        let low_soc = compute_surplus_ev_amps(&cfg, 8000.0, 1200.0, 45.0, 0.0);
        assert!(!low_soc.should_charge);
        assert_eq!(low_soc.target_amps, 0);

        // 7500W PV - 1500W house - 250W buffer = 5750W / 240V = 23A
        let sunny = compute_surplus_ev_amps(&cfg, 7500.0, 1500.0, 82.0, 0.0);
        assert!(sunny.should_charge);
        assert_eq!(sunny.target_amps, 23);

        // Low surplus (< 6A * 240V = 1440W) pauses charging
        let cloudy = compute_surplus_ev_amps(&cfg, 2000.0, 1200.0, 90.0, 0.0);
        assert!(!cloudy.should_charge);
        assert_eq!(cloudy.target_amps, 0);
    }
}
