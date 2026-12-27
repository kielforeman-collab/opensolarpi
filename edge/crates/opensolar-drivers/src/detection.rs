//! Auto-detection engine for the Phase 2 setup wizard.
//!
//! Probes serial ports and TCP hosts across every known YAML profile
//! (baud rates x unit IDs) using **read-only** Modbus register reads, and
//! ranks the responses by confidence with human-readable evidence.
//!
//! Design notes:
//! - The probe reuses the existing [`opensolar_hal::read_registers`] path —
//!   no second Modbus implementation, no writes to hardware, ever.
//! - Only each profile's *first* read block is probed (capped at
//!   [`PROBE_REGISTER_COUNT`] registers) so a full sweep stays fast.
//! - A device that answers with all-zero or all-`0xFFFF` registers is
//!   treated as degenerate (no live device / wrong map), not as a match:
//!   a virtual Modbus server zero-fills unmapped addresses, and a real
//!   device never reports 0 V / 0 % SOC across its whole realtime block.
//! - An exception response means a live device answered in this
//!   framing (no candidate for that profile, but the framing is
//!   identified); a connect failure short-circuits the whole host
//!   instead of probing every profile against a dead endpoint
//!   (audit 2.4).
//! - The engine never touches config. `POST /api/v1/detection/confirm`
//!   in `opensolar-api` is the only step that writes a device.

use crate::ProfileRegistry;
use anyhow::Result;
use opensolar_core::{DeviceKind, DeviceProfile, RegisterSpace, TransportConfig};
use opensolar_hal::{
    discover_serial_ports, is_modbus_circuit_open, is_modbus_connect_error, is_modbus_exception,
    read_registers, BusArbitrator,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::task::JoinSet;

/// How many registers of a profile's first read block are probed.
/// Keeps RTU frames short (fast at 9600 baud) while covering the
/// identifying metrics at the head of every shipped profile's first block.
pub const PROBE_REGISTER_COUNT: u16 = 32;

/// Per-read timeout for probe reads (serial and TCP alike).
pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 500;

/// Baud rates tried on every serial port by default. Covers the
/// `transport_defaults.baud_rate` of all 19 shipped profiles
/// (9600 / 19200 / 115200); 4800 is used by none of them.
pub const DEFAULT_BAUD_RATES: &[u32] = &[9600, 19200, 115200];

/// Minimum confidence for a probe to surface as a candidate.
pub const MIN_CANDIDATE_CONFIDENCE: f64 = 0.30;

/// Maximum evidence strings kept per candidate.
pub const MAX_EVIDENCE_ENTRIES: usize = 12;

/// Which framing a candidate was detected with. Serialized in the API
/// contract so the wizard (and confirm) can rebuild the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionTransport {
    ModbusRtu,
    ModbusTcp,
    RtuOverTcp,
}

/// Device kind as the detection API contract spells it
/// (`inverter` | `battery` | `meter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionKind {
    Inverter,
    Battery,
    Meter,
}

impl From<DeviceKind> for DetectionKind {
    fn from(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Inverter => DetectionKind::Inverter,
            DeviceKind::BatteryBms => DetectionKind::Battery,
            DeviceKind::SmartMeter => DetectionKind::Meter,
        }
    }
}

/// One ranked detection proposal. This is the exact shape
/// `GET /api/v1/detection/scan/{id}` returns (plus `transport`, which the
/// wizard needs to tell an RS485 hit from a Modbus TCP hit).
///
/// `port` is the serial device path (`/dev/ttyUSB0`, `/dev/serial/by-id/...`)
/// for RTU candidates, or `host:port` for TCP candidates. For TCP
/// candidates `baud` is the profile's default baud (informational only —
/// Modbus TCP has no baud rate).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionCandidate {
    pub port: String,
    pub transport: DetectionTransport,
    pub profile_id: String,
    pub kind: DetectionKind,
    pub baud: u32,
    pub unit_id: u8,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

