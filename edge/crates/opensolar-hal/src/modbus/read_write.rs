#[allow(unused_imports)]
use super::*;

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
pub(super) async fn send_write_pdu(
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
pub(super) fn validate_write_response(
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
