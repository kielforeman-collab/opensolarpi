use crate::crc::{append_crc16, verify_crc16};
use anyhow::{anyhow, bail, Context, Result};
use opensolar_core::{RegisterSpace, TransportConfig};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, RwLock};
use tokio::time::timeout;
use tokio_serial::{ClearBuffer, SerialPort, SerialPortBuilderExt, SerialStream};

type ConnSlot<T> = Arc<AsyncMutex<Option<T>>>;
type ConnPool<T> = OnceLock<StdMutex<HashMap<String, ConnSlot<T>>>>;

static TCP_POOL: ConnPool<TcpStream> = OnceLock::new();
static SERIAL_POOL: ConnPool<SerialStream> = OnceLock::new();
static MODBUS_TX_ID: AtomicU16 = AtomicU16::new(1);

fn next_tx_id() -> u16 {
    loop {
        let v = MODBUS_TX_ID.fetch_add(1, Ordering::Relaxed);
        if v != 0 {
            return v;
        }
    }
}

/// Audit 1.9: connection pools and bus locks are capped. Idle
/// entries (disconnected slot / unlocked bus, held only by the map)
/// are evicted first; a pool at cap with every slot busy hands out
/// an unpooled slot instead of growing — the connection still works,
/// it just is not cached.
pub const MAX_MODBUS_POOL_ENTRIES: usize = 64;

fn pool_slot<T>(pool: &'static ConnPool<T>, key: &str) -> ConnSlot<T> {
    let map_lock = pool.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap();
    if let Some(slot) = map.get(key) {
        return slot.clone();
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        map.retain(|_, slot| {
            Arc::strong_count(slot) > 1 || slot.try_lock().map(|g| g.is_some()).unwrap_or(true)
        });
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        return Arc::new(AsyncMutex::new(None)); // unpooled, bounded
    }
    let slot = Arc::new(AsyncMutex::new(None));
    map.insert(key.to_string(), slot.clone());
    slot
}

fn tcp_pool_slot(key: &str) -> Arc<AsyncMutex<Option<TcpStream>>> {
    pool_slot(&TCP_POOL, key)
}

fn serial_pool_slot(key: &str) -> Arc<AsyncMutex<Option<SerialStream>>> {
    pool_slot(&SERIAL_POOL, key)
}

/// Quiet-line bus arbitrator that serializes Modbus reads and verified writes per physical bus
/// (RS485 serial device or TCP gateway endpoint) to prevent bus collisions.
#[derive(Debug, Default, Clone)]
pub struct BusArbitrator {
    locks: Arc<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
}

impl BusArbitrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bus_key(transport: &TransportConfig) -> String {
        match transport {
            TransportConfig::ModbusTcp { host, port, .. } => format!("tcp:{host}:{port}"),
            TransportConfig::RtuOverTcp { host, port, .. } => format!("rtu_tcp:{host}:{port}"),
            TransportConfig::ModbusRtu { port, .. } => format!("serial:{port}"),
            TransportConfig::PassiveRs485 { port, .. } => format!("serial:{port}"),
        }
    }

    /// Acquire exclusive access to the underlying physical RS485 or TCP gateway bus.
    pub async fn lock_bus(&self, transport: &TransportConfig) -> OwnedMutexGuard<()> {
        let key = Self::bus_key(transport);
        let mutex = {
            let mut map = self.locks.lock().unwrap();
            if !map.contains_key(&key) && map.len() >= MAX_MODBUS_POOL_ENTRIES {
                // Evict idle bus locks (audit 1.9). A lock in use is
                // never evicted: splitting one bus across two mutexes
                // would break serialization. If every lock is busy
                // the map grows by the concurrent-bus count only.
                map.retain(|_, m| Arc::strong_count(m) > 1 || m.try_lock().is_err());
            }
            map.entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };
        mutex.lock_owned().await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModbusScanResult {
    pub space: RegisterSpace,
    pub start: u16,
    pub count: u16,
    pub latency_ms: u64,
    pub registers: BTreeMap<u16, u16>,
    pub raw_hex: String,
}

/// A valid Modbus exception response (FC|0x80 + exception code).
/// This is *not* a transport failure: the device answered, so the
/// socket/port is healthy and must be kept (audit 2.4 — dropping and
/// replaying the same doomed request was the reconnect storm).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModbusException {
    pub function: u8,
    pub code: u8,
}

impl std::fmt::Display for ModbusException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hint = match self.code {
            0x01 => "the device does not support this function code",
            0x02 => {
                "the register address is not supported by this device — check the profile/register map"
            }
            0x03 => "a value in the request is not allowed for this device",
            0x04 => "the device failed while performing the request",
            0x05 | 0x06 => "the device is busy — retry later",
            0x0A | 0x0B => {
                "the gateway could not reach the target device — check the unit ID and wiring"
            }
            _ => "see the Modbus specification for this exception code",
        };
        write!(
            f,
            "Modbus device returned exception for function 0x{:02X}: code 0x{:02X} ({}); {hint}",
            self.function,
            self.code,
            modbus_exception_name(self.code)
        )
    }
}
impl std::error::Error for ModbusException {}

/// True when `err` is a device exception response (link healthy),
/// as opposed to a transport failure (link suspect).
pub fn is_modbus_exception(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusException>().is_some())
}

/// Connecting/opening the transport failed (refused, unreachable,
/// connect timeout, missing serial port). Detection short-circuits a
/// whole host on this instead of probing every profile (audit 2.4).
#[derive(Debug, Clone)]
pub struct ModbusConnectError {
    pub endpoint: String,
    pub timed_out: bool,
    pub kind: Option<std::io::ErrorKind>,
}

impl std::fmt::Display for ModbusConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.timed_out {
            write!(f, "Timeout connecting {}", self.endpoint)
        } else {
            write!(f, "Failed connecting {} ({:?})", self.endpoint, self.kind)
        }
    }
}
impl std::error::Error for ModbusConnectError {}

pub fn is_modbus_connect_error(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusConnectError>().is_some())
}

/// The per-endpoint circuit breaker is open: recent transport
/// failures mean we fail fast instead of reconnecting every poll.
#[derive(Debug, Clone)]
pub struct ModbusCircuitOpen {
    pub endpoint: String,
    pub retry_after_ms: u64,
}

impl std::fmt::Display for ModbusCircuitOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Modbus circuit open for {} after repeated transport failures; retry in {}ms",
            self.endpoint, self.retry_after_ms
        )
    }
}
impl std::error::Error for ModbusCircuitOpen {}

pub fn is_modbus_circuit_open(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusCircuitOpen>().is_some())
}

/// Consecutive transport failures before the circuit opens. Below
/// the threshold a transient drop still reconnects on the next poll.
pub const CIRCUIT_FAILURE_THRESHOLD: u32 = 3;
pub const CIRCUIT_BASE_COOLDOWN: Duration = Duration::from_secs(1);
pub const CIRCUIT_MAX_COOLDOWN: Duration = Duration::from_secs(30);

