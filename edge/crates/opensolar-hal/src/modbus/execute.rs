#[allow(unused_imports)]
use super::*;

/// Execute an RTU-over-TCP transaction over a persistent pooled socket.
/// Same audit 2.4 error policy as [`execute_persistent_modbus_tcp`].
#[allow(clippy::too_many_arguments)]
pub(super) async fn execute_persistent_rtu_over_tcp(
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
    let key = rtu_tcp_circuit_key(&addr, unit_id);
    let slot = tcp_pool_slot(&format!("rtu_tcp:{addr}"));
    let mut guard = slot.lock().await;
    // After the slot lock: one half-open trial at a time (§3.7#4).
    circuit_check(&key)?;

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
pub(super) async fn execute_persistent_serial_rtu(
    port: &str,
    baud_rate: u32,
    unit_id: u8,
    pdu: &[u8],
    expected_resp_pdu_len: usize,
    io_timeout: Duration,
    quiet_delay_ms: u64,
    allow_retry_on_error: bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let key = serial_circuit_key(port, baud_rate, unit_id);
    let slot = serial_pool_slot(&format!("serial:{port}:{baud_rate}"));
    let mut guard = slot.lock().await;
    // After the slot lock: one half-open trial at a time (§3.7#4).
    circuit_check(&key)?;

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
