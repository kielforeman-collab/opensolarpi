use crate::can_bms::CanFrameSummary;
use chrono::{DateTime, Utc};
use opensolar_core::{HardwareGuardConfig, SiteSnapshot};
use opensolar_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanSnifferEntry {
    pub timestamp: DateTime<Utc>,
    pub interface: String,
    pub direction: String, // "TX" | "RX"
    pub can_id_hex: String,
    pub payload_hex: String,
    pub delivered_to_kernel: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareGuardStatus {
    pub socketcan_tx_enabled: bool,
    pub socketcan_interface: String,
    pub socketcan_live_kernel: bool,
    pub can_tx_count: u64,
    pub can_bus_recoveries: u32,
    pub sniffer_frames: Vec<CanSnifferEntry>,
    pub watchdog_enabled: bool,
    pub watchdog_device_present: bool,
    pub watchdog_timeout_seconds: u32,
    #[serde(default)]
    pub watchdog_timeout_applied: bool,
    #[serde(default)]
    pub watchdog_timeout_error: Option<String>,
    pub watchdog_pets: u64,
    pub last_watchdog_pet: Option<DateTime<Utc>>,
    pub low_voltage_shutdown_enabled: bool,
    pub critical_shutdown_voltage_v: f64,
    pub low_voltage_countdown_s: Option<u64>,
    pub safe_shutdown_armed_warning: Option<String>,
}

/// Owned file handle to `/dev/watchdog` (or a test device file) that sends the Linux
/// magic-close byte (`'V'`) on clean shutdown so the kernel disarms the hardware timer.
#[derive(Debug)]
struct WatchdogHandle {
    file: File,
    configured_timeout_s: Option<u32>,
    last_ioctl_error: Option<String>,
}

impl WatchdogHandle {
    fn open(path: &Path, timeout_s: u32) -> std::io::Result<Self> {
        let file = OpenOptions::new().write(true).open(path)?;
        let mut handle = Self {
            file,
            configured_timeout_s: None,
            last_ioctl_error: None,
        };
        handle.apply_timeout(timeout_s);
        Ok(handle)
    }

    fn apply_timeout(&mut self, timeout_s: u32) {
        let clamped = timeout_s.clamp(5, 120);
        if self.configured_timeout_s == Some(clamped) {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::io::AsRawFd;
            // Linux WDIOC_SETTIMEOUT = _IOWR('W', 6, int) = 0xC004_5706
            const WDIOC_SETTIMEOUT: libc::c_ulong = 0xC004_5706;
            let mut val: libc::c_int = clamped as libc::c_int;
            let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), WDIOC_SETTIMEOUT as _, &mut val) };
            if rc == 0 {
                self.configured_timeout_s = Some(val.max(1) as u32);
                self.last_ioctl_error = None;
            } else {
                self.configured_timeout_s = None;
                let err = std::io::Error::last_os_error();
                self.last_ioctl_error = Some(format!("WDIOC_SETTIMEOUT({clamped}s) failed: {err}"));
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.configured_timeout_s = None;
        }
    }

    fn pet(&mut self) -> std::io::Result<()> {
        // Any non-'V' byte resets the Linux hardware watchdog timer.
        self.file.write_all(b"\x01")?;
        self.file.flush()
    }
}

impl Drop for WatchdogHandle {
    fn drop(&mut self) {
        // Linux watchdog magic-close: writing 'V' before closing disarms the hardware timer cleanly.
        let _ = self.file.write_all(b"V");
        let _ = self.file.flush();
    }
}

/// Encodes a `CanFrameSummary` into the 16-byte Linux kernel `struct can_frame` ABI layout:
/// `[can_id: u32 (native endian), can_dlc: u8, pad(3), data: [u8; 8]]`.
pub fn encode_socketcan_frame(frame: &CanFrameSummary) -> Option<[u8; 16]> {
    let hex = frame
        .can_id_hex
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    let raw_id = u32::from_str_radix(hex, 16).ok()?;
    let can_id = if raw_id > 0x7FF {
        // Extended 29-bit frame identifier flag (`CAN_EFF_FLAG`)
        (raw_id & 0x1FFF_FFFF) | 0x8000_0000
    } else {
        raw_id
    };
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&can_id.to_ne_bytes());
    out[4] = frame.bytes.len().min(8) as u8;
    out[8..16].copy_from_slice(&frame.bytes);
    Some(out)
}

