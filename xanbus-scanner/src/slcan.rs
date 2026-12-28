//! SLCAN (Lawicel) serial capture source — the dialect PDLite used with
//! the Apox dongle (dossier §15): 57600 8N1, init `S5` (250 kbit/s),
//! `X1` (extended frames), `Z0` (timestamps off), close `C`.
//!
//! Listen-only by default (plan step 3a): open is Lawicel `L`
//! (listen-only, no ACK), NOT `O`. `O` (ACKing open) is available only
//! behind the explicit `--slcan-open-ack` CLI flag for offline bench
//! use where this adapter is a required ACKer. There is no
//! transmit-frame command in this code either way. Adapter firmware
//! support for `L` is UNVERIFIED per-dongle; SocketCAN listen-only
//! remains preferred on a live bus.

use crate::frame::Frame;
use crate::source::{CaptureSource, Poll};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};

/// Parse one SLCAN receive line: `T<8 hex id><1 hex len><data hex>`.
/// Returns None for status/ack lines (CR, BEL, version replies, ...).
pub fn parse_slcan_line(line: &str, timestamp_us: u64) -> Option<Frame> {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = line.strip_prefix('T')?;
    if rest.len() < 9 {
        return None;
    }
    let id = u32::from_str_radix(&rest[..8], 16).ok()?;
    let len = usize::from_str_radix(&rest[8..9], 16).ok()?;
    if len > 8 || rest.len() < 9 + len * 2 {
        return None;
    }
    let mut data = Vec::with_capacity(len);
    for i in 0..len {
        data.push(u8::from_str_radix(&rest[9 + i * 2..11 + i * 2], 16).ok()?);
    }
    Frame::new(timestamp_us, id, data).ok()
}

/// Longest SLCAN record we will buffer: `T` + 8 id + 1 len + 16 data
/// hex + CR is 27 bytes; 256 leaves room for version/status replies
/// while bounding memory if a wedged adapter streams garbage with no
/// CR terminator (audit 1.8).
pub const MAX_SLCAN_RECORD_BYTES: usize = 256;

/// Read ONE CR-terminated SLCAN record from a (mock or real) serial
/// stream and decode it. Lawicel adapters terminate frames with `\r`,
/// never `\n` — `read_line` here hung live capture forever (audit
/// 1.8). Handles `\r\n` pairs (the `\n` prefixes the next record)
/// and `0x07` BEL error bytes (skipped; a BEL-only record decodes to
/// `None`). Returns `Ok(None)` for status/ack/BEL records AND for
/// clean EOF — callers that must tell them apart check
/// `reader.buffer()` / use [`read_slcan_record`].
pub fn read_slcan_record<R: BufRead>(
    reader: &mut R,
    timestamp_us: u64,
) -> io::Result<Option<Option<Frame>>> {
    let mut buf = Vec::new();
    // Bounded read: never buffer more than one max-size record.
    let n = reader
        .by_ref()
        .take(MAX_SLCAN_RECORD_BYTES as u64)
        .read_until(b'\r', &mut buf)?;
    if n == 0 {
        return Ok(None); // EOF
    }
    if buf.last() != Some(&b'\r') {
        // Over-long garbage with no CR in the window: drop it as a
        // status record rather than growing without bound.
        return Ok(Some(None));
    }
    let text = String::from_utf8_lossy(&buf);
    // Strip leading CRLF leftovers and BEL error bytes anywhere.
    let cleaned: String = text
        .trim_start_matches(['\r', '\n'])
        .chars()
        .filter(|c| *c != '\u{7}')
        .collect();
    Ok(Some(parse_slcan_line(&cleaned, timestamp_us)))
}

/// Init command sequence. Default is listen-only `L`; `ack_open`
/// selects ACKing `O` and must only be set explicitly (offline bench).
pub fn init_commands(ack_open: bool) -> [&'static str; 4] {
    ["S5\r", "X1\r", "Z0\r", if ack_open { "O\r" } else { "L\r" }]
}

pub struct SlcanSource {
    reader: std::fs::File,
    writer: std::fs::File,
    device: String,
    ack_open: bool,
    /// Bytes of a record not yet CR-terminated. Kept across
    /// `poll_frame` calls so a truncated/partial frame can never
    /// block past the caller's timeout (audit-verification §3.5):
    /// the fd is O_NONBLOCK and reads only happen after `poll`.
    pending: Vec<u8>,
}