impl DetectionCandidate {
    /// Rebuild the [`TransportConfig`] this candidate was detected with,
    /// for `POST /api/v1/detection/confirm`.
    pub fn transport_config(&self) -> Result<TransportConfig> {
        match self.transport {
            DetectionTransport::ModbusRtu => Ok(TransportConfig::ModbusRtu {
                port: self.port.clone(),
                baud_rate: self.baud,
                unit_id: self.unit_id,
            }),
            DetectionTransport::ModbusTcp | DetectionTransport::RtuOverTcp => {
                let (host, port) = self.port.rsplit_once(':').ok_or_else(|| {
                    anyhow::anyhow!("TCP candidate port '{}' is not host:port", self.port)
                })?;
                let port: u16 = port.parse().map_err(|_| {
                    anyhow::anyhow!("TCP candidate port '{}' has invalid port", self.port)
                })?;
                Ok(match self.transport {
                    DetectionTransport::ModbusTcp => TransportConfig::ModbusTcp {
                        host: host.to_string(),
                        port,
                        unit_id: self.unit_id,
                    },
                    DetectionTransport::RtuOverTcp => TransportConfig::RtuOverTcp {
                        host: host.to_string(),
                        port,
                        unit_id: self.unit_id,
                    },
                    DetectionTransport::ModbusRtu => unreachable!(),
                })
            }
        }
    }
}

/// Scan inputs. Every field is optional; the API layer fills defaults
/// (discovered serial ports, config TCP endpoints) before calling the engine.
#[derive(Debug, Clone, Default)]
pub struct DetectionScanOptions {
    /// Serial ports to probe. `None` (default) discovers them via
    /// [`discover_serial_ports`]; `Some(vec![])` skips serial entirely.
    pub serial_ports: Option<Vec<String>>,
    /// TCP hosts to probe as `(host, port)`. `None` means "no TCP targets";
    /// the API layer supplies configured gateway endpoints when the caller
    /// passes no explicit list.
    pub tcp_hosts: Option<Vec<(String, u16)>>,
    /// Baud rates to try per serial port. Default [`DEFAULT_BAUD_RATES`].
    pub baud_rates: Option<Vec<u32>>,
    /// Unit IDs to try. `None` (default) probes each profile at its own
    /// `transport_defaults.unit_id`; `Some(ids)` probes every profile at
    /// every listed unit ID.
    pub unit_ids: Option<Vec<u8>>,
    /// Per-read timeout in ms. Default [`DEFAULT_PROBE_TIMEOUT_MS`].
    pub timeout_ms: Option<u64>,
    /// TCP framings to try per host. Default `[ModbusTcp, RtuOverTcp]`.
    pub tcp_modes: Option<Vec<DetectionTransport>>,
}

/// Plausible physical range for a decoded metric value, keyed off the
/// canonical field name. `None` means "no opinion" (status flags, energy
/// totals, enum modes without a map) — the metric neither helps nor hurts.
fn plausible_range(field: &str) -> Option<(f64, f64)> {
    // Order matters: specific names first (`cell_voltage_*` also contains
    // `voltage`; `battery_soc` also contains... nothing else, but be safe).
    if field.contains("cell_voltage") {
        Some((2.0, 4.5))
    } else if field.contains("soc")
        || field.contains("soh")
        || field.contains("percentage")
        || field.contains("percent")
    {
        Some((0.0, 100.0))
    } else if field.contains("frequency") {
        Some((45.0, 65.0))
    } else if field.contains("temp") {
        Some((-40.0, 120.0))
    } else if field.contains("voltage") {
        Some((0.0, 700.0))
    } else if field.contains("current") {
        Some((-400.0, 400.0))
    } else if field.contains("power") {
        Some((-60_000.0, 60_000.0))
    } else if field.contains("cycles") {
        Some((0.0, 200_000.0))
    } else if field.contains("capacity") || field.ends_with("_ah") {
        Some((0.0, 5000.0))
    } else {
        None
    }
}

fn fmt_value(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1_000_000_000.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.2}")
    }
}

fn space_label(space: RegisterSpace) -> &'static str {
    match space {
        RegisterSpace::Holding => "holding",
        RegisterSpace::Input => "input",
    }
}