fn circuit_cooldown(failures: u32) -> Duration {
    if failures < CIRCUIT_FAILURE_THRESHOLD {
        return Duration::ZERO;
    }
    let exp = (failures - CIRCUIT_FAILURE_THRESHOLD).min(5);
    (CIRCUIT_BASE_COOLDOWN * (1u32 << exp)).min(CIRCUIT_MAX_COOLDOWN)
}

#[derive(Default)]
struct CircuitState {
    failures: u32,
    open_until: Option<Instant>,
}

static CIRCUITS: OnceLock<StdMutex<HashMap<String, CircuitState>>> = OnceLock::new();

fn circuits() -> &'static StdMutex<HashMap<String, CircuitState>> {
    CIRCUITS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn circuit_check(key: &str) -> Result<()> {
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

fn circuit_record_healthy(key: &str) {
    circuits().lock().unwrap().remove(key);
}

fn circuit_record_failure(key: &str) {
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
fn is_stale_connection_error(err: &anyhow::Error) -> bool {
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

fn should_retry_stale(reused: bool, allow_retry_on_error: bool, err: &anyhow::Error) -> bool {
    reused && allow_retry_on_error && is_stale_connection_error(err)
}

async fn connect_tcp(addr: &str, label: &str, io_timeout: Duration) -> Result<TcpStream> {
    let endpoint = format!("{label} {addr}");
    let stream = match timeout(io_timeout, TcpStream::connect(addr)).await {
        Err(_) => {
            return Err(anyhow::Error::new(ModbusConnectError {
                endpoint,
                timed_out: true,
                kind: None,
            }))
        }
        Ok(Err(e)) => {
            return Err(anyhow::Error::new(ModbusConnectError {
                endpoint,
                timed_out: false,
                kind: Some(e.kind()),
            }))
        }
        Ok(Ok(stream)) => stream,
    };
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn modbus_tcp_exchange(
    stream: &mut TcpStream,
    unit_id: u8,
    pdu: &[u8],
    io_timeout: Duration,
    quiet_delay_ms: u64,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let tx_id = next_tx_id();
    let remaining = (1 + pdu.len()) as u16;
    let mut req = Vec::with_capacity(7 + pdu.len());
    req.extend_from_slice(&tx_id.to_be_bytes());
    req.extend_from_slice(&0u16.to_be_bytes());
    req.extend_from_slice(&remaining.to_be_bytes());
    req.push(unit_id);
    req.extend_from_slice(pdu);

    if quiet_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(quiet_delay_ms)).await;
    }
    timeout(io_timeout, stream.write_all(&req)).await??;

    let mut mbap = [0u8; 7];
    timeout(io_timeout, stream.read_exact(&mut mbap)).await??;
    let resp_tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
    if resp_tx_id != tx_id {
        bail!("Modbus TCP transaction ID mismatch: expected {tx_id}, got {resp_tx_id}");
    }
    let resp_unit_id = mbap[6];
    if resp_unit_id != unit_id {
        bail!(
            "Modbus TCP response from wrong unit ID {resp_unit_id} (expected unit {unit_id}) — \
             check the device unit-ID setting; another device on the bus may be answering"
        );
    }
    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
    if !(2..=260).contains(&length) {
        bail!("Invalid Modbus TCP response length: {length}");
    }
    let mut resp_pdu = vec![0u8; length - 1];
    timeout(io_timeout, stream.read_exact(&mut resp_pdu)).await??;

    let mut raw = mbap.to_vec();
    raw.extend_from_slice(&resp_pdu);
    Ok((resp_pdu, raw))
}

/// Standard Modbus exception codes (Modbus Application Protocol Specification §7).
pub fn modbus_exception_name(code: u8) -> &'static str {
    match code {
        0x01 => "Illegal Function",
        0x02 => "Illegal Data Address",
        0x03 => "Illegal Data Value",
        0x04 => "Server Device Failure",
        0x05 => "Acknowledge",
        0x06 => "Server Device Busy",
        0x07 => "Negative Acknowledge",
        0x08 => "Memory Parity Error",
        0x0A => "Gateway Path Unavailable",
        0x0B => "Gateway Target Device Failed to Respond",
        _ => "Unknown exception",
    }
}

/// Human-readable error for a Modbus exception response (function code + 0x80, exception code).
/// Names the cause so a miswired or wrong-unit-ID device fails with an actionable message
/// during detection instead of a bare hex code or a read timeout.
pub fn modbus_exception_error(request_fc: u8, code: u8) -> anyhow::Error {
    anyhow::Error::new(ModbusException {
        function: request_fc,
        code,
    })
}

/// Read one complete Modbus RTU frame (unit ID + PDU + CRC) from any async byte stream,
/// reading the 2-byte header first so a short exception frame is recognised instead of
/// blocking until the full normal-response length times out.
///
/// Returns the response PDU (function code + data, without unit ID / CRC) and the raw
/// frame bytes. Rejects a response from the wrong unit ID and surfaces exception frames
/// as a named [`modbus_exception_error`].
async fn read_rtu_frame<R>(
    stream: &mut R,
    expected_unit_id: u8,
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    port_label: &str,
) -> Result<(Vec<u8>, Vec<u8>)>
where
    R: AsyncReadExt + Unpin,
{
    let mut header = [0u8; 2];
    timeout(io_timeout, stream.read_exact(&mut header)).await??;
    let resp_unit_id = header[0];
    if resp_unit_id != expected_unit_id {
        bail!(
            "Modbus RTU response from wrong unit ID {resp_unit_id} (expected unit {expected_unit_id}) on {port_label} — \
             check the device unit-ID setting; another device on the RS485 bus may be answering"
        );
    }
    let resp_fc = header[1];
    if resp_fc & 0x80 != 0 {
        // Exception frame: [unit, fc|0x80, exception code, CRC lo, CRC hi] (5 bytes total).
        let mut tail = [0u8; 3];
        timeout(io_timeout, stream.read_exact(&mut tail)).await??;
        let mut frame = Vec::with_capacity(5);
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&tail);
        if !verify_crc16(&frame) {
            bail!("Modbus RTU exception frame CRC mismatch on {port_label}");
        }
        return Err(modbus_exception_error(resp_fc & 0x7F, tail[0]));
    }

    // Normal frame: the rest of the PDU (expected length minus the FC byte already read)
    // followed by the 2-byte CRC.
    let rest_len = expected_resp_pdu_len.saturating_sub(1) + 2;
    let mut rest = vec![0u8; rest_len];
    timeout(io_timeout, stream.read_exact(&mut rest)).await??;
    let mut raw = Vec::with_capacity(2 + rest_len);
    raw.extend_from_slice(&header);
    raw.extend_from_slice(&rest);
    if !verify_crc16(&raw) {
        bail!("Modbus RTU CRC mismatch on {port_label}");
    }
    let mut pdu = Vec::with_capacity(expected_resp_pdu_len);
    pdu.push(resp_fc);
    pdu.extend_from_slice(&rest[..expected_resp_pdu_len.saturating_sub(1)]);
    Ok((pdu, raw))
}

