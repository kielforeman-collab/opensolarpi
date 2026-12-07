//! Victron VE.Direct serial reader.
//!
//! The VE.Direct text protocol streams newline-delimited `KEY\tVALUE` blocks
//! at 19200 baud 8N1, each block ending with a `Checksum\t<byte>` line whose
//! mod-256 sum over the whole block is 0x00. This module only moves bytes:
//! parsing and decoding live in `opensolar-offgrid::shunt_parallel`
//! (`parse_vedirect_block` / `decode_vedirect_shunt`), which is the single
//! source of truth for the frame format — nothing about the format is
//! re-invented here.

use anyhow::{bail, Context, Result};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::time::timeout;
use tokio_serial::SerialPortBuilderExt;

/// VE.Direct text protocol baud rate (8N1, no flow control).
pub const VEDIRECT_BAUD_RATE: u32 = 19200;

/// A VE.Direct block is ~200 bytes and arrives about once a second; anything
/// much larger without a checksum line is stale/garbled stream data.
const MAX_BUFFER_BYTES: usize = 4096;

/// Find the length of the first complete VE.Direct block in `buf`, if any.
///
/// A block starts with `\r\n` and ends with the checksum byte that follows
/// the `Checksum\t` marker. Leading garbage before the first `\r\n` is
/// skipped, so a stream opened mid-block still yields the next whole block.
/// Returns `None` when no complete block is buffered yet.
pub fn extract_complete_vedirect_block(buf: &[u8]) -> Option<usize> {
    let start = find_subslice(buf, b"\r\n")?;
    let after_start = &buf[start..];
    let checksum_at = find_subslice(after_start, b"\nChecksum\t")?;
    let checksum_byte = checksum_at + b"\nChecksum\t".len();
    if checksum_byte >= after_start.len() {
        return None; // marker present but the checksum byte has not arrived yet
    }
    Some(start + checksum_byte + 1)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Read one complete VE.Direct block from a serial port.
///
/// Opens the port at 19200 baud 8N1, discards any partial block already in
/// flight (so the returned block is whole, not truncated mid-stream), then
/// captures the next complete block. Fails on timeout, EOF, or a port that
/// cannot be opened — callers fall back to fused inverter/BMS telemetry.
pub async fn read_vedirect_block(port: &str, io_timeout: Duration) -> Result<Vec<u8>> {
    let stream = tokio_serial::new(port, VEDIRECT_BAUD_RATE)
        .timeout(io_timeout)
        .open_native_async()
        .with_context(|| {
            format!("Failed opening VE.Direct serial port {port} at {VEDIRECT_BAUD_RATE} baud")
        })?;
    read_vedirect_block_from_stream(stream, port, io_timeout).await
}

/// Stream-oriented core of [`read_vedirect_block`], generic over the byte
/// source so tests can drive it with an in-memory stream instead of hardware.
pub async fn read_vedirect_block_from_stream<R>(
    mut stream: R,
    port_label: &str,
    io_timeout: Duration,
) -> Result<Vec<u8>>
where
    R: AsyncReadExt + Unpin,
{
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 256];

    let read_block = async {
        // Phase 1 — sync: discard bytes up to the end of the block already in
        // flight (its `Checksum\t<byte>`), so the block we capture starts
        // cleanly at a `\r\n` boundary instead of mid-frame.
        loop {
            if let Some(end) = find_checksum_end(&buf) {
                buf.drain(..end);
                break;
            }
            if buf.len() > MAX_BUFFER_BYTES {
                bail!(
                    "No VE.Direct block seen on {port_label} after {MAX_BUFFER_BYTES} bytes — \
                     check the port is a VE.Direct device, not another serial device"
                );
            }
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                bail!("VE.Direct serial port {port_label} closed (EOF) while waiting for a block");
            }
            buf.extend_from_slice(&chunk[..n]);
        }

        // Phase 2 — capture the next complete block.
        loop {
            if let Some(len) = extract_complete_vedirect_block(&buf) {
                return Ok::<Vec<u8>, anyhow::Error>(buf[..len].to_vec());
            }
            if buf.len() > MAX_BUFFER_BYTES {
                bail!(
                    "No complete VE.Direct block on {port_label} after {MAX_BUFFER_BYTES} bytes — \
                     check the port is a VE.Direct device, not another serial device"
                );
            }
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                bail!("VE.Direct serial port {port_label} closed (EOF) while reading a block");
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    };

    timeout(io_timeout, read_block).await.with_context(|| {
        format!("Timed out waiting for a complete VE.Direct block on {port_label}")
    })?
}

