use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use opensolar_core::{GeneratorAgsConfig, HomesteadSensorsConfig};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomesteadSensorSnapshot {
    pub enabled: bool,
    pub timestamp: DateTime<Utc>,
    // Water Cistern
    pub cistern_level_pct: f64,
    pub cistern_gallons: f64,
    pub cistern_capacity_gallons: f64,
    pub cistern_source: String,
    pub cistern_low_alert: bool,
    pub well_pump_allowed_by_cistern: bool,
    // Generator Fuel Tank
    pub fuel_tank_type: String,
    pub fuel_tank_pct: f64,
    pub fuel_tank_remaining_units: f64,
    pub fuel_tank_capacity_units: f64,
    pub fuel_tank_source: String,
    pub fuel_tank_low_alert: bool,
    pub estimated_gen_hours_remaining: f64,
    // Battery Room & Local Environment
    pub battery_room_temp_c: f64,
    pub battery_room_source: String,
    pub battery_room_freeze_alert: bool,
    pub barometric_hpa: f64,
    pub barometric_source: String,
    pub outdoor_temp_c: f64,
    pub outdoor_source: String,
}

/// How a homestead sensor value should be presented in the UI.
/// Only `live:*` (real hardware poll) and `manual-override` (an
/// explicit operator entry) may ever be shown as a live reading;
/// everything else is an estimate, a placeholder, or an error and
/// must be badged as such — never presented as live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorSourceKind {
    Live,
    Manual,
    Simulated,
    Unavailable,
}

pub fn sensor_source_kind(source: &str) -> SensorSourceKind {
    if source.starts_with("live:") {
        SensorSourceKind::Live
    } else if source == "manual-override" {
        SensorSourceKind::Manual
    } else if source.starts_with("simulated-") || source == "offline-estimate" {
        SensorSourceKind::Simulated
    } else {
        SensorSourceKind::Unavailable
    }
}

/// Short UI badge for a sensor source: `LIVE`, `MANUAL`, `SIMULATED`,
/// or `NO SENSOR` (read error / no source at all).
pub fn sensor_source_badge(source: &str) -> &'static str {
    match sensor_source_kind(source) {
        SensorSourceKind::Live => "LIVE",
        SensorSourceKind::Manual => "MANUAL",
        SensorSourceKind::Simulated => "SIMULATED",
        SensorSourceKind::Unavailable => "NO SENSOR",
    }
}

/// True when a sensor value is a simulated/offline placeholder rather
/// than a live reading — the UI must badge it, never present it as live.
pub fn is_simulated_sensor_source(source: &str) -> bool {
    sensor_source_kind(source) == SensorSourceKind::Simulated
}

/// Parses a Linux 1-Wire `DS18B20` sysfs file (`/sys/bus/w1/devices/28-xxxx/w1_slave`).
/// Verifies `crc=... YES` on line 1 and extracts millidegrees `t=XXXXX` on line 2.
pub fn parse_ds18b20_w1_slave(content: &str) -> Result<f64> {
    let mut lines = content.lines();
    let line1 = lines.next().ok_or_else(|| anyhow!("Empty w1_slave file"))?;
    if !line1.trim_end().ends_with("YES") {
        anyhow::bail!("DS18B20 CRC check failed");
    }
    let line2 = lines
        .next()
        .ok_or_else(|| anyhow!("Missing temperature line in w1_slave"))?;
    let t_pos = line2
        .find("t=")
        .ok_or_else(|| anyhow!("Missing t= token in w1_slave"))?;
    let milli_c: f64 = line2[t_pos + 2..].trim().parse()?;
    Ok((milli_c / 1000.0 * 10.0).round() / 10.0)
}

/// Computes remaining generator runtime hours from live propane/diesel tank level and burn rate.
pub fn compute_tank_generator_hours_remaining(
    tank_pct: f64,
    tank_capacity_units: f64,
    full_load_burn_per_hr: f64,
) -> f64 {
    let rem_units = tank_capacity_units.max(0.0) * (tank_pct.clamp(0.0, 100.0) / 100.0);
    // Typical bulk charging runs ~65% rated load (~77% of full-load burn rate)
    let avg_burn = (full_load_burn_per_hr * 0.77).max(0.1);
    ((rem_units / avg_burn) * 10.0).round() / 10.0
}

/// Gates the Phase 5 `dump_cistern_pump` opportunity dump load when the cistern is already full.
pub fn cistern_allows_well_pump(cistern_pct: f64, stop_pump_above_pct: f64) -> bool {
    cistern_pct < stop_pump_above_pct
}

/// Returns true only when a sensor reading came from a live hardware poll or explicit manual override
/// (never from simulated or offline-estimate fallbacks).
pub fn is_trusted_sensor_source(source: &str) -> bool {
    source.starts_with("live:") || source == "manual-override"
}

