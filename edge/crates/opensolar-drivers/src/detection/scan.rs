#[allow(unused_imports)]
use super::*;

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