/// End offset (exclusive) of the first `Checksum\t<byte>` sequence in `buf`.
fn find_checksum_end(buf: &[u8]) -> Option<usize> {
    let at = find_subslice(buf, b"Checksum\t")?;
    let byte_at = at + b"Checksum\t".len();
    if byte_at >= buf.len() {
        return None;
    }
    Some(byte_at + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncWriteExt};

    /// Golden Victron SmartShunt block (same frame as the offgrid parser test).
    fn golden_block() -> Vec<u8> {
        let mut frame =
            b"\r\nPID\t0xA389\r\nV\t53240\r\nI\t-45200\r\nP\t-2406\r\nCE\t-38400\r\nSOC\t842\r\nTTG\t420\r\nAlarm\tOFF\r\nChecksum\t"
                .to_vec();
        let sum: u8 = frame.iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        frame.push(0u8.wrapping_sub(sum));
        frame
    }

    #[test]
    fn extract_finds_complete_block_and_ignores_leading_garbage() {
        let block = golden_block();
        assert_eq!(extract_complete_vedirect_block(&block), Some(block.len()));

        // Partial block: checksum byte not arrived yet.
        assert_eq!(
            extract_complete_vedirect_block(&block[..block.len() - 1]),
            None
        );
        // No checksum line at all.
        assert_eq!(
            extract_complete_vedirect_block(b"\r\nPID\t0xA389\r\nV\t53240\r\n"),
            None
        );

        // Leading garbage / a truncated previous block is skipped.
        let mut garbage = b"V\t53240\r\nI\t-45".to_vec();
        garbage.extend_from_slice(&block);
        assert_eq!(
            extract_complete_vedirect_block(&garbage),
            Some(garbage.len())
        );

        // Two blocks back to back: only the first is returned.
        let mut two = block.clone();
        two.extend_from_slice(&block);
        assert_eq!(extract_complete_vedirect_block(&two), Some(block.len()));
    }

    #[tokio::test]
    async fn stream_reader_syncs_past_partial_block_and_returns_whole_block() {
        let block = golden_block();
        let (reader, mut writer) = duplex(4096);

        // Realistic mid-stream open: the tail of the block already in flight
        // (ending in its checksum byte), then a whole following block.
        let mut feed = block[block.len() - 30..].to_vec();
        feed.extend_from_slice(&block);
        writer.write_all(&feed).await.unwrap();
        drop(writer);

        let got = read_vedirect_block_from_stream(reader, "test", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(
            got, block,
            "reader must return the whole block, not the in-flight tail"
        );
    }

    #[tokio::test]
    async fn stream_reader_times_out_when_device_is_silent() {
        let (reader, _writer) = duplex(4096);
        let err = read_vedirect_block_from_stream(reader, "test", Duration::from_millis(100))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Timed out"), "{}", err);
    }

    #[tokio::test]
    async fn stream_reader_errors_on_eof() {
        let (reader, writer) = duplex(4096);
        drop(writer); // close immediately: no bytes, no block
        let err = read_vedirect_block_from_stream(reader, "test", Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("EOF"), "{}", err);
    }

    #[tokio::test]
    async fn open_missing_port_fails_with_port_in_message() {
        let err = read_vedirect_block("/dev/ttyNOPE-vedirect-test", Duration::from_secs(2))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("/dev/ttyNOPE-vedirect-test"), "{}", msg);
        assert!(msg.contains("19200"), "{}", msg);
    }
}
