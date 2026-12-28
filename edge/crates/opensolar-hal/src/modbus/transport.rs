#[allow(unused_imports)]
use super::*;

pub(super) async fn connect_tcp(
    addr: &str,
    label: &str,
    io_timeout: Duration,
) -> Result<TcpStream> {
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
pub(super) async fn modbus_tcp_exchange(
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
pub(super) async fn read_rtu_frame<R>(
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
pub(super) async fn rtu_over_tcp_exchange(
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
pub(super) async fn serial_rtu_exchange(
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
    // tcflush(TCIFLUSH) AFTER the quiet delay (audit-verification
    // §3.7#4): discard stale/late bytes (e.g. a response that
    // arrived after the previous read timed out, or the tail of a
    // wrong-unit frame) so they cannot poison this transaction.
    // Flushing before the delay let tail bytes arriving during the
    // quiet window survive into the next read. An RTU slave never
    // sends unsolicited frames, so anything already queued before
    // our request is by definition stale.
    let _ = serial.clear(ClearBuffer::Input);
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
pub(super) async fn execute_persistent_modbus_tcp(
    host: &str,
    port: u16,
    unit_id: u8,
    pdu: &[u8],
    io_timeout: Duration,
    quiet_delay_ms: u64,
    allow_retry_on_error: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let addr = format!("{host}:{port}");
    let key = tcp_circuit_key(&addr, unit_id);
    let slot = tcp_pool_slot(&format!("tcp:{addr}"));
    let mut guard = slot.lock().await;
    // Circuit check AFTER the slot lock (§3.7#4): checking before
    // let every queued caller pass a half-open breaker together;
    // serialized here, exactly one trial goes through and the rest
    // re-check against its recorded outcome.
    circuit_check(&key)?;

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