/// Take one complete CR-terminated record from `pending`, if present.
/// `None` = partial record, keep buffering; `Some(None)` = status /
/// ack / BEL record; `Some(Some(frame))` = decoded frame. Over-long
/// garbage with no CR in the window is dropped in bounded chunks,
/// mirroring [`read_slcan_record`].
pub fn take_slcan_record(pending: &mut Vec<u8>, timestamp_us: u64) -> Option<Option<Frame>> {
    match pending.iter().position(|&b| b == b'\r') {
        Some(end) => {
            let record: Vec<u8> = pending.drain(..=end).collect();
            let text = String::from_utf8_lossy(&record);
            let cleaned: String = text
                .trim_start_matches(['\r', '\n'])
                .chars()
                .filter(|c| *c != '\u{7}')
                .collect();
            Some(parse_slcan_line(&cleaned, timestamp_us))
        }
        None if pending.len() >= MAX_SLCAN_RECORD_BYTES => {
            pending.drain(..MAX_SLCAN_RECORD_BYTES);
            Some(None)
        }
        None => None,
    }
}

impl SlcanSource {
    pub fn open(device: &str) -> io::Result<Self> {
        Self::open_with(device, false)
    }

    pub fn open_with(device: &str, ack_open: bool) -> io::Result<Self> {
        let mut writer = OpenOptions::new().read(true).write(true).open(device)?;
        set_57600_8n1(writer.as_raw_fd())?;
        for cmd in init_commands(ack_open) {
            writer.write_all(cmd.as_bytes())?;
        }
        writer.flush()?;
        let reader = writer.try_clone()?;
        // Nonblocking reads (§3.5): poll() says readable, but a
        // partial frame without CR must return Timeout at the
        // deadline instead of blocking in read_until on a
        // VMIN=1/VTIME=0 fd. Set after the init writes so they
        // stay blocking; the flag is shared with `writer` (same
        // open file description), whose only later write is the
        // best-effort `C\r` on Drop.
        set_nonblocking(reader.as_raw_fd())?;
        Ok(Self {
            reader,
            writer,
            device: device.to_string(),
            ack_open,
            pending: Vec::new(),
        })
    }
}

impl Drop for SlcanSource {
    fn drop(&mut self) {
        let _ = self.writer.write_all(b"C\r");
    }
}