async fn rtu_over_tcp_exchange(
    stream: &mut TcpStream,
    unit_id: u8,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    quiet_delay_ms: u64,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut req = Vec::with_capacity(1 + pdu.len() + 2);
    req.push(unit_id);
    req.extend_from_slice(pdu);
    append_crc16(&mut req);

    if quiet_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(quiet_delay_ms)).await;
    }
    timeout(io_timeout, stream.write_all(&req)).await??;

    read_rtu_frame(
        stream,
        unit_id,
        expected_resp_pdu_len,
        io_timeout,
        "RTU-over-TCP",
    )
    .await
}

async fn serial_rtu_exchange(
    serial: &mut SerialStream,
    port: &str,
    unit_id: u8,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    quiet_delay_ms: u64,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut req = Vec::with_capacity(1 + pdu.len() + 2);
    req.push(unit_id);
    req.extend_from_slice(pdu);
    append_crc16(&mut req);

    // tcflush(TCIFLUSH): discard stale/late bytes (e.g. a response
    // that arrived after the previous read timed out, or the tail of
    // a wrong-unit frame) so they cannot poison this transaction.
    // An RTU slave never sends unsolicited frames, so anything
    // already queued before our request is by definition stale.
    let _ = serial.clear(ClearBuffer::Input);
    if quiet_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(quiet_delay_ms)).await;
    }
    timeout(io_timeout, serial.write_all(&req)).await??;

    let result = read_rtu_frame(serial, unit_id, expected_resp_pdu_len, io_timeout, port).await;
    if result.is_err() {
        // Wrong-unit/CRC/timeout: flush whatever tail remains.
        let _ = serial.clear(ClearBuffer::Input);
    }
    result
}

/// Execute a Modbus TCP transaction over a persistent pooled socket.
/// Audit 2.4 error policy, shared by all three transports:
/// - exception response: device answered, link is healthy — keep
///   the socket, never replay, clear the circuit breaker;
/// - stale pooled socket (EOF/reset) on an idempotent read: one
///   reconnect+retry;
/// - any other transport failure (timeout, desync, connect error):
///   drop the socket, no replay, count toward the circuit breaker.
async fn execute_persistent_modbus_tcp(
    host: &str,
    port: u16,
    unit_id: u8,
    pdu: &[u8],
    io_timeout: Duration,
    quiet_delay_ms: u64,
    allow_retry_on_error: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let addr = format!("{host}:{port}");
    let key = format!("tcp:{addr}");
    circuit_check(&key)?;
    let slot = tcp_pool_slot(&key);
    let mut guard = slot.lock().await;

    let reused = guard.is_some();
    if guard.is_none() {
        match connect_tcp(&addr, "Modbus TCP", io_timeout).await {
            Ok(stream) => *guard = Some(stream),
            Err(e) => {
                circuit_record_failure(&key);
                return Err(e);
            }
        }
    }

    match modbus_tcp_exchange(
        guard.as_mut().unwrap(),
        unit_id,
        pdu,
        io_timeout,
        quiet_delay_ms,
    )
    .await
    {
        Ok(res) => {
            circuit_record_healthy(&key);
            Ok(res)
        }
        Err(e) if is_modbus_exception(&e) => {
            circuit_record_healthy(&key);
            Err(e)
        }
        Err(first_err) => {
            *guard = None;
            if !should_retry_stale(reused, allow_retry_on_error, &first_err) {
                circuit_record_failure(&key);
                return Err(first_err);
            }
            let mut fresh = match connect_tcp(&addr, "Modbus TCP", io_timeout).await {
                Ok(stream) => stream,
                Err(e) => {
                    circuit_record_failure(&key);
                    return Err(e);
                }
            };
            match modbus_tcp_exchange(&mut fresh, unit_id, pdu, io_timeout, quiet_delay_ms).await {
                Ok(res) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Ok(res)
                }
                Err(e) if is_modbus_exception(&e) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Err(e)
                }
                Err(e) => {
                    circuit_record_failure(&key);
                    Err(e)
                }
            }
        }
    }
}

/// Execute an RTU-over-TCP transaction over a persistent pooled socket.
/// Same audit 2.4 error policy as [`execute_persistent_modbus_tcp`].
#[allow(clippy::too_many_arguments)]
async fn execute_persistent_rtu_over_tcp(
    host: &str,
    port: u16,
    unit_id: u8,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    quiet_delay_ms: u64,
    allow_retry_on_error: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let addr = format!("{host}:{port}");
    let key = format!("rtu_tcp:{addr}");
    circuit_check(&key)?;
    let slot = tcp_pool_slot(&key);
    let mut guard = slot.lock().await;

    let reused = guard.is_some();
    if guard.is_none() {
        match connect_tcp(&addr, "RTU-over-TCP", io_timeout).await {
            Ok(stream) => *guard = Some(stream),
            Err(e) => {
                circuit_record_failure(&key);
                return Err(e);
            }
        }
    }

    match rtu_over_tcp_exchange(
        guard.as_mut().unwrap(),
        unit_id,
        pdu,
        expected_resp_pdu_len,
        io_timeout,
        quiet_delay_ms,
    )
    .await
    {
        Ok(res) => {
            circuit_record_healthy(&key);
            Ok(res)
        }
        Err(e) if is_modbus_exception(&e) => {
            circuit_record_healthy(&key);
            Err(e)
        }
        Err(first_err) => {
            *guard = None;
            if !should_retry_stale(reused, allow_retry_on_error, &first_err) {
                circuit_record_failure(&key);
                return Err(first_err);
            }
            let mut fresh = match connect_tcp(&addr, "RTU-over-TCP", io_timeout).await {
                Ok(stream) => stream,
                Err(e) => {
                    circuit_record_failure(&key);
                    return Err(e);
                }
            };
            match rtu_over_tcp_exchange(
                &mut fresh,
                unit_id,
                pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
            )
            .await
            {
                Ok(res) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Ok(res)
                }
                Err(e) if is_modbus_exception(&e) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Err(e)
                }
                Err(e) => {
                    circuit_record_failure(&key);
                    Err(e)
                }
            }
        }
    }
}