/// Extracts a fuel tank percentage ONLY if the configured sensor produced a live or manual reading.
/// When a fuel sensor is configured but unreachable (`offline-estimate`) or simulated, returns
/// `(None, Some(warning))` so simulated fallback values (e.g. 62%) never falsely satisfy a fuel cutoff.
pub fn trusted_fuel_reading(
    snap: &HomesteadSensorSnapshot,
    cfg: &HomesteadSensorsConfig,
) -> (Option<f64>, Option<String>) {
    let endpoint_configured = cfg.enabled
        && cfg
            .fuel_tank_endpoint
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
    if is_trusted_sensor_source(&snap.fuel_tank_source) {
        return (Some(snap.fuel_tank_pct), None);
    }
    if endpoint_configured {
        (
            None,
            Some(format!(
                "Fuel sensor configured but unavailable/untrusted (source={}) — fuel level unknown; low-fuel cutoff cannot verify tank level",
                snap.fuel_tank_source
            )),
        )
    } else {
        (
            None,
            Some("No live generator fuel tank sensor configured — low-fuel cutoff inactive".into()),
        )
    }
}

async fn poll_esphome_value(client: &reqwest::Client, url: &str) -> Option<f64> {
    let resp = client
        .get(url)
        .timeout(crate::LAN_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: serde_json::Value = resp.json().await.ok()?;
    v.get("value").and_then(|x| x.as_f64()).or_else(|| {
        v.get("state")
            .and_then(|x| x.as_str())
            .and_then(|s| s.parse().ok())
    })
}

pub async fn poll_homestead_sensors(
    cfg: &HomesteadSensorsConfig,
    ags_cfg: &GeneratorAgsConfig,
    manual_cistern_pct: Option<f64>,
    manual_fuel_pct: Option<f64>,
) -> HomesteadSensorSnapshot {
    let now = Utc::now();
    let http = crate::shared_http_client();

    // 1. Cistern Water Level
    let (cistern_pct, cistern_src) = if let Some(ov) = manual_cistern_pct {
        (ov.clamp(0.0, 100.0), "manual-override".to_string())
    } else if let Some(ep) = cfg.cistern_endpoint.as_deref() {
        if let Some(val) = poll_esphome_value(&http, ep).await {
            (val.clamp(0.0, 100.0), "live:esphome-ultrasonic".to_string())
        } else {
            (74.0, "offline-estimate".to_string())
        }
    } else {
        (74.0, "simulated-homestead".to_string())
    };

    // 2. Fuel Tank Level (Propane / Diesel)
    let (fuel_pct, fuel_src) = if let Some(ov) = manual_fuel_pct {
        (ov.clamp(0.0, 100.0), "manual-override".to_string())
    } else if let Some(ep) = cfg.fuel_tank_endpoint.as_deref() {
        if let Some(val) = poll_esphome_value(&http, ep).await {
            (val.clamp(0.0, 100.0), "live:esphome-tank".to_string())
        } else {
            (62.0, "offline-estimate".to_string())
        }
    } else {
        (62.0, "simulated-homestead".to_string())
    };

    // 3. Battery Room Temperature (1-Wire DS18B20)
    let (room_temp_c, room_src) = if let Some(w1_path) = cfg.battery_room_w1_path.as_deref() {
        if Path::new(w1_path).exists() {
            // Phase 1.2 (audit 2.1): a DS18B20 sysfs read blocks for
            // the ~750 ms conversion — tokio::fs runs it on the
            // blocking pool, never on an async worker.
            match tokio::fs::read_to_string(w1_path)
                .await
                .ok()
                .and_then(|raw| parse_ds18b20_w1_slave(&raw).ok())
            {
                Some(t) => (t, format!("live:1-wire ({w1_path})")),
                None => (16.5, "1-wire-read-error".to_string()),
            }
        } else {
            (16.5, "simulated-ds18b20".to_string())
        }
    } else {
        (16.5, "simulated-ds18b20".to_string())
    };

    // 4. Barometer / Weather
    let (baro_hpa, baro_src) = if let Some(ep) = cfg.barometer_endpoint.as_deref() {
        match poll_esphome_value(&http, ep).await {
            Some(v) => (v, "live:esphome-barometer".to_string()),
            None => (1014.2, "offline-estimate".to_string()),
        }
    } else {
        (1014.2, "simulated-homestead".to_string())
    };

    // 5. Outdoor temperature: no outdoor sensor is wired anywhere yet —
    // the 9.4 °C below is a hardcoded placeholder, so its source is
    // simulated, never live.

    let cistern_gal = (cfg.cistern_capacity_gallons * (cistern_pct / 100.0)).round();
    let fuel_rem = ((cfg.fuel_tank_capacity_units * (fuel_pct / 100.0)) * 10.0).round() / 10.0;
    let gen_hours = compute_tank_generator_hours_remaining(
        fuel_pct,
        cfg.fuel_tank_capacity_units,
        ags_cfg.fuel_rate_full_load_per_hr,
    );

    HomesteadSensorSnapshot {
        enabled: cfg.enabled,
        timestamp: now,
        cistern_level_pct: (cistern_pct * 10.0).round() / 10.0,
        cistern_gallons: cistern_gal,
        cistern_capacity_gallons: cfg.cistern_capacity_gallons,
        cistern_source: cistern_src,
        cistern_low_alert: cistern_pct <= cfg.cistern_low_alert_pct,
        well_pump_allowed_by_cistern: cistern_allows_well_pump(
            cistern_pct,
            cfg.cistern_stop_pump_pct,
        ),
        fuel_tank_type: cfg.fuel_tank_type.clone(),
        fuel_tank_pct: (fuel_pct * 10.0).round() / 10.0,
        fuel_tank_remaining_units: fuel_rem,
        fuel_tank_capacity_units: cfg.fuel_tank_capacity_units,
        fuel_tank_source: fuel_src,
        fuel_tank_low_alert: fuel_pct <= cfg.fuel_tank_low_alert_pct,
        estimated_gen_hours_remaining: gen_hours,
        battery_room_temp_c: room_temp_c,
        battery_room_source: room_src,
        battery_room_freeze_alert: room_temp_c <= 3.0,
        barometric_hpa: (baro_hpa * 10.0).round() / 10.0,
        barometric_source: baro_src,
        outdoor_temp_c: 9.4,
        outdoor_source: "simulated-homestead".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ds18b20_w1_slave_and_computes_tank_runtime_and_cistern_gate() {
        let sample =
            "3e 01 4b 46 7f ff 02 10 e3 : crc=e3 YES\n3e 01 4b 46 7f ff 02 10 e3 t=19875\n";
        let temp = parse_ds18b20_w1_slave(sample).unwrap();
        assert_eq!(temp, 19.9);

        let bad_crc =
            "3e 01 4b 46 7f ff 02 10 e3 : crc=e3 NO\n3e 01 4b 46 7f ff 02 10 e3 t=19875\n";
        assert!(parse_ds18b20_w1_slave(bad_crc).is_err());

        // 50% of 250 gal = 125 gal; at 0.85 * 0.77 = 0.6545 gal/hr -> ~191.0 hrs
        let hrs = compute_tank_generator_hours_remaining(50.0, 250.0, 0.85);
        assert!(hrs > 180.0 && hrs < 200.0);

        assert!(cistern_allows_well_pump(82.0, 90.0));
        assert!(!cistern_allows_well_pump(92.0, 90.0));
    }

    #[test]
    fn sensor_sources_classify_live_manual_simulated_and_unavailable() {
        // Every source string the poller can produce, classified.
        assert_eq!(
            sensor_source_kind("live:esphome-ultrasonic"),
            SensorSourceKind::Live
        );
        assert_eq!(
            sensor_source_kind("live:esphome-tank"),
            SensorSourceKind::Live
        );
        assert_eq!(
            sensor_source_kind("live:1-wire (/sys/bus/w1/devices/28-0001/w1_slave)"),
            SensorSourceKind::Live
        );
        assert_eq!(
            sensor_source_kind("live:esphome-barometer"),
            SensorSourceKind::Live
        );
        assert_eq!(
            sensor_source_kind("manual-override"),
            SensorSourceKind::Manual
        );
        assert_eq!(
            sensor_source_kind("simulated-homestead"),
            SensorSourceKind::Simulated
        );
        assert_eq!(
            sensor_source_kind("simulated-ds18b20"),
            SensorSourceKind::Simulated
        );
        assert_eq!(
            sensor_source_kind("offline-estimate"),
            SensorSourceKind::Simulated
        );
        assert_eq!(
            sensor_source_kind("1-wire-read-error"),
            SensorSourceKind::Unavailable
        );

        assert_eq!(sensor_source_badge("live:esphome-tank"), "LIVE");
        assert_eq!(sensor_source_badge("manual-override"), "MANUAL");
        assert_eq!(sensor_source_badge("simulated-homestead"), "SIMULATED");
        assert_eq!(sensor_source_badge("offline-estimate"), "SIMULATED");
        assert_eq!(sensor_source_badge("1-wire-read-error"), "NO SENSOR");

        assert!(is_simulated_sensor_source("simulated-homestead"));
        assert!(is_simulated_sensor_source("offline-estimate"));
        assert!(!is_simulated_sensor_source("live:esphome-tank"));
        assert!(!is_simulated_sensor_source("manual-override"));
        assert!(!is_simulated_sensor_source("1-wire-read-error"));
        // Simulated values must never pass the AGS trust gate either.
        assert!(!is_trusted_sensor_source("simulated-homestead"));
        assert!(!is_trusted_sensor_source("offline-estimate"));
    }
}
