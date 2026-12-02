use opensolar_core::{RemoteConfig, RemoteMode, SystemMetrics};
use std::fs;

/// Collect Raspberry Pi / Linux host system health and SD-card write metrics.
pub fn read_system_metrics(
    data_dir: &std::path::Path,
    mqtt_connected: bool,
    remote: &RemoteConfig,
    tunnel_connected: bool,
    tunnel_rtt_ms: Option<u64>,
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
        RemoteMode::OpenRelay => "open_relay",
        RemoteMode::Tailscale => "tailscale",
        RemoteMode::CloudflareTunnel => "cloudflare_tunnel",
    }
    .to_string();

    let remote_connected = match remote.mode {
        RemoteMode::LocalOnly => false,
        RemoteMode::OpenRelay => tunnel_connected,
        RemoteMode::Tailscale => remote.tailscale_enabled,
        RemoteMode::CloudflareTunnel => remote.cloudflare_tunnel_configured,
    };

    SystemMetrics {
        hostname,
        arch: std::env::consts::ARCH.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        cpu_temp_c,
        load_avg_1m,
        ram_used_mb,
        ram_total_mb,
        disk_used_pct,
        sd_writes_mb_total,
        uptime_seconds,
        mqtt_connected,
        remote_mode,
        remote_connected,
        tunnel_rtt_ms,
    }
}

fn read_disk_used_pct(path: &std::path::Path) -> f64 {
    let target = if path.exists() {
        path
    } else {
        std::path::Path::new("/")
    };
    let out = std::process::Command::new("stat")
        .args(["-f", "-c", "%a %b"])
        .arg(target)
        .output();
    if let Ok(o) = out {
        if o.status.success() {
            let txt = String::from_utf8_lossy(&o.stdout);
            let mut parts = txt.split_whitespace();
            if let (Some(avail_s), Some(total_s)) = (parts.next(), parts.next()) {
                if let (Ok(avail), Ok(total)) = (avail_s.parse::<f64>(), total_s.parse::<f64>()) {
                    if total > 0.0 {
                        let used_pct = ((total - avail) / total) * 100.0;
                        return (used_pct.clamp(0.0, 100.0) * 10.0).round() / 10.0;
                    }
                }
            }
        }
    }
    0.0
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