/// Persistent native Linux `AF_CAN` (`SOCK_RAW`, `CAN_RAW`) socket handle.
/// Avoids spawning `cansend` subprocesses on every CAN frame.
#[derive(Debug)]
struct SocketCanHandle {
    interface: String,
    #[cfg(target_os = "linux")]
    fd: libc::c_int,
}

impl SocketCanHandle {
    #[cfg(target_os = "linux")]
    fn open(interface: &str) -> std::io::Result<Self> {
        use std::ffi::CString;
        const CAN_RAW: libc::c_int = 1;

        #[repr(C)]
        struct SockAddrCan {
            can_family: libc::sa_family_t,
            can_ifindex: libc::c_int,
            rx_id: u32,
            tx_id: u32,
        }

        let c_iface = CString::new(interface).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid CAN interface")
        })?;
        // Resolve interface index cleanly via POSIX `if_nametoindex`
        let ifindex = unsafe { libc::if_nametoindex(c_iface.as_ptr()) };
        if ifindex == 0 {
            return Err(std::io::Error::last_os_error());
        }

        let fd = unsafe { libc::socket(libc::AF_CAN, libc::SOCK_RAW | libc::SOCK_CLOEXEC, CAN_RAW) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }

        let addr = SockAddrCan {
            can_family: libc::AF_CAN as libc::sa_family_t,
            can_ifindex: ifindex as libc::c_int,
            rx_id: 0,
            tx_id: 0,
        };
        let rc = unsafe {
            libc::bind(
                fd,
                (&addr as *const SockAddrCan).cast::<libc::sockaddr>(),
                std::mem::size_of::<SockAddrCan>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(err);
        }

        Ok(Self {
            interface: interface.to_string(),
            fd,
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn open(_interface: &str) -> std::io::Result<Self> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "SocketCAN is only supported on Linux",
        ))
    }

    #[cfg(target_os = "linux")]
    fn send_frame(&self, frame_bytes: &[u8; 16]) -> std::io::Result<()> {
        let written = unsafe {
            libc::write(
                self.fd,
                frame_bytes.as_ptr().cast::<libc::c_void>(),
                frame_bytes.len(),
            )
        };
        if written == frame_bytes.len() as isize {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn send_frame(&self, _frame_bytes: &[u8; 16]) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "SocketCAN is only supported on Linux",
        ))
    }
}

#[cfg(target_os = "linux")]
impl Drop for SocketCanHandle {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}

/// Manages Raspberry Pi hardware resilience:
/// 1. Live `SocketCAN` (`can0`) native `AF_CAN` frame transmission + 25-frame CAN bus sniffer ring buffer
/// 2. Real Broadcom BCM2835 / Linux Hardware Watchdog (`/dev/watchdog`) keepalive + magic-close
/// 3. Critical Low-Voltage Safe Shutdown (`PRAGMA wal_checkpoint(TRUNCATE)` + clean poweroff)
#[derive(Debug)]
pub struct HardwareGuardEngine {
    pub can_tx_count: u64,
    pub can_bus_recoveries: u32,
    pub sniffer: VecDeque<CanSnifferEntry>,
    pub watchdog_pets: u64,
    pub last_watchdog_pet: Option<DateTime<Utc>>,
    pub low_voltage_since: Option<DateTime<Utc>>,
    watchdog_path: PathBuf,
    watchdog_handle: Option<WatchdogHandle>,
    socketcan_handle: Option<SocketCanHandle>,
}

impl Default for HardwareGuardEngine {
    fn default() -> Self {
        Self::with_watchdog_path(PathBuf::from("/dev/watchdog"))
    }
}

