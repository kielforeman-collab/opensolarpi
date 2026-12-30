//! Resource budget helpers (plan §1, Phase D).
//!
//! The plan's budget: voice + models together stay under 20% of the
//! board's RAM (hard cap), aiming for 10% (target). 4 GB → 800 MB cap /
//! 400 MB target; 8 GB → 1.6 GB cap / 800 MB target. The systemd unit
//! enforces the cap (`MemoryMax=20%` — a percentage of physical RAM,
//! so one unit serves both tiers); these helpers are what the service
//! (`--check`) and the sustained load test measure against. Nothing
//! here allocates or spawns anything: it is pure arithmetic plus
//! `/proc` reads, so it is testable without a Pi.

use std::collections::{HashMap, HashSet};

/// Hard cap: 20% of total RAM (plan §1). The systemd unit enforces
/// this over the whole voice cgroup (service + wake detector + STT +
/// brain + TTS subprocesses).
pub fn memory_cap_bytes(total_ram_bytes: u64) -> u64 {
    total_ram_bytes / 5
}

/// Design target: 10% of total RAM (plan §1). The active stack should
/// sit under this; it is a design target, not an enforcement
/// threshold — enforcing it would throttle legitimate 4 GB command
/// bursts, so the unit only enforces the 20% cap.
pub fn memory_target_bytes(total_ram_bytes: u64) -> u64 {
    total_ram_bytes / 10
}

/// Per-stage RAM figures from the plan (§3/§4/§5, §6), in bytes.
pub const WAKE_RSS_BYTES: u64 = 52 * 1024 * 1024;
/// TinyASR resident RSS, measured Dec 2026 (63 MiB incl. model).
pub const STT_TINYASR_RSS_BYTES: u64 = 64 * 1024 * 1024;
/// Whisper fallback figures (plan §3), kept for the fallback engine.
pub const STT_TINY_RSS_BYTES: u64 = 180 * 1024 * 1024;
pub const STT_BASE_RSS_BYTES: u64 = 385 * 1024 * 1024;
pub const NEEDLE_RSS_BYTES: u64 = 45 * 1024 * 1024;
pub const PIPER_RSS_BYTES: u64 = 100 * 1024 * 1024;

/// Active-stack estimate for a board (plan §6 totals: ~380 MB on
/// 4 GB, ~582 MB on 8 GB — wake + STT + Needle + Piper while a
/// command is being handled). The voice binary itself, the MCP
/// server and the audio capture add a few MB on top, so the estimate
/// is the model stages, not the whole tree.
pub fn active_stack_estimate_bytes(total_ram_bytes: u64) -> u64 {
    let _ = total_ram_bytes; // TinyASR: same pack/stack on both tiers
    WAKE_RSS_BYTES + STT_TINYASR_RSS_BYTES + NEEDLE_RSS_BYTES + PIPER_RSS_BYTES
}

/// Whether the plan's active stack fits the 10% target on a board.
pub fn stack_fits_target(total_ram_bytes: u64) -> bool {
    active_stack_estimate_bytes(total_ram_bytes) <= memory_target_bytes(total_ram_bytes)
}

/// VmRSS of one process in bytes, from `/proc/<pid>/status`.
/// `None` when the process is gone or `/proc` is unavailable
/// (non-Linux).
pub fn read_rss_bytes(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb * 1024);
        }
    }
    None
}

/// RSS of a process plus all its descendants, in bytes — the number
/// the cgroup cap actually constrains. Built from a `/proc` scan
/// (pid → ppid via `/proc/<pid>/stat`); a process that exits mid-scan
/// simply contributes 0. Non-Linux: the process alone.
pub fn process_tree_rss_bytes(pid: u32) -> u64 {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    if let Ok(entries) = std::fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Ok(p) = name.to_str().unwrap_or("").parse::<u32>() else {
                continue;
            };
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{p}/stat")) {
                // `pid (comm) state ppid ...` — comm may contain spaces
                // or parens, so split after the last closing paren:
                // the fields after it are state, ppid, ...
                if let Some(close) = stat.rfind(')') {
                    let rest = &stat[close + 2..];
                    if let Some(ppid) = rest
                        .split_whitespace()
                        .nth(1)
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        children.entry(ppid).or_default().push(p);
                    }
                }
            }
        }
    }
    let mut total = 0u64;
    let mut stack = vec![pid];
    let mut seen = HashSet::new();
    while let Some(p) = stack.pop() {
        if !seen.insert(p) {
            continue;
        }
        total += read_rss_bytes(p).unwrap_or(0);
        if let Some(kids) = children.get(&p) {
            stack.extend(kids.iter().copied());
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;

    #[test]
    fn cap_and_target_match_the_plan() {
        // 4 GB Pi: 800 MB cap / 400 MB target (plan §1).
        assert_eq!(memory_cap_bytes(4 * GIB), 858_993_459);
        assert_eq!(memory_cap_bytes(4 * GIB) / MIB, 819);
        assert_eq!(memory_target_bytes(4 * GIB) / MIB, 409);
        // 8 GB Pi: 1.6 GB cap / 800 MB target.
        assert_eq!(memory_cap_bytes(8 * GIB) / MIB, 1638);
        assert_eq!(memory_target_bytes(8 * GIB) / MIB, 819);
    }

    #[test]
    fn active_stack_fits_the_target_on_both_tiers() {
        // TinyASR stack: wake 52 + STT 64 + Needle 45 + Piper 100.
        assert_eq!(active_stack_estimate_bytes(4 * GIB) / MIB, 261);
        assert_eq!(active_stack_estimate_bytes(8 * GIB) / MIB, 261);
        assert!(stack_fits_target(4 * GIB));
        assert!(stack_fits_target(8 * GIB));
    }

    #[test]
    fn rss_reading_sees_this_process() {
        let me = std::process::id();
        let rss = read_rss_bytes(me).expect("own RSS must be readable on Linux");
        assert!(rss > 0, "own RSS must be positive");
        assert!(
            rss < 4 * GIB,
            "test process RSS {rss} is absurd — /proc parse is wrong"
        );
        let tree = process_tree_rss_bytes(me);
        // Slack: own RSS is read first and can grow before the tree
        // walk reaches this process (parallel tests allocating).
        assert!(
            tree + 4 * MIB >= rss,
            "tree RSS ({tree}) must cover own RSS ({rss})"
        );
        assert_eq!(read_rss_bytes(u32::MAX), None, "no such process");
    }
}