/// Score one probe response against a profile.
///
/// `regs` are the raw register values read from `space` starting at
/// `start` (the profile's first read block, capped at
/// [`PROBE_REGISTER_COUNT`]). Returns `(confidence 0.0..=1.0, evidence)`.
///
/// Scoring:
/// - any valid Modbus response: base 0.40
/// - each metric decoding to a plausible physical value: +0.05 (max +0.35)
/// - a metric matching a known `enum_map` value: +0.10 (once)
/// - each metric decoding to an implausible value: -0.04 (max -0.12)
/// - all-zero / all-`0xFFFF` window: degenerate, fixed 0.10 — a real device
///   never reports 0 V / 0 % SOC across its whole realtime block, and
///   zero-filled reads are what a non-responding map looks like.
pub fn score_profile_match(
    profile: &DeviceProfile,
    space: RegisterSpace,
    start: u16,
    regs: &[u16],
    latency_ms: u64,
) -> (f64, Vec<String>) {
    let mut evidence = vec![format!(
        "{}@{}: {} registers responded in {}ms",
        space_label(space),
        start,
        regs.len(),
        latency_ms
    )];

    // Degenerate window: every register identical-zero or identical-0xFFFF.
    if !regs.is_empty() && (regs.iter().all(|&v| v == 0) || regs.iter().all(|&v| v == 0xFFFF)) {
        let what = if regs[0] == 0 { "0" } else { "0xFFFF" };
        evidence.push(format!(
            "all {} registers read {what} — device may be off or register map mismatch",
            regs.len()
        ));
        return (0.10, evidence);
    }

    let mut raw: HashMap<(RegisterSpace, u16), u16> = HashMap::new();
    for (idx, val) in regs.iter().enumerate() {
        raw.insert((space, start.wrapping_add(idx as u16)), *val);
    }

    let mut sane = 0usize;
    let mut insane = 0usize;
    let mut enum_matched = false;
    // (is_zero, text): zero-valued readings are real evidence (PV at night)
    // but non-zero readings are more informative, so they sort first.
    let mut sane_evidence: Vec<(bool, String)> = Vec::new();
    let mut insane_evidence: Vec<String> = Vec::new();

    for metric in &profile.metrics {
        let Some((value, raw0)) = crate::yaml_driver::decode_metric(metric, &raw) else {
            continue; // metric outside the probed window — no data, no opinion
        };
        if !metric.enum_map.is_empty() {
            if let Some(label) = metric.enum_map.get(&raw0) {
                if !enum_matched {
                    enum_matched = true;
                    evidence.push(format!(
                        "{}={} ({}) — known value",
                        metric.field, raw0, label
                    ));
                }
                sane += 1;
                continue;
            }
            // Unknown enum value: not insane (firmware may add modes), just neutral.
            continue;
        }
        match plausible_range(&metric.field) {
            Some((lo, hi)) if value >= lo && value <= hi => {
                sane += 1;
                sane_evidence.push((
                    value == 0.0,
                    format!(
                        "{}={} (plausible {}..{})",
                        metric.field,
                        fmt_value(value),
                        fmt_value(lo),
                        fmt_value(hi)
                    ),
                ));
            }
            Some((lo, hi)) => {
                insane += 1;
                if insane_evidence.len() < 3 {
                    insane_evidence.push(format!(
                        "{}={} out of plausible range {}..{}",
                        metric.field,
                        fmt_value(value),
                        fmt_value(lo),
                        fmt_value(hi)
                    ));
                }
            }
            None => {}
        }
    }

    let mut confidence = 0.40;
    confidence += (sane as f64 * 0.05).min(0.35);
    if enum_matched {
        confidence += 0.10;
    }
    confidence -= (insane as f64 * 0.04).min(0.12);
    confidence = confidence.clamp(0.05, 0.95);

    sane_evidence.sort_by_key(|(is_zero, _)| *is_zero);
    evidence.extend(sane_evidence.into_iter().take(8).map(|(_, e)| e));
    evidence.extend(insane_evidence);
    evidence.truncate(MAX_EVIDENCE_ENTRIES);
    (confidence, evidence)
}

/// Outcome of one profile probe, distinguishing "device answered"
/// from "endpoint unreachable" so the sweep can short-circuit
/// (audit 2.4) instead of burning a timeout per profile per host.
enum ProbeOutcome {
    /// Read succeeded; scored confidence + evidence.
    Scored(f64, Vec<String>),
    /// Device answered with a Modbus exception: framing is right,
    /// this profile's map is not. Keep probing other profiles, but
    /// do not try the other TCP framing.
    Exception,
    /// No usable answer (timeout, desync, wrong unit). Other
    /// profiles/unit IDs may still answer.
    NoResponse,
    /// Connect/open failed or circuit open: nothing at this
    /// endpoint will answer any profile. Abort the host/port.
    Unreachable,
}

