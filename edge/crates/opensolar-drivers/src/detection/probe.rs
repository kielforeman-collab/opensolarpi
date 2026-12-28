#[allow(unused_imports)]
use super::*;

/// Outcome of one profile probe, distinguishing "device answered"
/// from "endpoint unreachable" so the sweep can short-circuit
/// (audit 2.4) instead of burning a timeout per profile per host.
pub(super) enum ProbeOutcome {
    /// Read succeeded; scored confidence + evidence.
    Scored(f64, Vec<String>),
    /// Device answered with a Modbus exception: framing is right,
    /// this profile's map is not. Keep probing other profiles, but
    /// do not try the other TCP framing.
    Exception,
    /// No usable answer (timeout, desync, wrong unit). Other
    /// profiles/unit IDs may still answer.
    NoResponse,
    /// Connect/open failed: nothing at this endpoint will answer
    /// any profile. Abort the host/port. (Never a circuit-open
    /// error: probes bypass the polling breaker, and a breaker
    /// tripped by earlier timeouts must not abort the sweep before
    /// the other framing/baud/profile/unit is tried.)
    Unreachable,
}
pub(super) async fn probe_profile_outcome(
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
    // Bypass the polling circuit breaker for the probe: a sweep
    // deliberately elicits timeouts (wrong framing/baud/profile),
    // which must neither trip the breaker for live polling nor
    // abort the sweep via a circuit-open error.
    match with_modbus_circuit_bypassed(read).await {
        Ok((regs, _)) => {
            let latency_ms = t0.elapsed().as_millis() as u64;
            let (confidence, evidence) =
                score_profile_match(profile, block.space, block.start, &regs, latency_ms);
            ProbeOutcome::Scored(confidence, evidence)
        }
        Err(e) if is_modbus_exception(&e) => ProbeOutcome::Exception,
        Err(e) if is_modbus_connect_error(&e) => ProbeOutcome::Unreachable,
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
pub(super) fn unit_ids_for(opts: &DetectionScanOptions, profile: &DeviceProfile) -> Vec<u8> {
    match &opts.unit_ids {
        Some(ids) if !ids.is_empty() => ids.clone(),
        _ => vec![profile.transport_defaults.unit_id],
    }
}
