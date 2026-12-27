#[allow(unused_imports)]
use super::*;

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
pub(super) async fn scan_registers_inner(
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
pub(super) fn parse_read_pdu(expected_fc: u8, count: u16, pdu: &[u8]) -> Result<Vec<u16>> {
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
