//! Capture log format: candump `-L` lines, plus `#` comment/event lines
//! for guided sessions. Using candump's format means logs interoperate
//! with can-utils (canplayer) and Wireshark.
//!
//! Frame line:  `(1700000000.123456) can0 19F0C480#0102030405060708`
//! Event line:  `# 1700000001.000000 event setting changed: charge voltage`

use crate::frame::Frame;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogEntry {
    Frame(Frame),
    Event { timestamp_us: u64, text: String },
}

pub fn format_frame(frame: &Frame, iface: &str) -> String {
    format!(
        "({}.{:06}) {} {:08X}#{}\n",
        frame.timestamp_us / 1_000_000,
        frame.timestamp_us % 1_000_000,
        iface,
        frame.id,
        frame.data_hex()
    )
}

pub fn format_event(timestamp_us: u64, text: &str) -> String {
    format!(
        "# {}.{:06} event {}\n",
        timestamp_us / 1_000_000,
        timestamp_us % 1_000_000,
        text.replace('\n', " ")
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "log parse error: {}", self.0)
    }
}
impl std::error::Error for ParseError {}

fn parse_timestamp(s: &str) -> Result<u64, ParseError> {
    let (sec, frac) = s
        .split_once('.')
        .ok_or_else(|| ParseError(format!("bad timestamp {s:?}")))?;
    let sec: u64 = sec
        .parse()
        .map_err(|_| ParseError(format!("bad timestamp {s:?}")))?;
    let mut frac = frac.to_string();
    while frac.len() < 6 {
        frac.push('0');
    }
    frac.truncate(6);
    let us: u64 = frac
        .parse()
        .map_err(|_| ParseError(format!("bad timestamp {s:?}")))?;
    Ok(sec * 1_000_000 + us)
}

/// Parse one log line. Blank lines and plain `#` comments return Ok(None).
pub fn parse_line(line: &str) -> Result<Option<LogEntry>, ParseError> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    if let Some(rest) = line.strip_prefix('#') {
        let rest = rest.trim();
        // "# <ts> event <text>"
        let mut parts = rest.splitn(3, ' ');
        if let (Some(ts), Some("event"), Some(text)) = (parts.next(), parts.next(), parts.next()) {
            if let Ok(timestamp_us) = parse_timestamp(ts) {
                return Ok(Some(LogEntry::Event {
                    timestamp_us,
                    text: text.to_string(),
                }));
            }
        }
        return Ok(None);
    }
    // "(ts) iface ID#DATA"
    let mut parts = line.split_whitespace();
    let ts = parts
        .next()
        .and_then(|p| p.strip_prefix('('))
        .and_then(|p| p.strip_suffix(')'))
        .ok_or_else(|| ParseError(format!("expected (timestamp): {line:?}")))?;
    let timestamp_us = parse_timestamp(ts)?;
    let _iface = parts
        .next()
        .ok_or_else(|| ParseError(format!("missing interface: {line:?}")))?;
    let frame_part = parts
        .next()
        .ok_or_else(|| ParseError(format!("missing ID#DATA: {line:?}")))?;
    let (id_hex, data_hex) = frame_part
        .split_once('#')
        .ok_or_else(|| ParseError(format!("missing #: {line:?}")))?;
    let id = u32::from_str_radix(id_hex, 16)
        .map_err(|_| ParseError(format!("bad CAN id {id_hex:?}")))?;
    if data_hex.len() % 2 != 0 {
        return Err(ParseError(format!("odd-length data hex {data_hex:?}")));
    }
    let mut data = Vec::with_capacity(data_hex.len() / 2);
    let bytes = data_hex.as_bytes();
    for pair in bytes.chunks(2) {
        let s = std::str::from_utf8(pair).map_err(|_| ParseError("non-utf8 hex".into()))?;
        data.push(
            u8::from_str_radix(s, 16).map_err(|_| ParseError(format!("bad data hex {s:?}")))?,
        );
    }
    let frame = Frame::new(timestamp_us, id, data).map_err(|e| ParseError(e.to_string()))?;
    Ok(Some(LogEntry::Frame(frame)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trip() {
        let frame = Frame::new(1_700_000_000_123_456, 0x19F0_C480, vec![1, 2, 0xAB]).unwrap();
        let line = format_frame(&frame, "can0");
        assert_eq!(line, "(1700000000.123456) can0 19F0C480#0102AB\n");
        match parse_line(&line).unwrap() {
            Some(LogEntry::Frame(parsed)) => assert_eq!(parsed, frame),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn event_round_trip() {
        let line = format_event(1_700_000_001_000_000, "setting changed: charge voltage");
        match parse_line(&line).unwrap() {
            Some(LogEntry::Event { timestamp_us, text }) => {
                assert_eq!(timestamp_us, 1_700_000_001_000_000);
                assert_eq!(text, "setting changed: charge voltage");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn comments_and_blanks_skipped() {
        assert_eq!(parse_line("").unwrap(), None);
        assert_eq!(parse_line("# just a note").unwrap(), None);
    }

    #[test]
    fn garbage_rejected() {
        assert!(parse_line("hello").is_err());
        assert!(parse_line("(1.0) can0 ZZZ#00").is_err());
        assert!(parse_line("(1.0) can0 123#0").is_err());
    }
}
