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
use tokio_serial::{SerialPortBuilderExt, SerialStream};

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

fn tcp_pool_slot(key: &str) -> Arc<AsyncMutex<Option<TcpStream>>> {
    let map_lock = TCP_POOL.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap();
    map.entry(key.to_string())
        .or_insert_with(|| Arc::new(AsyncMutex::new(None)))
        .clone()
}

fn serial_pool_slot(key: &str) -> Arc<AsyncMutex<Option<SerialStream>>> {
    let map_lock = SERIAL_POOL.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap();
    map.entry(key.to_string())
        .or_insert_with(|| Arc::new(AsyncMutex::new(None)))
        .clone()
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

async fn connect_tcp(addr: &str, label: &str, io_timeout: Duration) -> Result<TcpStream> {
    let stream = timeout(io_timeout, TcpStream::connect(addr))
        .await
        .with_context(|| format!("Timeout connecting {label} {addr}"))?
        .with_context(|| format!("Failed connecting {label} {addr}"))?;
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

    let expected_len = 1 + expected_resp_pdu_len + 2;
    let mut resp = vec![0u8; expected_len];
    timeout(io_timeout, stream.read_exact(&mut resp)).await??;
    if !verify_crc16(&resp) {
        bail!("Modbus RTU-over-TCP CRC mismatch");
    }
    Ok((resp[1..resp.len() - 2].to_vec(), resp))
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

    if quiet_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(quiet_delay_ms)).await;
    }
    timeout(io_timeout, serial.write_all(&req)).await??;

    let expected_len = 1 + expected_resp_pdu_len + 2;
    let mut resp = vec![0u8; expected_len];
    timeout(io_timeout, serial.read_exact(&mut resp)).await??;
    if !verify_crc16(&resp) {
        bail!("Modbus RTU CRC mismatch on {port}");
    }
    Ok((resp[1..resp.len() - 2].to_vec(), resp))
}

/// Execute a Modbus TCP transaction over a persistent pooled socket.
/// Only retries on a stale socket when `allow_retry_on_error` is true (idempotent reads);
/// writes drop the broken socket and surface the error without risking double-execution.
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
    let slot = tcp_pool_slot(&format!("tcp:{addr}"));
    let mut guard = slot.lock().await;

    let reused = guard.is_some();
    if guard.is_none() {
        *guard = Some(connect_tcp(&addr, "Modbus TCP", io_timeout).await?);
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
        Ok(res) => Ok(res),
        Err(first_err) => {
            *guard = None;
            if !reused || !allow_retry_on_error {
                return Err(first_err);
            }
            // Cached socket went stale on an idempotent read — reconnect once and retry cleanly
            let mut fresh = connect_tcp(&addr, "Modbus TCP", io_timeout).await?;
            match modbus_tcp_exchange(&mut fresh, unit_id, pdu, io_timeout, quiet_delay_ms).await {
                Ok(res) => {
                    *guard = Some(fresh);
                    Ok(res)
                }
                Err(e) => Err(e),
            }
        }
    }
}

/// Execute an RTU-over-TCP transaction over a persistent pooled socket.
/// Only retries on error when `allow_retry_on_error` is true (idempotent reads).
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
    let slot = tcp_pool_slot(&format!("rtu_tcp:{addr}"));
    let mut guard = slot.lock().await;

    let reused = guard.is_some();
    if guard.is_none() {
        *guard = Some(connect_tcp(&addr, "RTU-over-TCP", io_timeout).await?);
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
        Ok(res) => Ok(res),
        Err(first_err) => {
            *guard = None;
            if !reused || !allow_retry_on_error {
                return Err(first_err);
            }
            let mut fresh = connect_tcp(&addr, "RTU-over-TCP", io_timeout).await?;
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
                    Ok(res)
                }
                Err(e) => Err(e),
            }
        }
    }
}

/// Execute a Modbus RTU transaction over a persistent pooled serial handle.
/// Only retries on error when `allow_retry_on_error` is true (idempotent reads).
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
    let slot = serial_pool_slot(&format!("serial:{port}:{baud_rate}"));
    let mut guard = slot.lock().await;

    let open_port = || {
        tokio_serial::new(port, baud_rate)
            .timeout(io_timeout)
            .open_native_async()
            .with_context(|| format!("Failed opening serial port {port} at {baud_rate} baud"))
    };

    let reused = guard.is_some();
    if guard.is_none() {
        *guard = Some(open_port()?);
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
        Ok(res) => Ok(res),
        Err(first_err) => {
            *guard = None;
            if !reused || !allow_retry_on_error {
                return Err(first_err);
            }
            let mut fresh = open_port()?;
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
                    Ok(res)
                }
                Err(e) => Err(e),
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
        bail!("Modbus write exception response: code 0x{:02X}", pdu[1]);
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
pub async fn scan_registers(
    transport: &TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: u64,
) -> Result<ModbusScanResult> {
    let t0 = Instant::now();
    let (regs, raw) = read_registers(transport, space, start, count, timeout_ms, 20).await?;
    let latency_ms = t0.elapsed().as_millis() as u64;
    let mut map = BTreeMap::new();
    for (idx, val) in regs.into_iter().enumerate() {
        map.insert(start.wrapping_add(idx as u16), val);
    }
    let raw_hex = raw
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
        bail!("Modbus exception response: code 0x{:02X}", pdu[1]);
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
            if count == 0 || count > 123 || byte_count != (count as usize * 2) || pdu.len() < 6 + byte_count {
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
        let (in_regs, _) =
            read_registers(&transport, RegisterSpace::Input, 100, 2, 1000, 0)
                .await
                .unwrap();
        assert_eq!(in_regs, vec![2405, 6000]);

        let (hold_regs, _) =
            read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
                .await
                .unwrap();
        assert_eq!(hold_regs, vec![82]);

        // FC 0x06 single write + readback
        write_holding_register(&transport, 200, 95, 1000, 0)
            .await
            .unwrap();
        let (verify1, _) =
            read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
                .await
                .unwrap();
        assert_eq!(verify1, vec![95]);

        // FC 0x10 multi-register write + readback
        write_holding_registers(&transport, 300, &[0x0001, 0x2345], 1000, 0)
            .await
            .unwrap();
        let (verify2, _) =
            read_registers(&transport, RegisterSpace::Holding, 300, 2, 1000, 0)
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
}