/// Execute a Modbus RTU transaction over a persistent pooled serial handle.
/// Same audit 2.4 error policy as [`execute_persistent_modbus_tcp`];
/// serial input is tcflush'ed around each exchange (see
/// [`serial_rtu_exchange`]).
#[allow(clippy::too_many_arguments)]
async fn execute_persistent_serial_rtu(
    port: &str,
    baud_rate: u32,
    unit_id: u8,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    quiet_delay_ms: u64,
    allow_retry_on_error: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let key = format!("serial:{port}:{baud_rate}");
    circuit_check(&key)?;
    let slot = serial_pool_slot(&key);
    let mut guard = slot.lock().await;

    let open_port = || {
        tokio_serial::new(port, baud_rate)
            .timeout(io_timeout)
            .open_native_async()
            .map_err(|e| {
                anyhow::Error::new(ModbusConnectError {
                    endpoint: format!("serial {port} at {baud_rate} baud"),
                    timed_out: false,
                    kind: match e.kind() {
                        tokio_serial::ErrorKind::Io(k) => Some(k),
                        tokio_serial::ErrorKind::NoDevice => Some(std::io::ErrorKind::NotFound),
                        _ => None,
                    },
                })
            })
    };

    let reused = guard.is_some();
    if guard.is_none() {
        match open_port() {
            Ok(serial) => *guard = Some(serial),
            Err(e) => {
                circuit_record_failure(&key);
                return Err(e);
            }
        }
    }

    match serial_rtu_exchange(
        guard.as_mut().unwrap(),
        port,
        unit_id,
        pdu,
        expected_resp_pdu_len,
        io_timeout,
        quiet_delay_ms,
    )
    .await
    {
        Ok(res) => {
            circuit_record_healthy(&key);
            Ok(res)
        }
        Err(e) if is_modbus_exception(&e) => {
            circuit_record_healthy(&key);
            Err(e)
        }
        Err(first_err) => {
            if let Some(serial) = guard.as_ref() {
                let _ = serial.clear(ClearBuffer::Input);
            }
            *guard = None;
            if !should_retry_stale(reused, allow_retry_on_error, &first_err) {
                circuit_record_failure(&key);
                return Err(first_err);
            }
            let mut fresh = match open_port() {
                Ok(serial) => serial,
                Err(e) => {
                    circuit_record_failure(&key);
                    return Err(e);
                }
            };
            match serial_rtu_exchange(
                &mut fresh,
                port,
                unit_id,
                pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
            )
            .await
            {
                Ok(res) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Ok(res)
                }
                Err(e) if is_modbus_exception(&e) => {
                    *guard = Some(fresh);
                    circuit_record_healthy(&key);
                    Err(e)
                }
                Err(e) => {
                    let _ = fresh.clear(ClearBuffer::Input);
                    circuit_record_failure(&key);
                    Err(e)
                }
            }
        }
    }
}

/// Read a contiguous block of Modbus holding (FC 0x03) or input (FC 0x04) registers
/// over persistent Modbus TCP, RTU-over-TCP (Waveshare transparent), or direct USB-RS485 serial.
pub async fn read_registers(
    transport: &TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: u64,
    quiet_delay_ms: u64,
) -> Result<(Vec<u16>, Vec<u8>)> {
    if count == 0 || count > 125 {
        bail!("Modbus register read count must be in 1..=125, got {count}");
    }
    let fc: u8 = match space {
        RegisterSpace::Holding => 0x03,
        RegisterSpace::Input => 0x04,
    };
    let io_timeout = Duration::from_millis(timeout_ms.max(200));

    let mut pdu = Vec::with_capacity(5);
    pdu.push(fc);
    pdu.extend_from_slice(&start.to_be_bytes());
    pdu.extend_from_slice(&count.to_be_bytes());
    let expected_resp_pdu_len = 2 + (count as usize * 2);

    match transport {
        TransportConfig::ModbusTcp {
            host,
            port,
            unit_id,
        } => {
            let (resp_pdu, raw) =
                execute_persistent_modbus_tcp(host, *port, *unit_id, &pdu, io_timeout, 0, true)
                    .await?;
            let regs = parse_read_pdu(fc, count, &resp_pdu)?;
            Ok((regs, raw))
        }
        TransportConfig::RtuOverTcp {
            host,
            port,
            unit_id,
        } => {
            let (resp_pdu, raw) = execute_persistent_rtu_over_tcp(
                host,
                *port,
                *unit_id,
                &pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
                true,
            )
            .await?;
            let regs = parse_read_pdu(fc, count, &resp_pdu)?;
            Ok((regs, raw))
        }
        TransportConfig::ModbusRtu {
            port,
            baud_rate,
            unit_id,
        } => {
            let (resp_pdu, raw) = execute_persistent_serial_rtu(
                port,
                *baud_rate,
                *unit_id,
                &pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
                true,
            )
            .await?;
            let regs = parse_read_pdu(fc, count, &resp_pdu)?;
            Ok((regs, raw))
        }
        TransportConfig::PassiveRs485 { .. } => Err(anyhow!(
            "Passive RS485 mode listens for factory dongle frames rather than active polling"
        )),
    }
}

/// Write a single 16-bit holding register (Modbus FC 0x06).
pub async fn write_holding_register(
    transport: &TransportConfig,
    address: u16,
    value: u16,
    timeout_ms: u64,
    quiet_delay_ms: u64,
) -> Result<()> {
    let mut pdu = Vec::with_capacity(5);
    pdu.push(0x06);
    pdu.extend_from_slice(&address.to_be_bytes());
    pdu.extend_from_slice(&value.to_be_bytes());
    let resp_pdu = send_write_pdu(transport, &pdu, 5, timeout_ms, quiet_delay_ms).await?;
    validate_write_response(0x06, address, value, &resp_pdu)
}

/// Write one or more contiguous 16-bit holding registers (FC 0x06 for 1 register, FC 0x10 for >1).
pub async fn write_holding_registers(
    transport: &TransportConfig,
    start: u16,
    values: &[u16],
    timeout_ms: u64,
    quiet_delay_ms: u64,
) -> Result<()> {
    if values.is_empty() || values.len() > 123 {
        bail!(
            "Modbus write register count must be in 1..=123, got {}",
            values.len()
        );
    }
    if values.len() == 1 {
        return write_holding_register(transport, start, values[0], timeout_ms, quiet_delay_ms)
            .await;
    }

    let count = values.len() as u16;
    let byte_count = (values.len() * 2) as u8;
    let mut pdu = Vec::with_capacity(6 + byte_count as usize);
    pdu.push(0x10);
    pdu.extend_from_slice(&start.to_be_bytes());
    pdu.extend_from_slice(&count.to_be_bytes());
    pdu.push(byte_count);
    for v in values {
        pdu.extend_from_slice(&v.to_be_bytes());
    }
    let resp_pdu = send_write_pdu(transport, &pdu, 5, timeout_ms, quiet_delay_ms).await?;
    validate_write_response(0x10, start, count, &resp_pdu)
}