fn set_57600_8n1(fd: i32) -> io::Result<()> {
    // SAFETY: termios struct zeroed then filled by tcgetattr; fd is the
    // opened serial device.
    unsafe {
        let mut tio: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut tio) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::cfmakeraw(&mut tio);
        if libc::cfsetspeed(&mut tio, libc::B57600) != 0 {
            return Err(io::Error::last_os_error());
        }
        tio.c_cflag |= libc::CREAD | libc::CLOCAL;
        if libc::tcsetattr(fd, libc::TCSANOW, &tio) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn set_nonblocking(fd: i32) -> io::Result<()> {
    // SAFETY: fcntl on the opened serial fd; flags round-trip.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl CaptureSource for SlcanSource {
    fn poll_frame(&mut self, timeout: Duration) -> io::Result<Poll> {
        let deadline = Instant::now() + timeout;
        loop {
            // A complete record may already be buffered (several
            // frames can arrive in one read).
            let now = Frame::now(0, vec![]).map(|f| f.timestamp_us).unwrap_or(0);
            match take_slcan_record(&mut self.pending, now) {
                Some(Some(frame)) => return Ok(Poll::Frame(frame)),
                Some(None) => continue, // status/ack record: keep looking
                None => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(Poll::Timeout);
            }
            let mut pfd = libc::pollfd {
                fd: self.reader.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pfd valid for the call.
            let rc = unsafe {
                libc::poll(
                    &mut pfd,
                    1,
                    remaining.as_millis().min(i32::MAX as u128) as i32,
                )
            };
            if rc == 0 {
                return Ok(Poll::Timeout);
            }
            if rc < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            let mut chunk = [0u8; 512];
            match self.reader.read(&mut chunk) {
                Ok(0) => return Ok(Poll::Eof),
                Ok(n) => self.pending.extend_from_slice(&chunk[..n]),
                // Spurious readiness / partial frame: loop back to
                // poll with whatever deadline remains — never block
                // in read waiting for the CR (§3.5).
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn describe(&self) -> String {
        format!(
            "slcan {} 57600 S5/X1 ({})",
            self.device,
            if self.ack_open {
                "ACKing open O — offline bench only"
            } else {
                "listen-only L"
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_extended_frame() {
        let f = parse_slcan_line("T19F0C48030102AB\r", 42).unwrap();
        assert_eq!(f.timestamp_us, 42);
        assert_eq!(f.id, 0x19F0_C480);
        assert_eq!(f.data, vec![1, 2, 0xAB]);
        assert_eq!(f.header().pgn, 0x1F0C4);
    }

    #[test]
    fn init_defaults_to_listen_only() {
        assert_eq!(init_commands(false), ["S5\r", "X1\r", "Z0\r", "L\r"]);
        assert_eq!(init_commands(true)[3], "O\r");
    }

    #[test]
    fn mock_serial_cr_terminated_frames_bel_and_crlf() {
        // Audit 1.8 regression: Lawicel frames end with CR, never LF.
        // A mock serial stream feeding CR-only frames must yield them
        // (read_line hung forever waiting for LF), skipping BEL error
        // bytes and CRLF pairs.
        let wire: &[u8] = b"\x07\rT19F0C48030102AB\r\nT19F0C4800\rV1013\r\x07T19F0C4801FF\r";
        let mut reader = io::Cursor::new(wire.to_vec());
        let mut frames = Vec::new();
        loop {
            match read_slcan_record(&mut reader, 7).unwrap() {
                None => break,
                Some(Some(f)) => frames.push(f),
                Some(None) => {}
            }
        }
        assert_eq!(frames.len(), 3, "frames: {frames:?}");
        assert_eq!(frames[0].data, vec![1, 2, 0xAB]);
        assert_eq!(frames[1].data, Vec::<u8>::new());
        assert_eq!(frames[2].data, vec![0xFF]);
        assert!(frames.iter().all(|f| f.timestamp_us == 7));
    }

    #[test]
    fn mock_serial_overlong_garbage_is_bounded() {
        let mut wire = vec![b'X'; MAX_SLCAN_RECORD_BYTES * 4];
        wire.extend_from_slice(b"\rT19F0C4801FF\r");
        let mut reader = io::Cursor::new(wire);
        // First record(s): bounded garbage chunks, never a frame, and
        // the reader position advances at most one window per call.
        let first = read_slcan_record(&mut reader, 0).unwrap();
        assert_eq!(first, Some(None));
        assert!(reader.position() <= MAX_SLCAN_RECORD_BYTES as u64);
    }

    #[test]
    fn partial_record_waits_for_cr_without_consuming() {
        // §3.5: a truncated frame (no CR yet) must stay buffered
        // across polls instead of blocking the read; completing it
        // in a later chunk yields the frame.
        let mut pending = b"T19F0C480301".to_vec();
        assert_eq!(take_slcan_record(&mut pending, 7), None);
        assert_eq!(pending, b"T19F0C480301");
        pending.extend_from_slice(b"02AB\rT19F0C4800\r");
        let f = take_slcan_record(&mut pending, 7).unwrap().unwrap();
        assert_eq!(f.data, vec![1, 2, 0xAB]);
        let f2 = take_slcan_record(&mut pending, 7).unwrap().unwrap();
        assert_eq!(f2.data, Vec::<u8>::new());
        assert!(pending.is_empty());
        // Over-long garbage with no CR drains in bounded chunks.
        let mut garbage = vec![b'X'; MAX_SLCAN_RECORD_BYTES + 10];
        assert_eq!(take_slcan_record(&mut garbage, 0), Some(None));
        assert_eq!(garbage.len(), 10);
    }

    #[test]
    fn ignores_status_lines() {
        assert!(parse_slcan_line("\r", 0).is_none());
        assert!(parse_slcan_line("V1013\r", 0).is_none());
        assert!(parse_slcan_line("T123\r", 0).is_none());
        assert!(parse_slcan_line("T19F0C4809010203040506070809\r", 0).is_none());
    }
}