impl HardwareGuardEngine {
    pub fn with_watchdog_path(watchdog_path: PathBuf) -> Self {
        Self {
            can_tx_count: 0,
            can_bus_recoveries: 0,
            sniffer: VecDeque::new(),
            watchdog_pets: 0,
            last_watchdog_pet: None,
            low_voltage_since: None,
            watchdog_path,
            watchdog_handle: None,
            socketcan_handle: None,
        }
    }

    /// Explicitly closes the watchdog handle (writing magic-close `'V'`) if open.
    pub fn close_watchdog(&mut self) {
        self.watchdog_handle = None;
    }

    /// Pure read-only hardware guard snapshot.
    /// Does NOT transmit CAN frames, pet `/dev/watchdog`, mutate `low_voltage_since`,
    /// checkpoint SQLite, or trigger system poweroff.
    pub fn status(
        &self,
        cfg: &HardwareGuardConfig,
        can_iface: &str,
        snap: Option<&SiteSnapshot>,
        now: DateTime<Utc>,
    ) -> HardwareGuardStatus {
        let kernel_can_present = Path::new("/sys/class/net").join(can_iface).exists();
        let wd_present = self.watchdog_path.exists() && self.watchdog_handle.is_some();
        let bus_v = snap.map(|s| s.totals.battery_voltage_v).unwrap_or(52.8);

        let (countdown, warning) = if let Some(since) = self.low_voltage_since {
            let elapsed = (now - since).num_seconds().max(0) as u64;
            let rem = cfg.shutdown_dwell_seconds.saturating_sub(elapsed);
            let warn = if rem == 0 {
                format!(
                    "CRITICAL LVD ({bus_v:.2}V ≤ {:.1}V): shutdown dwell reached",
                    cfg.critical_shutdown_voltage_v
                )
            } else {
                format!(
                    "Low battery bus voltage ({bus_v:.2}V ≤ {:.1}V) — safe shutdown in {rem}s",
                    cfg.critical_shutdown_voltage_v
                )
            };
            (Some(rem), Some(warn))
        } else {
            (None, None)
        };

        HardwareGuardStatus {
            socketcan_tx_enabled: cfg.socketcan_tx_enabled,
            socketcan_interface: can_iface.into(),
            socketcan_live_kernel: kernel_can_present,
            can_tx_count: self.can_tx_count,
            can_bus_recoveries: self.can_bus_recoveries,
            sniffer_frames: self.sniffer.iter().cloned().collect(),
            watchdog_enabled: cfg.watchdog_enabled,
            watchdog_device_present: wd_present,
            watchdog_timeout_seconds: self
                .watchdog_handle
                .as_ref()
                .and_then(|h| h.configured_timeout_s)
                .unwrap_or(cfg.watchdog_timeout_seconds),
            watchdog_timeout_applied: self
                .watchdog_handle
                .as_ref()
                .is_some_and(|h| h.configured_timeout_s.is_some()),
            watchdog_timeout_error: self
                .watchdog_handle
                .as_ref()
                .and_then(|h| h.last_ioctl_error.clone()),
            watchdog_pets: self.watchdog_pets,
            last_watchdog_pet: self.last_watchdog_pet,
            low_voltage_shutdown_enabled: cfg.low_voltage_shutdown_enabled,
            critical_shutdown_voltage_v: cfg.critical_shutdown_voltage_v,
            low_voltage_countdown_s: countdown,
            safe_shutdown_armed_warning: warning,
        }
    }