async fn send_write_pdu(
    transport: &TransportConfig,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    timeout_ms: u64,
    quiet_delay_ms: u64,
) -> Result<Vec<u8>> {
    let io_timeout = Duration::from_millis(timeout_ms.max(200));

    match transport {
        TransportConfig::ModbusTcp {
            host,
            port,
            unit_id,
        } => {
            let (resp_pdu, _) = execute_persistent_modbus_tcp(
                host,
                *port,
                *unit_id,
                pdu,
                io_timeout,
                quiet_delay_ms,
                false,
            )
            .await?;
            Ok(resp_pdu)
        }
        TransportConfig::RtuOverTcp {
            host,
            port,
            unit_id,
        } => {
            let (resp_pdu, _) = execute_persistent_rtu_over_tcp(
                host,
                *port,
                *unit_id,
                pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
                false,
            )
            .await?;
            Ok(resp_pdu)
        }
        TransportConfig::ModbusRtu {
            port,
            baud_rate,
            unit_id,
        } => {
            let (resp_pdu, _) = execute_persistent_serial_rtu(
                port,
                *baud_rate,
                *unit_id,
                pdu,
                expected_resp_pdu_len,
                io_timeout,
                quiet_delay_ms,
                false,
            )
            .await?;
            Ok(resp_pdu)
        }
        TransportConfig::PassiveRs485 { .. } => Err(anyhow!(
            "Writes are prohibited on Passive RS485 bus-sniffer transports"
        )),
    }
}

fn validate_write_response(
    expected_fc: u8,
    expected_addr: u16,
    expected_arg: u16,
    pdu: &[u8],
) -> Result<()> {
    if pdu.len() < 2 {
        bail!("Truncated Modbus write response PDU ({} bytes)", pdu.len());
    }
    let resp_fc = pdu[0];
    if resp_fc == (expected_fc | 0x80) {
        if pdu.len() < 2 {
            bail!(
                "Truncated Modbus write exception response PDU ({} bytes)",
                pdu.len()
            );
        }
        return Err(modbus_exception_error(expected_fc, pdu[1]));
    }
    if resp_fc != expected_fc || pdu.len() < 5 {
        bail!(
            "Unexpected Modbus write response FC 0x{:02X} (expected 0x{:02X})",
            resp_fc,
            expected_fc
        );
    }
    let echoed_addr = u16::from_be_bytes([pdu[1], pdu[2]]);
    let echoed_arg = u16::from_be_bytes([pdu[3], pdu[4]]);
    if echoed_addr != expected_addr || echoed_arg != expected_arg {
        bail!(
            "Modbus write echo mismatch: addr {echoed_addr} != {expected_addr}, arg {echoed_arg} != {expected_arg}"
        );
    }
    Ok(())
}

/// Diagnostic register scanner returning address -> value map + hex dump.
/// Counts above the 125-register Modbus read limit are chunked.
pub async fn scan_registers(
    transport: &TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: u64,
) -> Result<ModbusScanResult> {
    scan_registers_inner(transport, space, start, count, timeout_ms, None).await
}

/// Like [`scan_registers`], but every chunk transaction runs under
/// the shared [`BusArbitrator`] so a diagnostic scan can never
/// collide with the poller/write pipeline on the same physical bus
/// (audit 2.4 — the scan endpoint used to bypass it entirely).
/// The lock is per chunk, so polling interleaves between chunks.
pub async fn scan_registers_on_bus(
    transport: &TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: u64,
    arbitrator: &BusArbitrator,
) -> Result<ModbusScanResult> {
    scan_registers_inner(transport, space, start, count, timeout_ms, Some(arbitrator)).await
}

async fn scan_registers_inner(
    transport: &TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: u64,
    arbitrator: Option<&BusArbitrator>,
) -> Result<ModbusScanResult> {
    if count == 0 || count > 256 {
        bail!("Modbus scan count must be in 1..=256, got {count}");
    }
    let t0 = Instant::now();
    let mut map = BTreeMap::new();
    let mut raw_all: Vec<u8> = Vec::new();
    let mut done: u16 = 0;
    while done < count {
        let chunk = (count - done).min(125);
        let chunk_start = start.wrapping_add(done);
        let (regs, raw) = match arbitrator {
            Some(arb) => {
                let _guard = arb.lock_bus(transport).await;
                read_registers(transport, space, chunk_start, chunk, timeout_ms, 20).await?
            }
            None => read_registers(transport, space, chunk_start, chunk, timeout_ms, 20).await?,
        };
        for (idx, val) in regs.into_iter().enumerate() {
            map.insert(chunk_start.wrapping_add(idx as u16), val);
        }
        raw_all.extend_from_slice(&raw);
        done += chunk;
    }
    let latency_ms = t0.elapsed().as_millis() as u64;
    let raw_hex = raw_all
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(ModbusScanResult {
        space,
        start,
        count,
        latency_ms,
        registers: map,
        raw_hex,
    })
}

fn parse_read_pdu(expected_fc: u8, count: u16, pdu: &[u8]) -> Result<Vec<u16>> {
    if pdu.len() < 2 {
        bail!("Truncated Modbus PDU ({} bytes)", pdu.len());
    }
    let resp_fc = pdu[0];
    if resp_fc == (expected_fc | 0x80) {
        if pdu.len() < 2 {
            bail!(
                "Truncated Modbus exception response PDU ({} bytes)",
                pdu.len()
            );
        }
        return Err(modbus_exception_error(expected_fc, pdu[1]));
    }
    if resp_fc != expected_fc {
        bail!(
            "Unexpected Modbus function code: expected 0x{:02X}, got 0x{:02X}",
            expected_fc,
            resp_fc
        );
    }
    let byte_count = pdu[1] as usize;
    let expected_bytes = (count as usize) * 2;
    if byte_count != expected_bytes || pdu.len() < 2 + byte_count {
        bail!(
            "Unexpected Modbus byte count: expected {}, got {} (pdu len {})",
            expected_bytes,
            byte_count,
            pdu.len()
        );
    }
    let mut regs = Vec::with_capacity(count as usize);
    let (chunks, _) = pdu[2..2 + byte_count].as_chunks::<2>();
    for chunk in chunks {
        regs.push(u16::from_be_bytes(*chunk));
    }
    Ok(regs)
}

/// Shared register bank for virtual Modbus TCP hardware simulators & integration tests.
#[derive(Debug, Default)]
pub struct RegisterBank {
    pub input: BTreeMap<u16, u16>,
    pub holding: BTreeMap<u16, u16>,
}

/// Run a lightweight real Modbus TCP server backed by `RegisterBank`.
/// Handles FC 0x03 (holding), FC 0x04 (input), FC 0x06 (write single holding),
/// and FC 0x10 (write multiple holding).
pub async fn serve_modbus_tcp(bind_addr: &str, bank: Arc<RwLock<RegisterBank>>) -> Result<()> {
    let listener = TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("Failed binding Modbus TCP server on {bind_addr}"))?;
    tracing::info!("Modbus TCP virtual device listening on {bind_addr}");

    loop {
        let (mut socket, _peer) = listener.accept().await?;
        let bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let mut mbap = [0u8; 7];
            while socket.read_exact(&mut mbap).await.is_ok() {
                let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                let unit_id = mbap[6];
                if !(2..=260).contains(&length) {
                    break;
                }
                let mut pdu = vec![0u8; length - 1];
                if socket.read_exact(&mut pdu).await.is_err() {
                    break;
                }
                let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                let resp_len = (resp_pdu.len() + 1) as u16;
                let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                frame.extend_from_slice(&tx_id.to_be_bytes());
                frame.extend_from_slice(&0u16.to_be_bytes());
                frame.extend_from_slice(&resp_len.to_be_bytes());
                frame.push(unit_id);
                frame.extend_from_slice(&resp_pdu);
                if socket.write_all(&frame).await.is_err() {
                    break;
                }
            }
        });
    }
}

