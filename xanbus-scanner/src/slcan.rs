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
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::io::AsRawFd;
use std::time::Duration;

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

/// Init command sequence. Default is listen-only `L`; `ack_open`
/// selects ACKing `O` and must only be set explicitly (offline bench).
pub fn init_commands(ack_open: bool) -> [&'static str; 4] {
    ["S5\r", "X1\r", "Z0\r", if ack_open { "O\r" } else { "L\r" }]
}

pub struct SlcanSource {
    reader: BufReader<std::fs::File>,
    writer: std::fs::File,
    device: String,
    ack_open: bool,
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
        let reader = BufReader::new(writer.try_clone()?);
        Ok(Self {
            reader,
            writer,
            device: device.to_string(),
            ack_open,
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

impl CaptureSource for SlcanSource {
    fn poll_frame(&mut self, timeout: Duration) -> io::Result<Poll> {
        let mut line = String::new();
        loop {
            if self.reader.buffer().is_empty() {
                let mut pfd = libc::pollfd {
                    fd: self.reader.get_ref().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: pfd valid for the call.
                let rc = unsafe {
                    libc::poll(
                        &mut pfd,
                        1,
                        timeout.as_millis().min(i32::MAX as u128) as i32,
                    )
                };
                if rc == 0 {
                    return Ok(Poll::Timeout);
                }
                if rc < 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() == io::ErrorKind::Interrupted {
                        return Ok(Poll::Timeout);
                    }
                    return Err(e);
                }
            }
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                return Ok(Poll::Eof);
            }
            let now = Frame::now(0, vec![]).map(|f| f.timestamp_us).unwrap_or(0);
            if let Some(frame) = parse_slcan_line(&line, now) {
                return Ok(Poll::Frame(frame));
            }
            // status/ack line: ignore, but do not block past timeout
            // waiting for a frame line on a chatty adapter.
            if self.reader.buffer().is_empty() {
                return Ok(Poll::Timeout);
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
    fn ignores_status_lines() {
        assert!(parse_slcan_line("\r", 0).is_none());
        assert!(parse_slcan_line("V1013\r", 0).is_none());
        assert!(parse_slcan_line("T123\r", 0).is_none());
        assert!(parse_slcan_line("T19F0C4809010203040506070809\r", 0).is_none());
    }
}
