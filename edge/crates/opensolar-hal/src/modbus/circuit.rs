#[allow(unused_imports)]
use super::*;

pub const CIRCUIT_BASE_COOLDOWN: Duration = Duration::from_secs(1);
pub const CIRCUIT_MAX_COOLDOWN: Duration = Duration::from_secs(30);
pub(super) fn circuit_cooldown(failures: u32) -> Duration {
    if failures < CIRCUIT_FAILURE_THRESHOLD {
        return Duration::ZERO;
    }
    let exp = (failures - CIRCUIT_FAILURE_THRESHOLD).min(5);
    (CIRCUIT_BASE_COOLDOWN * (1u32 << exp)).min(CIRCUIT_MAX_COOLDOWN)
}
#[derive(Default)]
pub(super) struct CircuitState {
    pub(super) failures: u32,
    pub(super) open_until: Option<Instant>,
}
pub(super) static CIRCUITS: OnceLock<StdMutex<HashMap<String, CircuitState>>> = OnceLock::new();

/// Circuit-breaker keys include `unit_id`: on a multi-drop RS485 bus
/// or RTU-over-TCP bridge, one offline unit's timeouts must not trip
/// the breaker for healthy units sharing the same endpoint. (Pool
/// keys stay per-endpoint — the socket/handle itself is shared.)
pub(super) fn tcp_circuit_key(addr: &str, unit_id: u8) -> String {
    format!("tcp:{addr}:{unit_id}")
}
pub(super) fn rtu_tcp_circuit_key(addr: &str, unit_id: u8) -> String {
    format!("rtu_tcp:{addr}:{unit_id}")
}
pub(super) fn serial_circuit_key(port: &str, baud_rate: u32, unit_id: u8) -> String {
    format!("serial:{port}:{baud_rate}:{unit_id}")
}

tokio::task_local! {
    /// Discovery probes run with the polling circuit breaker
    /// bypassed: a sweep deliberately elicits timeouts (wrong
    /// framing/baud/profile/unit), and those must neither trip the
    /// breaker for live polling nor abort the sweep itself via a
    /// circuit-open error. Task-local so concurrent polling on
    /// other tasks keeps full breaker protection.
    static CIRCUIT_BYPASSED: bool;
}

/// Run `fut` with the Modbus circuit breaker bypassed (no check, no
/// failure/healthy recording). Used by auto-detection probes only.
pub async fn with_modbus_circuit_bypassed<F: std::future::Future>(fut: F) -> F::Output {
    CIRCUIT_BYPASSED.scope(true, fut).await
}
pub(super) fn circuit_bypassed() -> bool {
    CIRCUIT_BYPASSED.try_with(|b| *b).unwrap_or(false)
}
pub(super) fn circuits() -> &'static StdMutex<HashMap<String, CircuitState>> {
    CIRCUITS.get_or_init(|| StdMutex::new(HashMap::new()))
}
pub(super) fn circuit_check(key: &str) -> Result<()> {
    if circuit_bypassed() {
        return Ok(());
    }
    let mut map = circuits().lock().unwrap();
    if let Some(state) = map.get_mut(key) {
        if let Some(until) = state.open_until {
            let now = Instant::now();
            if until > now {
                return Err(anyhow::Error::new(ModbusCircuitOpen {
                    endpoint: key.to_string(),
                    retry_after_ms: (until - now).as_millis() as u64,
                }));
            }
            // Cooldown elapsed: half-open — one trial goes through.
            // `failures` is kept, so a failed trial re-opens with a
            // longer cooldown; success/exception clears it.
            state.open_until = None;
        }
    }
    Ok(())
}
pub(super) fn circuit_record_healthy(key: &str) {
    if circuit_bypassed() {
        return;
    }
    circuits().lock().unwrap().remove(key);
}
pub(super) fn circuit_record_failure(key: &str) {
    if circuit_bypassed() {
        return;
    }
    let mut map = circuits().lock().unwrap();
    if !map.contains_key(key) && map.len() >= MAX_MODBUS_POOL_ENTRIES {
        // Bounded (audit 1.9): evict closed circuits first; if every
        // entry is open, this endpoint simply goes untracked.
        let now = Instant::now();
        map.retain(|_, st| st.open_until.map(|u| u > now).unwrap_or(false));
        if map.len() >= MAX_MODBUS_POOL_ENTRIES {
            return;
        }
    }
    let state = map.entry(key.to_string()).or_default();
    state.failures = state.failures.saturating_add(1);
    let cooldown = circuit_cooldown(state.failures);
    if !cooldown.is_zero() {
        state.open_until = Some(Instant::now() + cooldown);
    }
}
/// A pooled connection that died quietly between polls (EOF/reset/
/// broken pipe on first use). Only this class is retried once on a
/// fresh connection for idempotent reads — timeouts, CRC/unit-ID
/// desync and exceptions are never replayed (audit 2.4).
pub(super) fn is_stale_connection_error(err: &anyhow::Error) -> bool {
    err.chain().any(|c| {
        c.downcast_ref::<std::io::Error>().map(|e| {
            matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::NotConnected
            )
        }) == Some(true)
    })
}
pub(super) fn should_retry_stale(
    reused: bool,
    allow_retry_on_error: bool,
    err: &anyhow::Error,
) -> bool {
    reused && allow_retry_on_error && is_stale_connection_error(err)
}
