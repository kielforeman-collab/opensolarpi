use opensolar_core::{RemoteConfig, RemoteMode, SystemMetrics};
use std::fs;
use std::sync::Mutex;
use std::time::Instant;

/// Previous /proc/stat sample for the CPU-usage delta: (sampled_at,
/// idle_jiffies, total_jiffies). A single /proc/stat read only gives
/// cumulative counters since boot, so usage % needs two samples; the
/// first call seeds the baseline and returns `None`.
static CPU_PREV_SAMPLE: Mutex<Option<(Instant, u64, u64)>> = Mutex::new(None);

/// Parse the aggregate `cpu` line of /proc/stat into
/// (idle, total) jiffies. `idle` includes iowait (time the CPU was idle
/// waiting on I/O); `total` sums every counter on the line.
fn parse_cpu_times(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .map(|f| f.parse::<u64>().ok())
        .collect::<Option<Vec<u64>>>()?;
    if fields.len() < 4 {
        return None;
    }
    let idle = fields[3] + fields.get(4).copied().unwrap_or(0);
    let total: u64 = fields.iter().sum();
    Some((idle, total))
}

/// CPU utilisation % between two (idle, total) samples: the share of
/// non-idle jiffies in the interval. `None` when the interval has no
/// elapsed ticks (e.g. both samples identical).
fn cpu_usage_between(prev: (u64, u64), cur: (u64, u64)) -> Option<f64> {
    let idle_delta = cur.0.saturating_sub(prev.0);
    let total_delta = cur.1.saturating_sub(prev.1);
    if total_delta == 0 {
        return None;
    }
    let pct = (1.0 - idle_delta as f64 / total_delta as f64) * 100.0;
    Some((pct.clamp(0.0, 100.0) * 10.0).round() / 10.0)
}

/// Current overall CPU usage % from /proc/stat. `None` on the first call
/// (baseline only) and on hosts without /proc/stat.
pub fn read_cpu_usage_pct() -> Option<f64> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let sample = parse_cpu_times(&stat)?;
    let mut prev = CPU_PREV_SAMPLE.lock().unwrap();
    let out = prev.and_then(|p| cpu_usage_between((p.1, p.2), sample));
    *prev = Some((Instant::now(), sample.0, sample.1));
    out
}

/// Collect Raspberry Pi / Linux host system health and SD-card write metrics.
pub fn read_system_metrics(
    data_dir: &std::path::Path,
    mqtt_connected: bool,
    remote: &RemoteConfig,
) -> SystemMetrics {
    let hostname = fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "opensolarpi".into());

    let cpu_temp_c = fs::read_to_string("/sys/class/thermal/thermal_zone0/temp")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|milli| (milli / 100.0).round() / 10.0);

    let load_avg_1m = fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0);

    let (ram_used_mb, ram_total_mb) = read_meminfo();

    let uptime_seconds = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0);

    let disk_used_pct = read_disk_used_pct(data_dir);
    let sd_writes_mb_total = read_block_writes_mb();

    let remote_mode = match remote.mode {
        RemoteMode::LocalOnly => "local_only",
        RemoteMode::Tailscale => "tailscale",
    }
    .to_string();

    let remote_connected = match remote.mode {
        RemoteMode::LocalOnly => false,
        RemoteMode::Tailscale => remote.tailscale_enabled,
    };

    SystemMetrics {
        hostname,
        arch: std::env::consts::ARCH.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        cpu_temp_c,
        cpu_usage_pct: read_cpu_usage_pct(),
        load_avg_1m,
        ram_used_mb,
        ram_total_mb,
        disk_used_pct,
        sd_writes_mb_total,
        uptime_seconds,
        mqtt_connected,
        remote_mode,
        remote_connected,
        // No remote tunnel exists anymore (relay removed, Phase 1c), so
        // there is no tunnel round-trip to report.
        tunnel_rtt_ms: None,
    }
}

/// Phase 1.2 (audit 2.3): disk usage via `statvfs(2)` directly —
/// the old code fork+exec'd `stat` every 2 s poll tick (43,200
/// execs/day). Cached 20 s: disk-full percentage does not move at
/// poll cadence, and even the syscall + path walk stays off the
/// hot path.
static DISK_PCT_CACHE: Mutex<Option<(Instant, std::path::PathBuf, f64)>> = Mutex::new(None);
const DISK_PCT_TTL: std::time::Duration = std::time::Duration::from_secs(20);

