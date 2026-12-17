//! SLCAN (Lawicel) serial capture source — the dialect PDLite used with
//! the Apox dongle (dossier §15): 57600 8N1, init `S5` (250 kbit/s),
//! `X1` (extended frames), `Z0` (timestamps off), open `O`, close `C`.
//!
//! Receive-only: the only bytes ever written are the init/open/close
//! commands above. There is no transmit-frame command in this code.
//! Note: SLCAN adapters ACK frames unless the adapter firmware has a
//! listen-only mode — prefer SocketCAN + listen-only where possible.

use crate::frame::Frame;
use crate::source::CaptureSource;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::io::AsRawFd;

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

pub struct SlcanSource {
    reader: BufReader<std::fs::File>,
    writer: std::fs::File,
    device: String,
}

impl SlcanSource {
    pub fn open(device: &str) -> io::Result<Self> {
        let mut writer = OpenOptions::new().read(true).write(true).open(device)?;
        set_57600_8n1(writer.as_raw_fd())?;
        // Apox/Lawicel init from PDLite's default INI (dossier §15).
        for cmd in ["S5\r", "X1\r", "Z0\r", "O\r"] {
            writer.write_all(cmd.as_bytes())?;
        }
        writer.flush()?;
        let reader = BufReader::new(writer.try_clone()?);
        Ok(Self {
            reader,
            writer,
            device: device.to_string(),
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
    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            let now = Frame::now(0, vec![]).map(|f| f.timestamp_us).unwrap_or(0);
            if let Some(frame) = parse_slcan_line(&line, now) {
                return Ok(Some(frame));
            }
            // status/ack line: ignore
        }
    }

    fn describe(&self) -> String {
        format!("slcan {} 57600 S5/X1 (receive-only)", self.device)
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
    fn ignores_status_lines() {
        assert!(parse_slcan_line("\r", 0).is_none());
        assert!(parse_slcan_line("V1013\r", 0).is_none());
        assert!(parse_slcan_line("T123\r", 0).is_none());
        assert!(parse_slcan_line("T19F0C4809010203040506070809\r", 0).is_none());
    }
}