    /// Records and (when `can0` exists on Linux) transmits the Pylontech/Luxpower CAN frames
    /// over a persistent native `AF_CAN` (`SOCK_RAW`) socket — zero subprocess forks.
    /// Also opens and pets `/dev/watchdog` on each tick (only incrementing `watchdog_pets`
    /// when a real keepalive write succeeds) and evaluates critical LVD.
    pub fn tick(
        &mut self,
        cfg: &HardwareGuardConfig,
        can_iface: &str,
        frames: &[CanFrameSummary],
        snap: Option<&SiteSnapshot>,
        storage: Option<&Storage>,
        now: DateTime<Utc>,
    ) -> HardwareGuardStatus {
        let kernel_can_present = Path::new("/sys/class/net").join(can_iface).exists();

        if cfg.socketcan_tx_enabled {
            if kernel_can_present {
                let need_reopen = self
                    .socketcan_handle
                    .as_ref()
                    .map(|h| h.interface != can_iface)
                    .unwrap_or(true);
                if need_reopen {
                    self.socketcan_handle = SocketCanHandle::open(can_iface).ok();
                }
            } else {
                self.socketcan_handle = None;
            }

            for f in frames {
                let mut sent_kernel = false;
                if kernel_can_present {
                    if let Some(raw_frame) = encode_socketcan_frame(f) {
                        if let Some(handle) = self.socketcan_handle.as_ref() {
                            if handle.send_frame(&raw_frame).is_ok() {
                                sent_kernel = true;
                            } else {
                                // Reopen once on bus error
                                self.can_bus_recoveries += 1;
                                self.socketcan_handle = SocketCanHandle::open(can_iface).ok();
                                if let Some(reopened) = self.socketcan_handle.as_ref() {
                                    sent_kernel = reopened.send_frame(&raw_frame).is_ok();
                                }
                            }
                        } else {
                            self.can_bus_recoveries += 1;
                        }
                    }
                }
                if sent_kernel {
                    self.can_tx_count += 1;
                }
                if self.sniffer.len() >= 25 {
                    self.sniffer.pop_back();
                }
                self.sniffer.push_front(CanSnifferEntry {
                    timestamp: now,
                    interface: can_iface.into(),
                    direction: "TX".into(),
                    can_id_hex: f.can_id_hex.clone(),
                    payload_hex: f.payload_hex.clone(),
                    delivered_to_kernel: sent_kernel,
                });
            }
        } else if self.socketcan_handle.is_some() {
            self.socketcan_handle = None;
        }

        // Real Linux Hardware Watchdog: open once, set timeout via ioctl, write keepalive byte,
        // magic-close ('V') when disabled or dropped. Never increment watchdog_pets unless a real
        // write succeeded.
        let wd_present = self.watchdog_path.exists();
        if cfg.watchdog_enabled && wd_present {
            if self.watchdog_handle.is_none() {
                if let Ok(handle) =
                    WatchdogHandle::open(&self.watchdog_path, cfg.watchdog_timeout_seconds)
                {
                    self.watchdog_handle = Some(handle);
                }
            }
            if let Some(handle) = self.watchdog_handle.as_mut() {
                handle.apply_timeout(cfg.watchdog_timeout_seconds);
                if handle.pet().is_ok() {
                    self.watchdog_pets += 1;
                    self.last_watchdog_pet = Some(now);
                } else {
                    // Reopen on next tick if fd broke
                    self.watchdog_handle = None;
                }
            }
        } else if self.watchdog_handle.is_some() {
            // Disabled or device disappeared -> drop handle cleanly (sends magic close 'V')
            self.watchdog_handle = None;
        }

        // Critical Low-Voltage Safe Shutdown Dwell Guard
        let bus_v = snap.map(|s| s.totals.battery_voltage_v).unwrap_or(52.8);
        let mut countdown: Option<u64> = None;
        let mut warning: Option<String> = None;

        if bus_v > 15.0 && bus_v <= cfg.critical_shutdown_voltage_v {
            if self.low_voltage_since.is_none() {
                self.low_voltage_since = Some(now);
            }
            let elapsed = (now - self.low_voltage_since.unwrap()).num_seconds().max(0) as u64;
            let rem = cfg.shutdown_dwell_seconds.saturating_sub(elapsed);
            countdown = Some(rem);
            if rem == 0 {
                if let Some(st) = storage {
                    let _ = st.checkpoint_wal();
                }
                if cfg.low_voltage_shutdown_enabled {
                    warning = Some(format!(
                        "CRITICAL LVD ({bus_v:.2}V ≤ {:.1}V): SQLite WAL checkpointed; safe poweroff initiated.",
                        cfg.critical_shutdown_voltage_v
                    ));
                    let _ = Command::new("systemctl").arg("poweroff").status();
                } else {
                    warning = Some(format!(
                        "CRITICAL LVD ({bus_v:.2}V ≤ {:.1}V): SQLite WAL checkpointed (auto-poweroff is opt-in/disabled).",
                        cfg.critical_shutdown_voltage_v
                    ));
                }
            } else {
                warning = Some(format!(
                    "Low battery bus voltage ({bus_v:.2}V ≤ {:.1}V) — safe shutdown in {rem}s",
                    cfg.critical_shutdown_voltage_v
                ));
            }
        } else {
            self.low_voltage_since = None;
        }

        HardwareGuardStatus {
            socketcan_tx_enabled: cfg.socketcan_tx_enabled,
            socketcan_interface: can_iface.into(),
            socketcan_live_kernel: kernel_can_present,
            can_tx_count: self.can_tx_count,
            can_bus_recoveries: self.can_bus_recoveries,
            sniffer_frames: self.sniffer.iter().cloned().collect(),
            watchdog_enabled: cfg.watchdog_enabled,
            watchdog_device_present: wd_present && self.watchdog_handle.is_some(),
            watchdog_timeout_seconds: self
                .watchdog_handle
                .as_ref()
                .and_then(|h| h.configured_timeout_s)
                .unwrap_or(cfg.watchdog_timeout_seconds),
            watchdog_timeout_applied: self
                .watchdog_handle
                .as_ref()
                .is_some_and(|h| h.configured_timeout_s.is_some()),
            watchdog_timeout_error: self
                .watchdog_handle
                .as_ref()
                .and_then(|h| h.last_ioctl_error.clone()),
            watchdog_pets: self.watchdog_pets,
            last_watchdog_pet: self.last_watchdog_pet,
            low_voltage_shutdown_enabled: cfg.low_voltage_shutdown_enabled,
            critical_shutdown_voltage_v: cfg.critical_shutdown_voltage_v,
            low_voltage_countdown_s: countdown,
            safe_shutdown_armed_warning: warning,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::can_bms::encode_pylontech_can_frames;
    use chrono::Duration;
    use opensolar_core::{BatteryBankMetrics, SystemMetrics, TotalsMetrics};

    #[test]
    fn hardware_guard_tracks_can_sniffer_and_low_voltage_shutdown_dwell() {
        let cfg = HardwareGuardConfig {
            socketcan_tx_enabled: true,
            watchdog_enabled: true,
            watchdog_timeout_seconds: 15,
            low_voltage_shutdown_enabled: false,
            critical_shutdown_voltage_v: 46.0,
            shutdown_dwell_seconds: 60,
        };
        let mut engine = HardwareGuardEngine::with_watchdog_path(PathBuf::from(
            "/nonexistent/opensolarpi-watchdog-test",
        ));
        let frames = encode_pylontech_can_frames(
            55.8, 120.0, 200.0, 46.4, 80.0, 99.0, 45.2, -30.0, 22.0, false, false,
        );
        let snap = SiteSnapshot {
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            site_id: "cabin".into(),
            site_name: "Cabin".into(),
            totals: TotalsMetrics {
                battery_voltage_v: 45.2,
                ..TotalsMetrics::default()
            },
            inverters: vec![],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };

        let t0 = Utc::now();
        let s1 = engine.tick(&cfg, "can0", &frames, Some(&snap), None, t0);
        // Without a real kernel can0 interface, can_tx_count must stay 0 (honest delivery count)
        assert_eq!(s1.can_tx_count, 0);
        assert_eq!(s1.sniffer_frames.len(), 5);
        assert!(s1.sniffer_frames.iter().all(|f| !f.delivered_to_kernel));
        assert_eq!(s1.low_voltage_countdown_s, Some(60));
        // Missing /dev/watchdog must NOT falsely report pets
        assert!(!s1.watchdog_device_present);
        assert!(!s1.watchdog_timeout_applied);
        assert_eq!(s1.watchdog_pets, 0);
        assert!(s1.last_watchdog_pet.is_none());

        let s2 = engine.tick(
            &cfg,
            "can0",
            &frames,
            Some(&snap),
            None,
            t0 + Duration::seconds(65),
        );
        assert_eq!(s2.low_voltage_countdown_s, Some(0));
        assert!(s2
            .safe_shutdown_armed_warning
            .unwrap()
            .contains("SQLite WAL checkpointed"));
    }

    #[test]
    fn watchdog_opens_once_writes_keepalive_bytes_and_magic_closes_on_shutdown() {
        let tmp_wd = std::env::temp_dir().join(format!(
            "osp_watchdog_test_{}.dev",
            std::process::id()
        ));
        // Create writable file simulating /dev/watchdog
        std::fs::write(&tmp_wd, b"").unwrap();

        let cfg = HardwareGuardConfig {
            socketcan_tx_enabled: false,
            watchdog_enabled: true,
            watchdog_timeout_seconds: 15,
            low_voltage_shutdown_enabled: false,
            critical_shutdown_voltage_v: 46.0,
            shutdown_dwell_seconds: 60,
        };

        {
            let mut engine = HardwareGuardEngine::with_watchdog_path(tmp_wd.clone());
            let t0 = Utc::now();
            let s1 = engine.tick(&cfg, "can0", &[], None, None, t0);
            assert!(s1.watchdog_device_present);
            // Regular file returns ENOTTY on WDIOC_SETTIMEOUT -> must NOT falsely claim timeout applied
            assert!(
                !s1.watchdog_timeout_applied,
                "Regular file failing WDIOC_SETTIMEOUT ioctl must not report watchdog_timeout_applied=true"
            );
            assert!(engine
                .watchdog_handle
                .as_ref()
                .unwrap()
                .configured_timeout_s
                .is_none());
            assert_eq!(s1.watchdog_pets, 1);
            assert!(s1.last_watchdog_pet.is_some());

            let s2 = engine.tick(&cfg, "can0", &[], None, None, t0 + Duration::seconds(5));
            assert_eq!(s2.watchdog_pets, 2);

            let s3 = engine.tick(&cfg, "can0", &[], None, None, t0 + Duration::seconds(10));
            assert_eq!(s3.watchdog_pets, 3);
            // Drop engine -> writes magic-close 'V'
        }

        let bytes = std::fs::read(&tmp_wd).unwrap();
        assert_eq!(
            bytes, b"\x01\x01\x01V",
            "Expected 3 keepalive bytes followed by Linux magic-close 'V'"
        );
        let _ = std::fs::remove_file(&tmp_wd);
    }

    #[test]
    fn socketcan_frame_encoding_matches_linux_can_frame_abi() {
        let frames = encode_pylontech_can_frames(
            55.8, 120.0, 200.0, 46.4, 80.0, 99.0, 52.8, 10.0, 24.0, false, false,
        );
        let f351 = &frames[0];
        assert_eq!(f351.can_id_hex, "0x351");

        let raw = encode_socketcan_frame(f351).expect("0x351 must encode");
        assert_eq!(raw.len(), 16);
        assert_eq!(u32::from_ne_bytes([raw[0], raw[1], raw[2], raw[3]]), 0x351);
        assert_eq!(raw[4], 8, "DLC must be 8 bytes");
        assert_eq!(&raw[5..8], &[0, 0, 0], "padding bytes must be zero");
        assert_eq!(&raw[8..16], &f351.bytes);

        // Extended 29-bit CAN ID sets CAN_EFF_FLAG (0x8000_0000)
        let ext = CanFrameSummary {
            can_id_hex: "0x18FF50E5".into(),
            label: "ext".into(),
            bytes: [1, 2, 3, 4, 5, 6, 7, 8],
            payload_hex: "01 02 03 04 05 06 07 08".into(),
        };
        let ext_raw = encode_socketcan_frame(&ext).unwrap();
        assert_eq!(
            u32::from_ne_bytes([ext_raw[0], ext_raw[1], ext_raw[2], ext_raw[3]]),
            0x18FF_50E5 | 0x8000_0000
        );

        // Missing kernel interface fails cleanly via native syscall (no subprocess)
        assert!(SocketCanHandle::open("osp_nonexistent_can99").is_err());
    }
}
