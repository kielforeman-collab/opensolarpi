//! Offline log analysis (plan step 4a): `stats`, `diff`, `redact`.
//! Pure functions over parsed log entries so synthetic logs test them
//! without hardware. All field meanings remain UNVERIFIED; this module
//! only counts, clusters, solves linear scales, and anonymizes.

use crate::catalogue::lookup;
use crate::frame::Frame;
use crate::logfmt::{format_event, format_frame, parse_line, LogEntry};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Write};

pub fn load_log(path: &str) -> io::Result<Vec<LogEntry>> {
    let mut out = Vec::new();
    let reader = BufReader::new(std::fs::File::open(path)?);
    for (i, line) in reader.lines().enumerate() {
        let line = line?;
        match parse_line(&line) {
            Ok(Some(e)) => out.push(e),
            Ok(None) => {}
            Err(e) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{path}:{}: {e}", i + 1),
                ))
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PgnStats {
    pub pgn: u32,
    pub source_address: u8,
    pub count: u64,
    pub first_us: u64,
    pub last_us: u64,
    pub payload_lens: BTreeSet<usize>,
    pub known: bool,
}
impl PgnStats {
    pub fn hz(&self) -> Option<f64> {
        if self.count < 2 || self.last_us <= self.first_us {
            return None;
        }
        Some((self.count - 1) as f64 / ((self.last_us - self.first_us) as f64 / 1e6))
    }
}

pub fn stats(entries: &[LogEntry]) -> Vec<PgnStats> {
    let mut map: BTreeMap<(u32, u8), PgnStats> = BTreeMap::new();
    for e in entries {
        if let LogEntry::Frame(f) = e {
            let h = f.header();
            let st = map.entry((h.pgn, h.source_address)).or_insert(PgnStats {
                pgn: h.pgn,
                source_address: h.source_address,
                count: 0,
                first_us: f.timestamp_us,
                last_us: f.timestamp_us,
                payload_lens: BTreeSet::new(),
                known: lookup(h.pgn).is_some(),
            });
            st.count += 1;
            st.first_us = st.first_us.min(f.timestamp_us);
            st.last_us = st.last_us.max(f.timestamp_us);
            st.payload_lens.insert(f.data.len());
        }
    }
    map.into_values().collect()
}

pub fn write_stats(entries: &[LogEntry], out: &mut dyn Write) -> io::Result<()> {
    let frames = entries
        .iter()
        .filter(|e| matches!(e, LogEntry::Frame(_)))
        .count();
    let events = entries.len() - frames;
    let rows = stats(entries);
    writeln!(
        out,
        "{frames} frames, {events} events, {} PGN/SA pairs",
        rows.len()
    )?;
    writeln!(out, "pgn        sa   count     hz     lens  name")?;
    for r in &rows {
        writeln!(
            out,
            "{:#08x}  {:#04x} {:6} {:>7}  {:?}  {}",
            r.pgn,
            r.source_address,
            r.count,
            r.hz().map_or_else(|| "-".into(), |v| format!("{v:.2}")),
            r.payload_lens.iter().collect::<Vec<_>>(),
            lookup(r.pgn).map_or("UNKNOWN", |d| d.name)
        )?;
    }
    let unknown: Vec<_> = rows.iter().filter(|r| !r.known).collect();
    if !unknown.is_empty() {
        writeln!(
            out,
            "unknown PGNs: {}",
            unknown
                .iter()
                .map(|r| format!("{:#x}/sa{:#04x}", r.pgn, r.source_address))
                .collect::<Vec<_>>()
                .join(", ")
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct NovelFrame {
    pub offset_us: i64,
    pub frame: Frame,
    pub repeats: u64,
    /// Byte offsets differing from the most recent baseline frame with
    /// the same CAN id, when one exists.
    pub changed_bytes: Option<Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventDiff {
    pub timestamp_us: u64,
    pub text: String,
    pub novel: Vec<NovelFrame>,
}

/// Frames within ±`window_s` of each EVENT whose exact (id, data)
/// signature never appeared in the preceding `baseline_s` seconds
/// (ending where the window starts). Periodic traffic cancels out;
/// config bursts and changed values remain.
pub fn diff(entries: &[LogEntry], window_s: u64, baseline_s: u64) -> Vec<EventDiff> {
    let frames: Vec<&Frame> = entries
        .iter()
        .filter_map(|e| {
            if let LogEntry::Frame(f) = e {
                Some(f)
            } else {
                None
            }
        })
        .collect();
    // Stable sort by timestamp so the per-event binary-search
    // slices below are valid even if a log is slightly out of order.
    let mut frames = frames;
    frames.sort_by_key(|f| f.timestamp_us);
    let window = window_s * 1_000_000;
    let baseline = baseline_s * 1_000_000;
    let mut out = Vec::new();
    for e in entries {
        let LogEntry::Event {
            timestamp_us: ts,
            text,
        } = e
        else {
            continue;
        };
        let win_start = ts.saturating_sub(window);
        let base_start = win_start.saturating_sub(baseline);
        // Binary-search the timestamp slices (audit-verification
        // §3.5): frames are in log order (non-decreasing ts), so
        // each event touches only its baseline+window frames
        // instead of two full O(N) scans per event.
        let base_lo = frames.partition_point(|f| f.timestamp_us < base_start);
        let win_lo = frames.partition_point(|f| f.timestamp_us < win_start);
        let win_hi = frames.partition_point(|f| f.timestamp_us <= ts + window);
        let mut seen: HashSet<(u32, &[u8])> = HashSet::new();
        let mut last_by_id: BTreeMap<u32, &Frame> = BTreeMap::new();
        for f in &frames[base_lo..win_lo] {
            seen.insert((f.id, &f.data));
            last_by_id.insert(f.id, f);
        }
        let mut novel: Vec<NovelFrame> = Vec::new();
        // (id, data) -> index into `novel`, so repeat counting is
        // O(1) instead of a linear find per frame.
        let mut novel_index: HashMap<(u32, &[u8]), usize> = HashMap::new();
        for f in &frames[win_lo..win_hi] {
            if seen.contains(&(f.id, f.data.as_slice())) {
                continue;
            }
            if let Some(&idx) = novel_index.get(&(f.id, f.data.as_slice())) {
                novel[idx].repeats += 1;
                continue;
            }
            let changed_bytes = last_by_id.get(&f.id).map(|base| {
                (0..base.data.len().max(f.data.len()))
                    .filter(|&i| base.data.get(i) != f.data.get(i))
                    .collect()
            });
            novel_index.insert((f.id, f.data.as_slice()), novel.len());
            novel.push(NovelFrame {
                offset_us: f.timestamp_us as i64 - *ts as i64,
                frame: (*f).clone(),
                repeats: 1,
                changed_bytes,
            });
        }
        out.push(EventDiff {
            timestamp_us: *ts,
            text: text.clone(),
            novel,
        });
    }
    out
}

pub fn write_diff(diffs: &[EventDiff], out: &mut dyn Write) -> io::Result<()> {
    if diffs.is_empty() {
        writeln!(out, "no EVENT markers in log")?;
    }
    for d in diffs {
        writeln!(
            out,
            "[{}.{:06}] EVENT {}",
            d.timestamp_us / 1_000_000,
            d.timestamp_us % 1_000_000,
            d.text
        )?;
        if d.novel.is_empty() {
            writeln!(out, "  (no novel frames vs baseline)")?;
        }
        for n in &d.novel {
            let h = n.frame.header();
            writeln!(
                out,
                "  {:+.3}s id={:08X} pgn={:#x} sa={:#04x} {} x{} changed_bytes={:?}",
                n.offset_us as f64 / 1e6,
                n.frame.id,
                h.pgn,
                h.source_address,
                n.frame.data_hex(),
                n.repeats,
                n.changed_bytes
            )?;
        }
    }
    Ok(())
}

/// 3-point linear solver (Session D): given (setting value, raw field)
/// at three non-equally-spaced values, check raw = scale*value+offset
/// holds for all three and return (scale, offset). `None` = not linear
/// (table lookup, counter contamination, or encryption — investigate).
pub fn solve_3point(pts: [(f64, f64); 3]) -> Option<(f64, f64)> {
    let [(v1, r1), (v2, r2), (v3, r3)] = pts;
    if v1 == v2 || v2 == v3 || v1 == v3 {
        return None;
    }
    let s1 = (r2 - r1) / (v2 - v1);
    let s2 = (r3 - r2) / (v3 - v2);
    let tol = 1e-9 * s1.abs().max(s2.abs()).max(1.0);
    if (s1 - s2).abs() > tol {
        return None;
    }
    Some((s1, r1 - s1 * v1))
}

pub fn parse_solve(spec: &str) -> io::Result<[(f64, f64); 3]> {
    let mut pts = [(0.0, 0.0); 3];
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--solve wants v:raw,v:raw,v:raw",
        ));
    }
    for (i, part) in parts.iter().enumerate() {
        let (v, r) = part
            .split_once(':')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--solve wants v:raw"))?;
        pts[i] = (
            v.parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad --solve value"))?,
            r.parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad --solve raw"))?,
        );
    }
    Ok(pts)
}

/// Anonymize identity bytes in one frame, in place:
/// - 0x1F810 HwRevSts (fast-packet): zero every payload byte, keeping
///   only the fast-packet header (and total_len on frame 0) so framing
///   and lengths survive for fixture tests. Serial lives at payload
///   @6..; zeroing all payload is the conservative choice.
/// - 0xEE00 Address Claim: zero the 21-bit UniqueNumber, keep the rest
///   of the NAME (manufacturer/function/class are what we study).
pub fn redact_frame(frame: &mut Frame) {
    match frame.header().pgn {
        0x1F810 => {
            let first = frame.data.first().copied().unwrap_or(0) & 0x1F == 0;
            for (i, b) in frame.data.iter_mut().enumerate() {
                let is_header = i == 0 || (i == 1 && first);
                if !is_header {
                    *b = 0;
                }
            }
        }
        0xEE00 if frame.data.len() >= 3 => {
            frame.data[0] = 0;
            frame.data[1] = 0;
            frame.data[2] &= 0xE0;
        }
        _ => {}
    }
}

pub fn write_redacted(entries: &[LogEntry], out: &mut dyn Write) -> io::Result<()> {
    for e in entries {
        match e {
            LogEntry::Frame(f) => {
                let mut f = f.clone();
                redact_frame(&mut f);
                write!(out, "{}", format_frame(&f, "xanbus0"))?;
            }
            LogEntry::Event { timestamp_us, text } => {
                write!(out, "{}", format_event(*timestamp_us, text))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ts: u64, pgn: u32, sa: u8, data: Vec<u8>) -> LogEntry {
        LogEntry::Frame(Frame::new(ts, (6 << 26) | (pgn << 8) | sa as u32, data).unwrap())
    }

    #[test]
    fn stats_counts_hz_unknown() {
        let entries = vec![
            frame(0, 0x1F0C5, 2, vec![0; 8]),
            frame(500_000, 0x1F0C5, 2, vec![0; 8]),
            frame(1_000_000, 0x1F0C5, 2, vec![0; 7]),
            frame(1_000_000, 0x1F999, 9, vec![1]),
            LogEntry::Event {
                timestamp_us: 1,
                text: "x".into(),
            },
        ];
        let rows = stats(&entries);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].count, 3);
        assert_eq!(rows[0].hz(), Some(2.0));
        assert!(rows[0].known && !rows[1].known);
        let mut buf = Vec::new();
        write_stats(&entries, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("unknown PGNs: 0x1f999"), "{text}");
    }

    #[test]
    fn diff_isolates_novel_frames() {
        let mut entries = Vec::new();
        // 15 s baseline of periodic status, then event + config burst.
        for t in 0..15 {
            entries.push(frame(t * 1_000_000, 0x1F0C5, 2, vec![3, 0x15, 1]));
        }
        entries.push(LogEntry::Event {
            timestamp_us: 20_000_000,
            text: "absorb 180->175".into(),
        });
        entries.push(frame(20_100_000, 0x1F0C5, 2, vec![3, 0x15, 1])); // periodic: cancels
        entries.push(frame(20_200_000, 0x10100, 0, vec![9, 9, 9])); // novel config-ish
        entries.push(frame(20_300_000, 0x10100, 0, vec![9, 9, 9])); // repeat
        entries.push(frame(20_400_000, 0x1F0C5, 2, vec![3, 0x15, 2])); // changed value
        let diffs = diff(&entries, 3, 15);
        assert_eq!(diffs.len(), 1);
        assert_eq!(diffs[0].novel.len(), 2);
        assert_eq!(diffs[0].novel[0].repeats, 2);
        assert_eq!(diffs[0].novel[1].changed_bytes, Some(vec![2]));
    }

    #[test]
    fn solve_3point_linear_and_not() {
        // raw = 10*v + 5 at v = 10, 25, 55 (Session D spacing).
        assert_eq!(
            solve_3point([(10.0, 105.0), (25.0, 255.0), (55.0, 555.0)]),
            Some((10.0, 5.0))
        );
        assert_eq!(solve_3point([(10.0, 1.0), (25.0, 2.0), (55.0, 9.0)]), None);
        assert_eq!(solve_3point([(10.0, 1.0), (10.0, 1.0), (55.0, 9.0)]), None);
        assert_eq!(
            parse_solve("10:105,25:255,55:555").unwrap()[1],
            (25.0, 255.0)
        );
    }

    #[test]
    fn redact_serial_and_unique_number() {
        // HwRevSts fast-packet frame 0: header + len kept, payload zeroed.
        let mut f = Frame::new(
            0,
            (6 << 26) | (0x1F810 << 8) | 2,
            vec![0x20, 27, b'S', b'E', b'C', b'R', b'E', b'T'],
        )
        .unwrap();
        redact_frame(&mut f);
        assert_eq!(f.data, vec![0x20, 27, 0, 0, 0, 0, 0, 0]);
        // Continuation: only header kept.
        let mut f = Frame::new(
            0,
            (6 << 26) | (0x1F810 << 8) | 2,
            vec![0x21, b'S', b'E', b'C'],
        )
        .unwrap();
        redact_frame(&mut f);
        assert_eq!(f.data, vec![0x21, 0, 0, 0]);
        // Address claim: unique number gone, manufacturer bits kept.
        let mut f = Frame::new(
            0,
            (6 << 26) | (0xEE << 16) | (0xFF << 8) | 2,
            vec![0xFF, 0xFF, 0xFF, 0x12, 0, 0, 0, 0],
        )
        .unwrap();
        redact_frame(&mut f);
        assert_eq!(f.data[..4], [0, 0, 0xE0, 0x12]);
        // Other frames untouched.
        let mut f = Frame::new(0, (6 << 26) | (0x1F0C5 << 8) | 2, vec![1, 2, 3]).unwrap();
        redact_frame(&mut f);
        assert_eq!(f.data, vec![1, 2, 3]);
    }
}
