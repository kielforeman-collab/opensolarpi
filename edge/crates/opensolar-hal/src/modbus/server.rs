#[allow(unused_imports)]
use super::*;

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
pub(super) async fn handle_server_pdu(pdu: &[u8], bank: &Arc<RwLock<RegisterBank>>) -> Vec<u8> {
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