async fn probe_profile_outcome(
    transport: &TransportConfig,
    profile: &DeviceProfile,
    timeout_ms: u64,
    arbitrator: Option<&BusArbitrator>,
) -> ProbeOutcome {
    let Some(block) = profile.read_blocks.first() else {
        return ProbeOutcome::NoResponse;
    };
    let count = block.count.min(PROBE_REGISTER_COUNT);
    let quiet_delay_ms = match transport {
        TransportConfig::ModbusRtu { .. } => profile.transport_defaults.inter_frame_delay_ms,
        _ => 0,
    };
    let t0 = Instant::now();
    let read = async {
        if let Some(arb) = arbitrator {
            // Serialize with the live poller / write pipeline on this bus.
            let _guard = arb.lock_bus(transport).await;
            read_registers(
                transport,
                block.space,
                block.start,
                count,
                timeout_ms,
                quiet_delay_ms,
            )
            .await
        } else {
            read_registers(
                transport,
                block.space,
                block.start,
                count,
                timeout_ms,
                quiet_delay_ms,
            )
            .await
        }
    };
    match read.await {
        Ok((regs, _)) => {
            let latency_ms = t0.elapsed().as_millis() as u64;
            let (confidence, evidence) =
                score_profile_match(profile, block.space, block.start, &regs, latency_ms);
            ProbeOutcome::Scored(confidence, evidence)
        }
        Err(e) if is_modbus_exception(&e) => ProbeOutcome::Exception,
        Err(e) if is_modbus_connect_error(&e) || is_modbus_circuit_open(&e) => {
            ProbeOutcome::Unreachable
        }
        Err(_) => ProbeOutcome::NoResponse,
    }
}

/// Probe one profile against one transport: read its first read block
/// (capped at [`PROBE_REGISTER_COUNT`] registers) and score the response.
/// Returns `None` when the read fails (timeout / exception / no device).
/// Read-only — this never writes to the bus.
pub async fn probe_profile(
    transport: &TransportConfig,
    profile: &DeviceProfile,
    timeout_ms: u64,
    arbitrator: Option<&BusArbitrator>,
) -> Option<(f64, Vec<String>)> {
    match probe_profile_outcome(transport, profile, timeout_ms, arbitrator).await {
        ProbeOutcome::Scored(confidence, evidence) => Some((confidence, evidence)),
        _ => None,
    }
}

fn unit_ids_for(opts: &DetectionScanOptions, profile: &DeviceProfile) -> Vec<u8> {
    match &opts.unit_ids {
        Some(ids) if !ids.is_empty() => ids.clone(),
        _ => vec![profile.transport_defaults.unit_id],
    }
}