async fn handle_server_pdu(pdu: &[u8], bank: &Arc<RwLock<RegisterBank>>) -> Vec<u8> {
    if pdu.is_empty() {
        return vec![0x80, 0x01];
    }
    let fc = pdu[0];
    match fc {
        0x03 | 0x04 if pdu.len() >= 5 => {
            let start = u16::from_be_bytes([pdu[1], pdu[2]]);
            let count = u16::from_be_bytes([pdu[3], pdu[4]]);
            if count == 0 || count > 125 {
                return vec![fc | 0x80, 0x03];
            }
            let guard = bank.read().await;
            let map = if fc == 0x03 {
                &guard.holding
            } else {
                &guard.input
            };
            let mut resp = Vec::with_capacity(2 + count as usize * 2);
            resp.push(fc);
            resp.push((count * 2) as u8);
            for offset in 0..count {
                let val = map.get(&start.wrapping_add(offset)).copied().unwrap_or(0);
                resp.extend_from_slice(&val.to_be_bytes());
            }
            resp
        }
        0x06 if pdu.len() >= 5 => {
            let addr = u16::from_be_bytes([pdu[1], pdu[2]]);
            let val = u16::from_be_bytes([pdu[3], pdu[4]]);
            let mut guard = bank.write().await;
            guard.holding.insert(addr, val);
            pdu[..5].to_vec()
        }
        0x10 if pdu.len() >= 6 => {
            let start = u16::from_be_bytes([pdu[1], pdu[2]]);
            let count = u16::from_be_bytes([pdu[3], pdu[4]]);
            let byte_count = pdu[5] as usize;
            if count == 0
                || count > 123
                || byte_count != (count as usize * 2)
                || pdu.len() < 6 + byte_count
            {
                return vec![fc | 0x80, 0x03];
            }
            let mut guard = bank.write().await;
            let (chunks, _) = pdu[6..6 + byte_count].as_chunks::<2>();
            for (idx, chunk) in chunks.iter().enumerate() {
                let val = u16::from_be_bytes(*chunk);
                guard.holding.insert(start.wrapping_add(idx as u16), val);
            }
            pdu[..5].to_vec()
        }
        _ => vec![fc | 0x80, 0x01],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn modbus_tcp_roundtrip_client_and_server() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            b.input.insert(100, 2405); // 240.5 V
            b.input.insert(101, 6000); // 60.00 Hz
            b.holding.insert(200, 82); // 82% SOC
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

        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        let (in_regs, _) = read_registers(&transport, RegisterSpace::Input, 100, 2, 1000, 0)
            .await
            .unwrap();
        assert_eq!(in_regs, vec![2405, 6000]);

        let (hold_regs, _) = read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(hold_regs, vec![82]);

        // FC 0x06 single write + readback
        write_holding_register(&transport, 200, 95, 1000, 0)
            .await
            .unwrap();
        let (verify1, _) = read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(verify1, vec![95]);

        // FC 0x10 multi-register write + readback
        write_holding_registers(&transport, 300, &[0x0001, 0x2345], 1000, 0)
            .await
            .unwrap();
        let (verify2, _) = read_registers(&transport, RegisterSpace::Holding, 300, 2, 1000, 0)
            .await
            .unwrap();
        assert_eq!(verify2, vec![0x0001, 0x2345]);
    }

    #[tokio::test]
    async fn modbus_tcp_reuses_persistent_connection_and_reconnects_on_drop() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        bank.write().await.holding.insert(10, 4242);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = Arc::clone(&accepts);
        let srv_bank = Arc::clone(&bank);

        // First connection serves 3 requests then closes; second serves indefinitely.
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let conn_num = accepts_srv.fetch_add(1, Ordering::SeqCst) + 1;
                let bank = Arc::clone(&srv_bank);
                tokio::spawn(async move {
                    let mut served = 0usize;
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let unit_id = mbap[6];
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                        let resp_len = (resp_pdu.len() + 1) as u16;
                        let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&resp_len.to_be_bytes());
                        frame.push(unit_id);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                        served += 1;
                        if conn_num == 1 && served >= 3 {
                            // Force-close after 3rd response to exercise automatic reconnect
                            let _ = socket.shutdown().await;
                            break;
                        }
                    }
                });
            }
        });

        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };

        // 3 reads must reuse a single persistent TCP connection
        for _ in 0..3 {
            let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 1000, 0)
                .await
                .unwrap();
            assert_eq!(regs, vec![4242]);
        }
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "3 sequential Modbus TCP reads must reuse 1 persistent TCP connection"
        );

        // Give server a moment to close socket 1, then next read must transparently reconnect once
        tokio::time::sleep(Duration::from_millis(30)).await;
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![4242]);
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            2,
            "Dropped persistent connection must reconnect transparently on next read"
        );
    }

    #[test]
    fn next_tx_id_skips_zero_on_wraparound() {
        MODBUS_TX_ID.store(u16::MAX, Ordering::SeqCst);
        let ids: Vec<u16> = (0..5).map(|_| next_tx_id()).collect();
        assert!(
            ids.iter().all(|&id| id != 0),
            "next_tx_id must never return 0 across u16::MAX wraparound, got {ids:?}"
        );
    }

    #[tokio::test]
    async fn modbus_tcp_write_does_not_replay_after_response_drop() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        bank.write().await.holding.insert(10, 100);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let writes_received = Arc::new(AtomicUsize::new(0));
        let writes_srv = Arc::clone(&writes_received);
        let srv_bank = Arc::clone(&bank);

        // Server handles reads normally (warming the persistent TCP pool), then on a write
        // PDU (FC 0x06) commits the write and drops the socket without sending a reply.
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let writes = Arc::clone(&writes_srv);
                let bank = Arc::clone(&srv_bank);
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let unit_id = mbap[6];
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        if pdu[0] == 0x06 || pdu[0] == 0x10 {
                            writes.fetch_add(1, Ordering::SeqCst);
                            let _ = handle_server_pdu(&pdu, &bank).await;
                            // Drop socket without replying — simulates inverter committing write
                            // before a network hiccup/timeout.
                            let _ = socket.shutdown().await;
                            break;
                        }
                        let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                        let resp_len = (resp_pdu.len() + 1) as u16;
                        let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&resp_len.to_be_bytes());
                        frame.push(unit_id);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };

        // Warm persistent TCP socket so `reused == true` on the write call
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 500, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![100]);

        // Write fails because server closed without replying — MUST NOT replay a second time!
        let err = write_holding_register(&transport, 10, 200, 500, 0).await;
        assert!(err.is_err());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            writes_received.load(Ordering::SeqCst),
            1,
            "Modbus write must NOT be replayed after socket drop/timeout"
        );
    }

    // ---- Item #23: RTU exception frames + unit-ID validation ----

    #[test]
    fn modbus_exception_names_cover_common_codes() {
        assert_eq!(modbus_exception_name(0x01), "Illegal Function");
        assert_eq!(modbus_exception_name(0x02), "Illegal Data Address");
        assert_eq!(modbus_exception_name(0x03), "Illegal Data Value");
        assert_eq!(modbus_exception_name(0x04), "Server Device Failure");
        assert_eq!(
            modbus_exception_name(0x0B),
            "Gateway Target Device Failed to Respond"
        );
        assert_eq!(modbus_exception_name(0x7F), "Unknown exception");

        let err = modbus_exception_error(0x03, 0x02).to_string();
        assert!(
            err.contains("0x02"),
            "error names the exception code: {err}"
        );
        assert!(
            err.contains("Illegal Data Address"),
            "error names the cause: {err}"
        );
        assert!(
            err.contains("0x03"),
            "error names the requested function: {err}"
        );
        assert!(
            err.contains("register map"),
            "error hints at the likely fix: {err}"
        );
    }

    fn rtu_frame(unit: u8, pdu: &[u8]) -> Vec<u8> {
        let mut frame = vec![unit];
        frame.extend_from_slice(pdu);
        append_crc16(&mut frame);
        frame
    }

    #[tokio::test]
    async fn rtu_frame_valid_response_passes_through() {
        let (mut client, mut device) = tokio::io::duplex(1024);
        let frame = rtu_frame(1, &[0x03, 0x02, 0x09, 0x65]); // 2405 = 240.5 V
        device.write_all(&frame).await.unwrap();
        let (pdu, raw) = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
            .await
            .unwrap();
        assert_eq!(pdu, vec![0x03, 0x02, 0x09, 0x65]);
        assert_eq!(raw, frame);
    }

    #[tokio::test]
    async fn rtu_frame_exception_surfaces_named_error() {
        let (mut client, mut device) = tokio::io::duplex(1024);
        let frame = rtu_frame(1, &[0x83, 0x02]); // FC 0x03 + 0x80, Illegal Data Address
        device.write_all(&frame).await.unwrap();
        let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Illegal Data Address"), "named cause: {msg}");
        assert!(msg.contains("0x02"), "exception code: {msg}");
    }

    #[tokio::test]
    async fn rtu_frame_exception_with_bad_crc_is_rejected() {
        let (mut client, mut device) = tokio::io::duplex(1024);
        let mut frame = rtu_frame(1, &[0x83, 0x02]);
        let last = frame.len() - 1;
        frame[last] ^= 0xFF; // corrupt CRC
        device.write_all(&frame).await.unwrap();
        let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("CRC mismatch"), "{}", err);
    }

    #[tokio::test]
    async fn rtu_frame_wrong_unit_id_is_rejected() {
        let (mut client, mut device) = tokio::io::duplex(1024);
        // Valid frame, but from unit 7 while unit 1 was requested.
        let frame = rtu_frame(7, &[0x03, 0x02, 0x09, 0x65]);
        device.write_all(&frame).await.unwrap();
        let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("wrong unit ID 7"),
            "names the responder: {msg}"
        );
        assert!(
            msg.contains("expected unit 1"),
            "names the expectation: {msg}"
        );
    }

    /// Fake RTU-over-TCP device: reads each 8-byte request and replies with `respond(req)`.
    async fn spawn_rtu_over_tcp_server<F>(respond: F) -> u16
    where
        F: Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let respond = Arc::new(respond);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let respond = Arc::clone(&respond);
                tokio::spawn(async move {
                    let mut req = [0u8; 8];
                    while socket.read_exact(&mut req).await.is_ok() {
                        let resp = respond(&req);
                        if socket.write_all(&resp).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        port
    }

    fn rtu_transport(port: u16) -> TransportConfig {
        TransportConfig::RtuOverTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        }
    }

    #[tokio::test]
    async fn rtu_over_tcp_exception_frame_returns_named_error_not_timeout() {
        let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x83, 0x02])).await;
        let t0 = Instant::now();
        let err = read_registers(&rtu_transport(port), RegisterSpace::Input, 100, 1, 1000, 0)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Illegal Data Address"), "named cause: {msg}");
        assert!(
            t0.elapsed() < Duration::from_millis(900),
            "exception frame must fail fast, not wait out the 1000 ms read timeout (took {:?})",
            t0.elapsed()
        );
    }

    #[tokio::test]
    async fn rtu_over_tcp_wrong_unit_id_is_rejected() {
        let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(7, &[0x03, 0x02, 0x09, 0x65])).await;
        let err = read_registers(&rtu_transport(port), RegisterSpace::Input, 100, 1, 1000, 0)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("wrong unit ID 7"),
            "names the responder: {msg}"
        );
        assert!(
            msg.contains("expected unit 1"),
            "names the expectation: {msg}"
        );
    }

    #[tokio::test]
    async fn rtu_over_tcp_valid_frame_passes_through() {
        let port =
            spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x03, 0x04, 0x09, 0x65, 0x17, 0x70]))
                .await;
        let (regs, _) = read_registers(
            &rtu_transport(port),
            RegisterSpace::Holding,
            100,
            2,
            1000,
            0,
        )
        .await
        .unwrap();
        assert_eq!(regs, vec![2405, 6000]);
    }

    #[tokio::test]
    async fn rtu_over_tcp_write_exception_returns_named_error() {
        let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x86, 0x03])).await;
        let err = write_holding_register(&rtu_transport(port), 200, 95, 1000, 0)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Illegal Data Value"), "named cause: {msg}");
        assert!(msg.contains("0x03"), "exception code: {msg}");
    }

    #[tokio::test]
    async fn modbus_tcp_wrong_unit_id_is_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        // Valid PDU, but the MBAP unit ID (9) is not the requested unit (1).
                        let resp_pdu = vec![0x03, 0x02, 0x09, 0x65];
                        let resp_len = (resp_pdu.len() + 1) as u16;
                        let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&resp_len.to_be_bytes());
                        frame.push(9);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        let err = read_registers(&transport, RegisterSpace::Input, 100, 1, 1000, 0)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("wrong unit ID 9"),
            "names the responder: {msg}"
        );
        assert!(
            msg.contains("expected unit 1"),
            "names the expectation: {msg}"
        );
    }
    #[test]
    fn modbus_pool_is_capped_and_evicts_idle() {
        static TEST_POOL: ConnPool<u8> = OnceLock::new();
        for i in 0..(MAX_MODBUS_POOL_ENTRIES + 20) {
            let _ = pool_slot(&TEST_POOL, &format!("tcp:10.0.0.{i}:502"));
        }
        let len = TEST_POOL.get().unwrap().lock().unwrap().len();
        assert!(len <= MAX_MODBUS_POOL_ENTRIES, "pool len {len}");
        // Same key returns the same slot.
        let a = pool_slot(&TEST_POOL, "tcp:10.0.0.1:502");
        let b = pool_slot(&TEST_POOL, "tcp:10.0.0.1:502");
        assert!(Arc::ptr_eq(&a, &b));
    }
    // ---- Phase 1.3 (audit 2.4): exception vs transport, backoff ----

    #[test]
    fn circuit_cooldown_escalates_and_caps() {
        assert_eq!(circuit_cooldown(0), Duration::ZERO);
        assert_eq!(circuit_cooldown(2), Duration::ZERO);
        assert_eq!(circuit_cooldown(3), Duration::from_secs(1));
        assert_eq!(circuit_cooldown(4), Duration::from_secs(2));
        assert_eq!(circuit_cooldown(5), Duration::from_secs(4));
        assert_eq!(circuit_cooldown(100), CIRCUIT_MAX_COOLDOWN);
        let exc = modbus_exception_error(0x03, 0x02);
        assert!(is_modbus_exception(&exc));
        assert!(!is_modbus_connect_error(&exc));
        assert!(!should_retry_stale(true, true, &exc));
    }

    /// Simulator exception must keep the pooled socket: the next read
    /// succeeds on the *same* connection (accepts stays 1) instead
    /// of drop+reconnect+replay.
    #[tokio::test]
    async fn rtu_exception_keeps_socket_and_next_read_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = Arc::clone(&accepts);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut req = [0u8; 8];
                    while socket.read_exact(&mut req).await.is_ok() {
                        let start = u16::from_be_bytes([req[2], req[3]]);
                        let resp = if start == 999 {
                            rtu_frame(1, &[0x83, 0x02]) // Illegal Data Address
                        } else {
                            rtu_frame(1, &[0x03, 0x02, 0x09, 0x65])
                        };
                        if socket.write_all(&resp).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let transport = rtu_transport(port);
        let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 1000, 0)
            .await
            .unwrap_err();
        assert!(is_modbus_exception(&err), "typed exception: {err}");
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![2405]);
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "exception must not drop the healthy pooled socket"
        );
    }

    #[tokio::test]
    async fn tcp_exception_keeps_socket() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        bank.write().await.holding.insert(100, 2405);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = Arc::clone(&accepts);
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                let bank = Arc::clone(&srv_bank);
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                        let resp_pdu = if start == 999 {
                            vec![0x83, 0x02]
                        } else {
                            handle_server_pdu(&pdu, &bank).await
                        };
                        let resp_len = (resp_pdu.len() + 1) as u16;
                        let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&resp_len.to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 1000, 0)
            .await
            .unwrap_err();
        assert!(is_modbus_exception(&err), "typed exception: {err}");
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![2405]);
        assert_eq!(accepts.load(Ordering::SeqCst), 1);
    }

    /// Reconnect storm bound: a device that accepts then drops every
    /// connection gets at most CIRCUIT_FAILURE_THRESHOLD attempts,
    /// then reads fail fast as circuit-open without new connects.
    #[tokio::test]
    async fn reconnect_storm_is_bounded_by_circuit_breaker() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = Arc::clone(&accepts);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                accepts_srv.fetch_add(1, Ordering::SeqCst);
                drop(socket); // accept then immediately drop
            }
        });
        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        let t0 = Instant::now();
        let mut circuit_open_seen = 0;
        for _ in 0..10 {
            let err = read_registers(&transport, RegisterSpace::Holding, 100, 1, 300, 0)
                .await
                .unwrap_err();
            if is_modbus_circuit_open(&err) {
                circuit_open_seen += 1;
            }
        }
        assert!(
            accepts.load(Ordering::SeqCst) <= CIRCUIT_FAILURE_THRESHOLD as usize,
            "10 polls against a dropping device must not mean 10 reconnects, got {}",
            accepts.load(Ordering::SeqCst)
        );
        assert!(
            circuit_open_seen >= 7,
            "later polls fail fast: {circuit_open_seen}"
        );
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "fail-fast, took {:?}",
            t0.elapsed()
        );
    }

    /// A read timeout on a reused socket is not replayed: one
    /// request, ~one timeout, socket dropped for the next poll.
    #[tokio::test]
    async fn timeout_on_reused_socket_is_not_replayed() {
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
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        requests.fetch_add(1, Ordering::SeqCst);
                        let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                        if start == 999 {
                            continue; // never reply: client must time out once
                        }
                        let resp_pdu = vec![0x03, 0x02, 0x09, 0x65];
                        let mut frame = Vec::with_capacity(9);
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&5u16.to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        // Warm the pooled socket.
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 500, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![2405]);
        let before = requests.load(Ordering::SeqCst);
        let t0 = Instant::now();
        let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 300, 0)
            .await
            .unwrap_err();
        assert!(!is_modbus_exception(&err));
        assert_eq!(
            requests.load(Ordering::SeqCst) - before,
            1,
            "timed-out read must not be replayed on a fresh socket"
        );
        assert!(
            t0.elapsed() < Duration::from_millis(550),
            "one 300ms timeout, not two: {:?}",
            t0.elapsed()
        );
    }

    /// Scan collision: while another holder owns the bus lock, a
    /// scan on the same bus sends nothing; after release it runs,
    /// chunking 200 registers into 125+75.
    #[tokio::test]
    async fn scan_waits_for_bus_arbitrator_and_chunks() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            for i in 0..200u16 {
                b.holding.insert(1000 + i, i);
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_srv = Arc::clone(&requests);
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let requests = Arc::clone(&requests_srv);
                let bank = Arc::clone(&srv_bank);
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        requests.fetch_add(1, Ordering::SeqCst);
                        let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                        let resp_len = (resp_pdu.len() + 1) as u16;
                        let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                        frame.extend_from_slice(&tx_id.to_be_bytes());
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&resp_len.to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp_pdu);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let transport = TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port,
            unit_id: 1,
        };
        let arb = BusArbitrator::new();
        let held = arb.lock_bus(&transport).await;
        let scan_arb = arb.clone();
        let scan_transport = transport.clone();
        let scan = tokio::spawn(async move {
            scan_registers_on_bus(
                &scan_transport,
                RegisterSpace::Holding,
                1000,
                200,
                1000,
                &scan_arb,
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(
            requests.load(Ordering::SeqCst),
            0,
            "scan must not touch the bus while the arbitrator is held"
        );
        drop(held);
        let res = scan.await.unwrap().unwrap();
        assert_eq!(res.registers.len(), 200);
        assert_eq!(res.registers.get(&1199), Some(&199));
        assert_eq!(
            requests.load(Ordering::SeqCst),
            2,
            "200 registers chunk into 125+75 transactions"
        );
    }
}
