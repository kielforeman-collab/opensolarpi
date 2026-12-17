//! Capture sources behind one trait. All sources are receive-only:
//! there is deliberately no transmit method anywhere in this crate.

use crate::frame::Frame;
use crate::logfmt::{parse_line, LogEntry};
use std::fs::File;
use std::io::{self, BufRead, BufReader};

pub trait CaptureSource {
    /// Next frame, or None at end of stream (replay). Live sources block.
    fn next_frame(&mut self) -> io::Result<Option<Frame>>;
    /// Human-readable source name for logs/banners.
    fn describe(&self) -> String;
}

/// Replay a candump-format log file. Event lines are surfaced through
/// `take_events` so guided-session markers survive a replay/decode pass.
pub struct ReplaySource {
    reader: BufReader<File>,
    path: String,
    pending_events: Vec<(u64, String)>,
    line_no: usize,
}

impl ReplaySource {
    pub fn open(path: &str) -> io::Result<Self> {
        Ok(Self {
            reader: BufReader::new(File::open(path)?),
            path: path.to_string(),
            pending_events: Vec::new(),
            line_no: 0,
        })
    }

    pub fn take_events(&mut self) -> Vec<(u64, String)> {
        std::mem::take(&mut self.pending_events)
    }
}

impl CaptureSource for ReplaySource {
    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            self.line_no += 1;
            match parse_line(&line) {
                Ok(Some(LogEntry::Frame(f))) => return Ok(Some(f)),
                Ok(Some(LogEntry::Event { timestamp_us, text })) => {
                    self.pending_events.push((timestamp_us, text));
                }
                Ok(None) => {}
                Err(e) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{}:{}: {e}", self.path, self.line_no),
                    ));
                }
            }
        }
    }

    fn describe(&self) -> String {
        format!("replay {}", self.path)
    }
}

/// In-memory source, for tests and synthetic-frame work.
pub struct VecSource {
    frames: std::collections::VecDeque<Frame>,
}

impl VecSource {
    pub fn new(frames: Vec<Frame>) -> Self {
        Self {
            frames: frames.into(),
        }
    }
}

impl CaptureSource for VecSource {
    fn next_frame(&mut self) -> io::Result<Option<Frame>> {
        Ok(self.frames.pop_front())
    }
    fn describe(&self) -> String {
        "synthetic".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logfmt::{format_event, format_frame};
    use std::io::Write;

    #[test]
    fn replay_round_trip_with_events() {
        let dir = std::env::temp_dir().join("xanbus-scanner-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("replay.log");
        let f1 = Frame::new(1_000_000, 0x18EE_FF42, vec![0; 8]).unwrap();
        let f2 = Frame::new(2_000_000, 0x19F0_C480, vec![9, 8, 7]).unwrap();
        {
            let mut w = File::create(&path).unwrap();
            write!(w, "{}", format_frame(&f1, "can0")).unwrap();
            write!(w, "{}", format_event(1_500_000, "setting changed: x")).unwrap();
            write!(w, "{}", format_frame(&f2, "can0")).unwrap();
        }
        let mut src = ReplaySource::open(path.to_str().unwrap()).unwrap();
        assert_eq!(src.next_frame().unwrap(), Some(f1));
        assert_eq!(src.next_frame().unwrap(), Some(f2));
        assert_eq!(
            src.take_events(),
            vec![(1_500_000, "setting changed: x".to_string())]
        );
        assert_eq!(src.next_frame().unwrap(), None);
    }
}