/// Run a full detection sweep: every serial port x baud rate x profile x
/// unit ID, plus every TCP host x framing x profile x unit ID.
///
/// Serial ports are probed in parallel with each other (and with TCP
/// hosts); within one physical bus the probes run sequentially so frames
/// never interleave. Returns candidates sorted by confidence descending.
pub async fn run_detection_scan(
    registry: &ProfileRegistry,
    opts: &DetectionScanOptions,
    arbitrator: Option<&BusArbitrator>,
) -> Vec<DetectionCandidate> {
    // Audit 2.4: share the profile set by Arc across target jobs
    // instead of cloning all ~39 profiles per host/port.
    let profiles: Arc<Vec<DeviceProfile>> =
        Arc::new(registry.list().into_iter().cloned().collect());
    let bauds: Vec<u32> = match &opts.baud_rates {
        Some(b) if !b.is_empty() => b.clone(),
        _ => DEFAULT_BAUD_RATES.to_vec(),
    };
    let timeout_ms = opts.timeout_ms.unwrap_or(DEFAULT_PROBE_TIMEOUT_MS);
    let tcp_modes: Vec<DetectionTransport> = match &opts.tcp_modes {
        Some(m) if !m.is_empty() => m.clone(),
        _ => vec![
            DetectionTransport::ModbusTcp,
            DetectionTransport::RtuOverTcp,
        ],
    };

    let serial_ports: Vec<String> = match &opts.serial_ports {
        Some(ports) => ports.clone(),
        None => discover_serial_ports()
            .into_iter()
            .map(|p| p.path)
            .collect(),
    };
    let tcp_hosts: Vec<(String, u16)> = opts.tcp_hosts.clone().unwrap_or_default();

    let mut jobs: JoinSet<Vec<DetectionCandidate>> = JoinSet::new();

    for port in serial_ports {
        let profiles = Arc::clone(&profiles);
        let bauds = bauds.clone();
        let opts = opts.clone();
        let arb = arbitrator.cloned();
        jobs.spawn(async move {
            let mut out = Vec::new();
            'port: for baud in bauds {
                for profile in profiles.iter() {
                    for unit_id in unit_ids_for(&opts, profile) {
                        let transport = TransportConfig::ModbusRtu {
                            port: port.clone(),
                            baud_rate: baud,
                            unit_id,
                        };
                        match probe_profile_outcome(&transport, profile, timeout_ms, arb.as_ref())
                            .await
                        {
                            ProbeOutcome::Scored(confidence, evidence) => {
                                if confidence >= MIN_CANDIDATE_CONFIDENCE {
                                    out.push(DetectionCandidate {
                                        port: port.clone(),
                                        transport: DetectionTransport::ModbusRtu,
                                        profile_id: profile.id.clone(),
                                        kind: profile.kind.into(),
                                        baud,
                                        unit_id,
                                        confidence,
                                        evidence,
                                    });
                                }
                            }
                            // Port cannot be opened: no baud/profile
                            // on it will answer. Abort the port.
                            ProbeOutcome::Unreachable => break 'port,
                            ProbeOutcome::Exception | ProbeOutcome::NoResponse => {}
                        }
                    }
                }
            }
            out
        });
    }

    for (host, port) in tcp_hosts {
        let profiles = Arc::clone(&profiles);
        let tcp_modes = tcp_modes.clone();
        let opts = opts.clone();
        let arb = arbitrator.cloned();
        jobs.spawn(async move {
            let mut out = Vec::new();
            let label = format!("{host}:{port}");
            // Try framings in order; once one framing yields a
            // candidate *or an exception response* the gateway's
            // framing is identified, so skip the other one (probing
            // RTU frames at a Modbus TCP endpoint just burns a
            // timeout per profile on the far side's MBAP parser).
            // A connect failure aborts the host entirely: nothing
            // there will answer any profile in either framing
            // (audit 2.4 — this was 25-37.5s per unreachable IP).
            'host: for mode in tcp_modes {
                let mut mode_out = Vec::new();
                let mut framing_answered = false;
                for profile in profiles.iter() {
                    for unit_id in unit_ids_for(&opts, profile) {
                        let transport = match mode {
                            DetectionTransport::ModbusTcp => TransportConfig::ModbusTcp {
                                host: host.clone(),
                                port,
                                unit_id,
                            },
                            DetectionTransport::RtuOverTcp => TransportConfig::RtuOverTcp {
                                host: host.clone(),
                                port,
                                unit_id,
                            },
                            DetectionTransport::ModbusRtu => continue,
                        };
                        match probe_profile_outcome(&transport, profile, timeout_ms, arb.as_ref())
                            .await
                        {
                            ProbeOutcome::Scored(confidence, evidence) => {
                                framing_answered = true;
                                if confidence >= MIN_CANDIDATE_CONFIDENCE {
                                    mode_out.push(DetectionCandidate {
                                        port: label.clone(),
                                        transport: mode,
                                        profile_id: profile.id.clone(),
                                        kind: profile.kind.into(),
                                        // TCP has no baud rate; report the
                                        // profile default as informational metadata.
                                        baud: profile.transport_defaults.baud_rate,
                                        unit_id,
                                        confidence,
                                        evidence,
                                    });
                                }
                            }
                            ProbeOutcome::Exception => framing_answered = true,
                            ProbeOutcome::NoResponse => {}
                            ProbeOutcome::Unreachable => {
                                out.append(&mut mode_out);
                                break 'host;
                            }
                        }
                    }
                }
                let found = !mode_out.is_empty();
                out.append(&mut mode_out);
                if found || framing_answered {
                    break;
                }
            }
            out
        });
    }

    let mut candidates: Vec<DetectionCandidate> = Vec::new();
    while let Some(joined) = jobs.join_next().await {
        if let Ok(mut batch) = joined {
            candidates.append(&mut batch);
        }
    }
    // Highest confidence first; profile_id breaks ties deterministically.
    candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.profile_id.cmp(&b.profile_id))
            .then_with(|| a.port.cmp(&b.port))
    });
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_hal::{serve_modbus_tcp, RegisterBank};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::sync::RwLock as AsyncRwLock;

    fn rx12k_regs() -> Vec<u16> {
        // The RX-12K's first read block (grid, 0x4031-0x4045) as a live
        // unit reports it: R/S/T phase voltages ~120 V, currents ~12 A,
        // frequencies 60.01 Hz, powers ~1.5 kW. The detection probe
        // reads this block (21 registers @16433), so these are the
        // values that score the candidate. The 0x4000 head (mode,
        // faults, temps) is NOT probed — it carries almost no
        // identification signal.
        vec![
            1210, // 16433 grid_voltage_l1 = 121.0 V
            1230, // 16434 grid_current_r = 12.30 A
            6001, // 16435 grid_frequency = 60.01 Hz
            0,    // 16436 grid_dc_component_r
            1500, // 16437 grid_power_l1 = 1500 W
            1500, // 16438 grid_apparent_power_r = 1500 VA
            100,  // 16439 grid_power_factor_r
            1205, // 16440 grid_voltage_l2 = 120.5 V
            1150, // 16441 grid_current_s = 11.50 A
            6001, // 16442 grid_frequency_s = 60.01 Hz
            0,    // 16443 grid_dc_component_s
            1400, // 16444 grid_power_l2 = 1400 W
            1400, // 16445 grid_apparent_power_s = 1400 VA
            100,  // 16446 grid_power_factor_s
            1215, // 16447 grid_voltage_t = 121.5 V
            1100, // 16448 grid_current_t = 11.00 A
            6001, // 16449 grid_frequency_t = 60.01 Hz
            0,    // 16450 grid_dc_component_t
            1350, // 16451 grid_power_t = 1350 W
            1350, // 16452 grid_apparent_power_t = 1350 VA
            100,  // 16453 grid_power_factor_t
        ]
    }

    #[test]
    fn scores_sane_rx12k_window_high() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
        // 18 of the 21 grid readings decode to plausible values, so
        // the sane bonus caps at +0.35: 0.40 + 0.35 = 0.75. No enum
        // metric sits in the probed grid block (device_mode lives in
        // the 0x4000 head), so there is no +0.10 on top.
        let (conf, evidence) =
            score_profile_match(prof, RegisterSpace::Holding, 16433, &rx12k_regs(), 87);
        assert!(
            conf >= 0.70,
            "sane RX-12K grid window must score >= 0.70, got {conf:.2}"
        );
        assert!(
            evidence.iter().any(|e| e.contains("grid_frequency")),
            "evidence must name sane metrics: {evidence:?}"
        );
        assert!(
            evidence[0].contains("holding@16433"),
            "first evidence line must name the probed block: {}",
            evidence[0]
        );
    }

    #[test]
    fn all_zero_window_is_degenerate_and_scores_below_threshold() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
        let (conf, evidence) =
            score_profile_match(prof, RegisterSpace::Holding, 16384, &[0u16; 32], 12);
        assert!(
            conf < MIN_CANDIDATE_CONFIDENCE,
            "all-zero window must score below the candidate threshold, got {conf:.2}"
        );
        assert!(evidence
            .iter()
            .any(|e| e.contains("all 32 registers read 0")));
    }

    #[test]
    fn all_ffff_window_is_degenerate_and_scores_below_threshold() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
        let (conf, _) =
            score_profile_match(prof, RegisterSpace::Holding, 16384, &[0xFFFFu16; 32], 12);
        assert!(
            conf < MIN_CANDIDATE_CONFIDENCE,
            "all-0xFFFF window must score below the candidate threshold, got {conf:.2}"
        );
    }

    #[test]
    fn known_enum_value_scores_higher_than_unknown_enum_value() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
        // The 0x4000 head window (32 regs @16384): device_mode at
        // offset 4 plus two sane temps. An enum match counts as both
        // a known value (+0.10) and a sane reading (+0.05), so the
        // marginal value is +0.15 here — the old +0.10 assertion only
        // held because the old dense window saturated the sane cap.
        let mut head = vec![0u16; 32];
        head[4] = 2; // device_mode = Running (known)
        head[16] = 412; // inverter_temp = 41.2 C
        head[17] = 250; // environment_temp = 25.0 C
        let known = head.clone();
        let mut unknown = head.clone();
        unknown[4] = 99; // device_mode = 99 (not in enum_map)
        let (conf_known, evidence) =
            score_profile_match(prof, RegisterSpace::Holding, 16384, &known, 50);
        let (conf_unknown, _) =
            score_profile_match(prof, RegisterSpace::Holding, 16384, &unknown, 50);
        assert!(
            conf_known > conf_unknown,
            "known enum value must outscore unknown one: {conf_known:.2} vs {conf_unknown:.2}"
        );
        assert!(
            (conf_known - conf_unknown - 0.15).abs() < 1e-9,
            "enum match must be worth +0.10 known-value plus +0.05 sane, got diff {:.2}",
            conf_known - conf_unknown
        );
        assert!(
            evidence.iter().any(|e| e.contains("Running")),
            "known enum value device_mode=2 must appear in evidence: {evidence:?}"
        );
    }

    #[test]
    fn implausible_soc_is_flagged_and_lowers_confidence() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
        // Corrupt the R-phase frequency in the probed grid window:
        // 16435 raw 9000 decodes to 90.00 Hz, outside 45..65.
        let sane = rx12k_regs();
        let mut insane = rx12k_regs();
        insane[2] = 9000; // grid_frequency = 90.00 Hz
        let (conf_sane, _) = score_profile_match(prof, RegisterSpace::Holding, 16433, &sane, 50);
        let (conf_insane, evidence) =
            score_profile_match(prof, RegisterSpace::Holding, 16433, &insane, 50);
        assert!(
            conf_insane < conf_sane,
            "implausible frequency must lower confidence: {conf_insane:.2} vs {conf_sane:.2}"
        );
        assert!(
            evidence
                .iter()
                .any(|e| e.contains("grid_frequency") && e.contains("out of plausible range")),
            "evidence must flag the out-of-range metric: {evidence:?}"
        );
    }

    #[test]
    fn u32be_meter_metric_decodes_and_scores() {
        let reg = ProfileRegistry::load(None).unwrap();
        let prof = reg.get("shelly_pro_3em_modbus").unwrap();
        // Shelly input block @31013: grid_power_l1 i32_be @31013,
        // grid_voltage_l1 @31020 (0.1), grid_frequency @31025 (0.01).
        let mut regs = vec![0u16; 32];
        regs[0] = 0; // grid_power_l1 high word
        regs[1] = 1500; // grid_power_l1 = 1500 W
        regs[7] = 1210; // grid_voltage_l1 = 121.0 V
        regs[12] = 6000; // grid_frequency = 60.00 Hz
        let (conf, evidence) = score_profile_match(prof, RegisterSpace::Input, 31013, &regs, 40);
        assert!(
            conf >= 0.50,
            "sane Shelly window must score >= 0.50, got {conf:.2}"
        );
        assert!(evidence.iter().any(|e| e.contains("grid_power_l1")));
        assert!(evidence.iter().any(|e| e.contains("grid_frequency")));
    }

    #[test]
    fn candidate_transport_config_roundtrips_for_tcp_and_serial() {
        let tcp = DetectionCandidate {
            port: "192.168.1.50:502".into(),
            transport: DetectionTransport::ModbusTcp,
            profile_id: "eg4_12000xp_luxpower".into(),
            kind: DetectionKind::Inverter,
            baud: 19200,
            unit_id: 1,
            confidence: 0.9,
            evidence: vec![],
        };
        assert!(matches!(
            tcp.transport_config().unwrap(),
            TransportConfig::ModbusTcp { host, port: 502, unit_id: 1 } if host == "192.168.1.50"
        ));
        let serial = DetectionCandidate {
            port: "/dev/ttyUSB0".into(),
            transport: DetectionTransport::ModbusRtu,
            profile_id: "ruixu_rx12k_saj_h2".into(),
            kind: DetectionKind::Inverter,
            baud: 9600,
            unit_id: 1,
            confidence: 0.9,
            evidence: vec![],
        };
        assert!(matches!(
            serial.transport_config().unwrap(),
            TransportConfig::ModbusRtu { port, baud_rate: 9600, unit_id: 1 } if port == "/dev/ttyUSB0"
        ));
    }

    /// Virtual RX-12K + EG4 12000XP on one Modbus TCP server, probed by the
    /// real engine: both profiles must surface as ranked candidates and a
    /// dead host must yield none.
    #[tokio::test]
    async fn engine_finds_rx12k_and_eg4_on_virtual_modbus_tcp() {
        let bank = Arc::new(AsyncRwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            // RX-12K first read block (grid @16433) as a live unit
            // reports it — see rx12k_regs().
            for (i, v) in rx12k_regs().into_iter().enumerate() {
                b.holding.insert(16433 + i as u16, v);
            }
            // EG4 12000XP input block @0: battery 51.2 V, SOC 74% packed,
            // PV 402.0 V / 4800 W, grid 121.3/121.0 V.
            b.input.insert(0, 2); // device_mode
            b.input.insert(1, 4020); // pv_voltage_1
            b.input.insert(4, 512); // battery_voltage
            b.input.insert(5, (100u16 << 8) | 74); // SOC/SOH packed
            b.input.insert(7, 4800); // pv_power_1
            b.input.insert(10, 1500); // battery_charge_power
            b.input.insert(12, 1213); // grid_voltage_l1
            b.input.insert(13, 1210); // grid_voltage_l2
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let reg = ProfileRegistry::load(None).unwrap();
        let opts = DetectionScanOptions {
            serial_ports: Some(vec![]),
            tcp_hosts: Some(vec![("127.0.0.1".into(), port)]),
            tcp_modes: Some(vec![DetectionTransport::ModbusTcp]),
            ..Default::default()
        };
        let candidates = run_detection_scan(&reg, &opts, None).await;

        let rx = candidates
            .iter()
            .find(|c| c.profile_id == "ruixu_rx12k_saj_h2")
            .expect("RX-12K must be detected on the virtual server");
        assert!(rx.confidence >= 0.70, "RX-12K confidence {}", rx.confidence);
        assert_eq!(rx.kind, DetectionKind::Inverter);
        assert_eq!(rx.transport, DetectionTransport::ModbusTcp);
        assert_eq!(rx.port, format!("127.0.0.1:{port}"));
        assert_eq!(rx.baud, 9600);
        assert_eq!(rx.unit_id, 1);
        assert!(!rx.evidence.is_empty());

        let eg4 = candidates
            .iter()
            .find(|c| c.profile_id == "eg4_12000xp_luxpower")
            .expect("EG4 12000XP must be detected on the virtual server");
        assert!(eg4.confidence >= 0.50, "EG4 confidence {}", eg4.confidence);

        // Sorted by confidence descending.
        for w in candidates.windows(2) {
            assert!(w[0].confidence >= w[1].confidence);
        }

        // A dead host (nothing listening) yields no candidates at all.
        let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);
        let dead_opts = DetectionScanOptions {
            serial_ports: Some(vec![]),
            tcp_hosts: Some(vec![("127.0.0.1".into(), dead_port)]),
            tcp_modes: Some(vec![DetectionTransport::ModbusTcp]),
            timeout_ms: Some(200),
            ..Default::default()
        };
        let dead = run_detection_scan(&reg, &dead_opts, None).await;
        assert!(
            dead.is_empty(),
            "dead TCP host must yield zero candidates, got {dead:?}"
        );
    }
    /// Audit 2.4: an unreachable TCP host short-circuits after the
    /// first connect failure instead of probing every profile in
    /// both framings (25-37.5s per dead IP before).
    #[tokio::test]
    async fn unreachable_host_short_circuits_detection() {
        let reg = ProfileRegistry::load(None).unwrap();
        let opts = DetectionScanOptions {
            serial_ports: Some(vec![]),
            // Non-routable: connect either times out (300ms probe
            // timeout) or fails immediately — either way exactly
            // one attempt must abort the host.
            tcp_hosts: Some(vec![("10.255.255.1".into(), 502)]),
            timeout_ms: Some(300),
            ..Default::default()
        };
        let t0 = std::time::Instant::now();
        let candidates = run_detection_scan(&reg, &opts, None).await;
        assert!(candidates.is_empty());
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "dead host must short-circuit, took {:?}",
            t0.elapsed()
        );
    }

    /// A device answering every probe with a Modbus exception has
    /// identified its framing: the other framing is not probed, so
    /// requests == profiles-with-read-blocks, not double.
    #[tokio::test]
    async fn exception_responses_identify_framing_and_skip_other_mode() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let reg = ProfileRegistry::load(None).unwrap();
        let expected = reg
            .list()
            .iter()
            .filter(|p| !p.read_blocks.is_empty())
            .count();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_srv = Arc::clone(&requests);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let requests = Arc::clone(&requests_srv);
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        if !(2..=260).contains(&length) {
                            break;
                        }
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        requests.fetch_add(1, Ordering::SeqCst);
                        let resp = vec![pdu[0] | 0x80, 0x02];
                        let mut frame = Vec::new();
                        frame.extend_from_slice(&mbap[0..2]);
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&3u16.to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let opts = DetectionScanOptions {
            serial_ports: Some(vec![]),
            tcp_hosts: Some(vec![("127.0.0.1".into(), port)]),
            timeout_ms: Some(500),
            ..Default::default()
        };
        let candidates = run_detection_scan(&reg, &opts, None).await;
        assert!(candidates.is_empty(), "exceptions are not candidates");
        assert_eq!(
            requests.load(Ordering::SeqCst),
            expected,
            "one framing probed once per profile; other framing skipped"
        );
    }
}