fn read_disk_used_pct(path: &std::path::Path) -> f64 {
    let target = if path.exists() {
        path.to_path_buf()
    } else {
        std::path::PathBuf::from("/")
    };
    {
        let cache = DISK_PCT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, cached_path, pct)) = cache.as_ref() {
            if *cached_path == target && at.elapsed() < DISK_PCT_TTL {
                return *pct;
            }
        }
    }
    let pct = statvfs_used_pct(&target).unwrap_or(0.0);
    let mut cache = DISK_PCT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some((Instant::now(), target, pct));
    pct
}

#[cfg(unix)]
fn statvfs_used_pct(path: &std::path::Path) -> Option<f64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs writes into the zeroed struct; c_path is a
    // valid NUL-terminated string for the duration of the call.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
    if rc != 0 || st.f_blocks == 0 {
        return None;
    }
    // f_bavail = blocks available to unprivileged users (matches the
    // old `stat -f -c %a`); f_blocks = total (`%b`).
    let avail = st.f_bavail as f64;
    let total = st.f_blocks as f64;
    Some((((total - avail) / total) * 100.0).clamp(0.0, 100.0) * 10.0).map(|v| v.round() / 10.0)
}

#[cfg(not(unix))]
fn statvfs_used_pct(_path: &std::path::Path) -> Option<f64> {
    None
}

fn read_meminfo() -> (f64, f64) {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return (0.0, 0.0);
    };
    let mut total_kb: f64 = 0.0;
    let mut avail_kb: f64 = 0.0;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.0);
        }
    }
    let total_mb = (total_kb / 1024.0).round();
    let used_mb = ((total_kb - avail_kb).max(0.0) / 1024.0).round();
    (used_mb, total_mb)
}

fn read_block_writes_mb() -> f64 {
    // Prefer Raspberry Pi microSD mmcblk0; fall back to nvme0n1/sda if booted from USB/NVMe
    for dev in ["mmcblk0", "nvme0n1", "sda", "vda"] {
        if let Ok(stat) = fs::read_to_string(format!("/sys/block/{dev}/stat")) {
            let fields: Vec<&str> = stat.split_whitespace().collect();
            if let Some(sectors_written) = fields.get(6).and_then(|s| s.parse::<f64>().ok()) {
                return (sectors_written * 512.0 / (1024.0 * 1024.0) * 10.0).round() / 10.0;
            }
        }
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cpu_times_reads_aggregate_cpu_line() {
        let stat = "cpu  100 20 50 800 30 0 10 0 0 0\ncpu0 50 10 25 400 15 0 5 0 0 0\nintr 0\n";
        assert_eq!(parse_cpu_times(stat), Some((830, 1010)));
    }

    #[test]
    fn parse_cpu_times_rejects_garbage() {
        assert_eq!(parse_cpu_times(""), None);
        assert_eq!(parse_cpu_times("cpu0 1 2 3 4\n"), None);
        assert_eq!(parse_cpu_times("cpu  a b c d\n"), None);
        // Fewer than the 4 core fields is not a usable line.
        assert_eq!(parse_cpu_times("cpu  1 2 3\n"), None);
    }

    #[test]
    fn cpu_usage_between_is_busy_share_of_interval() {
        // 200 ticks elapsed, 50 of them idle -> 75% busy.
        assert_eq!(cpu_usage_between((830, 1010), (880, 1210)), Some(75.0));
        // Fully idle interval -> 0%.
        assert_eq!(cpu_usage_between((100, 1000), (200, 1100)), Some(0.0));
        // Fully busy interval -> 100%.
        assert_eq!(cpu_usage_between((100, 1000), (100, 1100)), Some(100.0));
        // No elapsed ticks -> no measurement, not a fake 0%.
        assert_eq!(cpu_usage_between((100, 1000), (100, 1000)), None);
    }

    #[test]
    fn statvfs_disk_pct_is_in_range_and_cached() {
        // Phase 1.2: no `stat` fork+exec per poll tick.
        let pct = read_disk_used_pct(std::path::Path::new("/"));
        assert!((0.0..=100.0).contains(&pct), "disk pct {pct} out of range");
        // Second call inside the TTL serves the identical cached value.
        assert_eq!(read_disk_used_pct(std::path::Path::new("/")), pct);
    }

    #[test]
    fn read_cpu_usage_pct_returns_a_percentage_after_baseline() {
        // First call seeds the baseline; the second call (after a real
        // interval) must return a percentage in range. /proc/stat is
        // Linux-only, so skip honestly elsewhere.
        if !std::path::Path::new("/proc/stat").exists() {
            return;
        }
        let _ = read_cpu_usage_pct();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let pct = read_cpu_usage_pct();
        let pct = pct.expect("second /proc/stat sample must yield a usage %");
        assert!((0.0..=100.0).contains(&pct), "usage {pct} out of range");
    }
}
