use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use opensolar_core::{DcShuntConfig, SiteSnapshot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VeDirectShuntReading {
    pub online: bool,
    /// `"live"` only for a real VE.Direct read; `"not_dispatched"`
    /// when no shunt read happened and values are fused inverter/BMS
    /// telemetry (audit 1.10 — never fabricate an online SmartShunt).
    #[serde(default = "default_shunt_status")]
    pub status: String,
    pub port: String,
    pub product_id: Option<String>,
    pub voltage_v: f64,
    pub current_a: f64,
    pub power_w: f64,
    pub soc_pct: f64,
    pub consumed_ah: f64,
    pub time_to_go_min: Option<i64>,
    pub alarm_active: bool,
    pub external_mppt_pv_w: f64,
    pub note: String,
}

fn default_shunt_status() -> String {
    "not_dispatched".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParallelUnitShare {
    pub device_id: String,
    pub name: String,
    pub load_w: f64,
    pub load_share_pct: f64,
    pub deviation_from_ideal_pct: f64,
    pub battery_current_a: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParallelStackReport {
    pub parallel_units: usize,
    pub total_load_w: f64,
    pub max_divergence_pct: f64,
    pub divergence_warning: bool,
    pub note: String,
    pub units: Vec<ParallelUnitShare>,
    pub shunt: VeDirectShuntReading,
    pub evaluated_at: DateTime<Utc>,
}

/// Parses a standard Victron `VE.Direct` ASCII text protocol block (newline-delimited `KEY\tVALUE`)
/// and verifies the trailing `Checksum\t<byte>` modulo-256 sum across all bytes in the block.
pub fn parse_vedirect_block(raw: &[u8]) -> Result<HashMap<String, String>> {
    if raw.is_empty() {
        anyhow::bail!("Empty VE.Direct frame");
    }
    let checksum: u8 = raw.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    if checksum != 0 {
        anyhow::bail!(
            "VE.Direct checksum mismatch (mod-256 sum = 0x{checksum:02X}, expected 0x00)"
        );
    }

    let text = String::from_utf8_lossy(raw);
    let mut fields = HashMap::new();
    for line in text.split('\n') {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('\t') {
            if k != "Checksum" {
                fields.insert(k.to_string(), v.to_string());
            }
        }
    }
    if fields.is_empty() {
        return Err(anyhow!("No valid VE.Direct key/value fields parsed"));
    }
    Ok(fields)
}

/// Decodes a validated Victron SmartShunt / BMV-712 `VE.Direct` field map into a typed reading.
pub fn decode_vedirect_shunt(port: &str, fields: &HashMap<String, String>) -> VeDirectShuntReading {
    let mv = fields
        .get("V")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let ma = fields
        .get("I")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let p = fields
        .get("P")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or((mv / 1000.0) * (ma / 1000.0));
    let soc_permille = fields
        .get("SOC")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let ce_mah = fields
        .get("CE")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let ttg = fields
        .get("TTG")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&v| v >= 0);
    let ppv = fields
        .get("PPV")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let alarm = fields.get("Alarm").map(|s| s == "ON").unwrap_or(false);

    VeDirectShuntReading {
        online: true,
        status: "live".into(),
        port: port.into(),
        product_id: fields.get("PID").cloned(),
        voltage_v: (mv / 1000.0 * 100.0).round() / 100.0,
        current_a: (ma / 1000.0 * 100.0).round() / 100.0,
        power_w: p.round(),
        soc_pct: (soc_permille / 10.0 * 10.0).round() / 10.0,
        consumed_ah: (ce_mah / 1000.0 * 10.0).round() / 10.0,
        time_to_go_min: ttg,
        alarm_active: alarm,
        external_mppt_pv_w: ppv,
        note: "Live Victron VE.Direct coulomb-counter reading".into(),
    }
}

/// Read one live VE.Direct shunt reading from a serial port.
///
/// Opens the configured port (19200 baud 8N1), captures one complete block
/// with the existing [`parse_vedirect_block`] / [`decode_vedirect_shunt`]
/// parser, and returns the typed reading. Any failure (port missing,
/// unreadable, garbled block, bad checksum) is an error — callers keep the
/// fused inverter/BMS telemetry fallback instead of surfacing stale data.
pub async fn read_live_shunt(port: &str, timeout: Duration) -> Result<VeDirectShuntReading> {
    let raw = opensolar_hal::read_vedirect_block(port, timeout)
        .await
        .with_context(|| format!("VE.Direct shunt read failed on {port}"))?;
    let fields = parse_vedirect_block(&raw)
        .with_context(|| format!("VE.Direct shunt on {port} sent an unparseable block"))?;
    Ok(decode_vedirect_shunt(port, &fields))
}

/// Phase 1.2 (audit 2.1): process-wide persistent VE.Direct reader,
/// keyed by port. Status polls read the latest complete block
/// (≤5 s old, waiting ≤3 s on cold start) instead of reopening the
/// serial port per request. A port change replaces the reader
/// (dropping it aborts its task). Returns `None` when no fresh
/// block is available — callers keep the fused-telemetry fallback,
/// never stale shunt data.
static SHUNT_READER: std::sync::Mutex<Option<opensolar_hal::VeDirectReader>> =
    std::sync::Mutex::new(None);

/// Stop the persistent VE.Direct reader (audit-verification
/// §3.7#2): when the shunt is disabled in config the reader must
/// not keep reconnecting/logging every 2 s forever. Dropping the
/// reader aborts its task. Returns whether a reader was running.
/// Idempotent — safe to call on every disabled status poll.
pub fn stop_live_shunt_reader() -> bool {
    SHUNT_READER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .is_some()
}

pub async fn read_live_shunt_cached(port: &str) -> Option<VeDirectShuntReading> {
    let handle = {
        let mut guard = SHUNT_READER.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_none_or(|r| r.port() != port) {
            *guard = Some(opensolar_hal::VeDirectReader::spawn(port));
        }
        guard.as_ref().unwrap().handle()
    };
    let raw = handle
        .wait_block(Duration::from_secs(5), Duration::from_secs(3))
        .await?;
    let fields = parse_vedirect_block(&raw).ok()?;
    Some(decode_vedirect_shunt(port, &fields))
}

/// Evaluates parallel inverter load-sharing balance (2+ units) and checks DC SmartShunt fusion status.
///
/// `live_shunt` is a reading captured from the VE.Direct serial port by
/// [`read_live_shunt`]; when present it is the shunt telemetry. When `None`
/// (no port configured, port unreadable, or shunt disabled) the report falls
/// back to fused inverter/BMS telemetry — never to a fake "live" reading.
pub fn evaluate_parallel_stack(
    cfg: &DcShuntConfig,
    snap: Option<&SiteSnapshot>,
    now: DateTime<Utc>,
    live_shunt: Option<VeDirectShuntReading>,
) -> ParallelStackReport {
    let port_exists = cfg.enabled && Path::new(&cfg.vedirect_port).exists();
    let shunt = if let Some(live) = live_shunt {
        live
    } else if let Some(s) = snap {
        // Audit 1.10: no live read happened, so the shunt is NOT
        // online and has no product id — even if the port file
        // exists. Values below are fused bank telemetry, labelled so.
        VeDirectShuntReading {
            online: false,
            status: "not_dispatched".into(),
            port: cfg.vedirect_port.clone(),
            product_id: None,
            voltage_v: (s.totals.battery_voltage_v * 100.0).round() / 100.0,
            current_a: (s.totals.battery_current_a * 10.0).round() / 10.0,
            power_w: s.totals.battery_power_w.round(),
            soc_pct: (s.totals.battery_soc_pct * 10.0).round() / 10.0,
            consumed_ah: 0.0,
            time_to_go_min: s.battery_bank.estimated_runtime_min.map(i64::from),
            alarm_active: false,
            external_mppt_pv_w: 0.0,
            note: if port_exists {
                format!("not_dispatched: VE.Direct port {} present but no live shunt read — using inverter/BMS fused bank telemetry", cfg.vedirect_port)
            } else if cfg.enabled {
                format!(
                    "VE.Direct port {} not attached — using inverter/BMS fused bank telemetry",
                    cfg.vedirect_port
                )
            } else {
                "VE.Direct SmartShunt disabled — using inverter/BMS fused bank telemetry".into()
            },
        }
    } else {
        VeDirectShuntReading {
            online: false,
            status: "not_dispatched".into(),
            port: cfg.vedirect_port.clone(),
            product_id: None,
            voltage_v: 0.0,
            current_a: 0.0,
            power_w: 0.0,
            soc_pct: 0.0,
            consumed_ah: 0.0,
            time_to_go_min: None,
            alarm_active: false,
            external_mppt_pv_w: 0.0,
            note: "Waiting for telemetry".into(),
        }
    };

    let inverters = snap.map(|s| s.inverters.as_slice()).unwrap_or(&[]);
    let online_invs: Vec<_> = inverters.iter().filter(|i| i.online).collect();
    let n = online_invs.len();
    let total_load_w: f64 = online_invs.iter().map(|i| i.load_power_w.max(0.0)).sum();

    let mut units = Vec::with_capacity(n);
    let mut max_div: f64 = 0.0;

    if n > 0 {
        let ideal_pct = 100.0 / n as f64;
        for inv in &online_invs {
            let share_pct = if total_load_w >= 400.0 {
                (inv.load_power_w.max(0.0) / total_load_w) * 100.0
            } else {
                ideal_pct
            };
            let dev = (share_pct - ideal_pct).abs();
            if dev > max_div {
                max_div = dev;
            }
            units.push(ParallelUnitShare {
                device_id: inv.id.clone(),
                name: inv.name.clone(),
                load_w: inv.load_power_w.round(),
                load_share_pct: (share_pct * 10.0).round() / 10.0,
                deviation_from_ideal_pct: (dev * 10.0).round() / 10.0,
                battery_current_a: (inv.battery_current_a * 10.0).round() / 10.0,
            });
        }
    }

    let divergence_warning =
        n >= 2 && total_load_w >= 800.0 && max_div >= cfg.parallel_divergence_alert_pct;
    let note = if n < 2 {
        "Single inverter active — parallel load-sharing monitor stands by for 2+ units.".into()
    } else if divergence_warning {
        format!(
            "PARALLEL SHARE DRIFT: {n} units diverged by {:.1}% (threshold {:.0}%) — inspect battery lugs, DC fuses, and AC parallel sync cables.",
            max_div, cfg.parallel_divergence_alert_pct
        )
    } else {
        format!(
            "Parallel stack ({n} units) sharing {:.0}W cleanly (max deviation {:.1}%).",
            total_load_w, max_div
        )
    };

    ParallelStackReport {
        parallel_units: n,
        total_load_w: total_load_w.round(),
        max_divergence_pct: (max_div * 10.0).round() / 10.0,
        divergence_warning,
        note,
        units,
        shunt,
        evaluated_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_core::{BatteryBankMetrics, InverterMetrics, SystemMetrics, TotalsMetrics};

    #[test]
    fn parses_golden_victron_vedirect_smartshunt_with_checksum() {
        let mut frame = b"\r\nPID\t0xA389\r\nV\t53240\r\nI\t-45200\r\nP\t-2406\r\nCE\t-38400\r\nSOC\t842\r\nTTG\t420\r\nAlarm\tOFF\r\nChecksum\t".to_vec();
        let sum: u8 = frame.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        frame.push(0u8.wrapping_sub(sum));

        let parsed = parse_vedirect_block(&frame).unwrap();
        let reading = decode_vedirect_shunt("/dev/ttyUSB0", &parsed);
        assert!(reading.online);
        assert_eq!(reading.voltage_v, 53.24);
        assert_eq!(reading.current_a, -45.2);
        assert_eq!(reading.soc_pct, 84.2);
        assert_eq!(reading.time_to_go_min, Some(420));

        // Corrupted byte fails checksum
        let mut bad = frame.clone();
        bad[5] ^= 0xFF;
        assert!(parse_vedirect_block(&bad).is_err());
    }

    #[test]
    fn parallel_stack_detects_load_sharing_divergence() {
        let cfg = DcShuntConfig::default();
        let snap = SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "offgrid".into(),
            site_name: "Homestead".into(),
            totals: TotalsMetrics::default(),
            inverters: vec![
                InverterMetrics {
                    id: "i1".into(),
                    name: "RX-12K #1".into(),
                    online: true,
                    load_power_w: 3600.0,
                    ..Default::default()
                },
                InverterMetrics {
                    id: "i2".into(),
                    name: "RX-12K #2".into(),
                    online: true,
                    load_power_w: 1400.0,
                    ..Default::default()
                },
            ],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };
        let report = evaluate_parallel_stack(&cfg, Some(&snap), Utc::now(), None);
        assert_eq!(report.parallel_units, 2);
        assert!(report.divergence_warning);
        assert!((report.max_divergence_pct - 22.0).abs() < 0.2);
    }

    fn golden_vedirect_frame() -> Vec<u8> {
        let mut frame = b"\r\nPID\t0xA389\r\nV\t53240\r\nI\t-45200\r\nP\t-2406\r\nCE\t-38400\r\nSOC\t842\r\nTTG\t420\r\nAlarm\tOFF\r\nChecksum\t".to_vec();
        let sum: u8 = frame.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        frame.push(0u8.wrapping_sub(sum));
        frame
    }

    fn fused_snapshot() -> SiteSnapshot {
        SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "offgrid".into(),
            site_name: "Homestead".into(),
            totals: TotalsMetrics {
                battery_voltage_v: 48.0,
                battery_current_a: -10.0,
                battery_power_w: -480.0,
                battery_soc_pct: 50.0,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        }
    }

    #[test]
    fn live_shunt_reading_is_used_over_fused_telemetry() {
        let fields = parse_vedirect_block(&golden_vedirect_frame()).unwrap();
        let live = decode_vedirect_shunt("/dev/ttyUSB0", &fields);
        let cfg = DcShuntConfig {
            enabled: true,
            vedirect_port: "/dev/ttyUSB0".into(),
            ..Default::default()
        };
        let snap = fused_snapshot();
        let report = evaluate_parallel_stack(&cfg, Some(&snap), Utc::now(), Some(live));
        // Shunt values come from the VE.Direct block, NOT the fused snapshot.
        assert_eq!(report.shunt.voltage_v, 53.24);
        assert_eq!(report.shunt.current_a, -45.2);
        assert_eq!(report.shunt.soc_pct, 84.2);
        assert_eq!(report.shunt.consumed_ah, -38.4);
        assert!(report.shunt.online);
        assert_eq!(report.shunt.port, "/dev/ttyUSB0");
        assert!(report.shunt.note.contains("Live Victron VE.Direct"));
    }

    #[test]
    fn fallback_to_fused_telemetry_when_no_live_shunt() {
        let cfg = DcShuntConfig {
            enabled: true,
            vedirect_port: "/dev/ttyUSB0".into(),
            ..Default::default()
        };
        let snap = fused_snapshot();
        let report = evaluate_parallel_stack(&cfg, Some(&snap), Utc::now(), None);
        // No live shunt: fused inverter/BMS values, clearly labelled as such.
        assert_eq!(report.shunt.voltage_v, 48.0);
        assert_eq!(report.shunt.current_a, -10.0);
        assert_eq!(report.shunt.soc_pct, 50.0);
        assert!(report.shunt.note.contains("fused bank telemetry"));
    }

    #[tokio::test]
    async fn read_live_shunt_fails_cleanly_on_missing_port() {
        let err = read_live_shunt(
            "/dev/ttyNOPE-vedirect-test",
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("/dev/ttyNOPE-vedirect-test"), "{}", msg);
    }

    #[test]
    fn dc_shunt_config_parses_vedirect_port() {
        // Explicit config: enabled shunt on a USB serial port.
        let cfg: DcShuntConfig =
            serde_json::from_str(r#"{"enabled": true, "vedirect_port": "/dev/ttyUSB1"}"#).unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.vedirect_port, "/dev/ttyUSB1");

        // Defaults: disabled, standard SmartShunt by-id path.
        let default = DcShuntConfig::default();
        assert!(!default.enabled);
        assert_eq!(
            default.vedirect_port,
            "/dev/serial/by-id/usb-Victron_SmartShunt-if00-port0"
        );

        // Missing fields still parse (serde defaults), so an older config file
        // without the shunt section keeps working.
        let bare: DcShuntConfig = serde_json::from_str("{}").unwrap();
        assert!(!bare.enabled);
        assert_eq!(bare.vedirect_port, default.vedirect_port);
    }
    #[test]
    fn fallback_shunt_is_not_online_even_when_port_exists() {
        // Audit 1.10 regression: /dev/null exists; that is not a
        // SmartShunt read. online/status/product must stay honest.
        let cfg = DcShuntConfig {
            enabled: true,
            vedirect_port: "/dev/null".into(),
            ..Default::default()
        };
        let snap = fused_snapshot();
        let report = evaluate_parallel_stack(&cfg, Some(&snap), Utc::now(), None);
        assert!(!report.shunt.online);
        assert_eq!(report.shunt.status, "not_dispatched");
        assert!(report.shunt.product_id.is_none());
        assert!(
            report.shunt.note.contains("not_dispatched"),
            "{}",
            report.shunt.note
        );
    }
}
