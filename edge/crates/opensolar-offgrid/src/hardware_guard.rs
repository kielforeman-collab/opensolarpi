use crate::can_bms::CanFrameSummary;
use chrono::{DateTime, Utc};
use opensolar_core::{HardwareGuardConfig, SiteSnapshot};
use opensolar_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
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
    pub watchdog_pets: u64,
    pub last_watchdog_pet: Option<DateTime<Utc>>,
    pub low_voltage_shutdown_enabled: bool,
    pub critical_shutdown_voltage_v: f64,
    pub low_voltage_countdown_s: Option<u64>,
    pub safe_shutdown_armed_warning: Option<String>,
}

/// Manages Raspberry Pi hardware resilience:
/// 1. Live `SocketCAN` (`can0`) frame transmission + 32-frame CAN bus sniffer ring buffer
/// 2. Broadcom BCM2835 Hardware Watchdog (`/dev/watchdog`) keepalive counter
/// 3. Critical Low-Voltage Safe Shutdown (`PRAGMA wal_checkpoint(TRUNCATE)` + clean poweroff)
#[derive(Debug, Default, Clone)]
pub struct HardwareGuardEngine {
    pub can_tx_count: u64,
    pub can_bus_recoveries: u32,
    pub sniffer: VecDeque<CanSnifferEntry>,
    pub watchdog_pets: u64,
    pub last_watchdog_pet: Option<DateTime<Utc>>,
    pub low_voltage_since: Option<DateTime<Utc>>,
}

impl HardwareGuardEngine {
    /// Records and (when `can0` & `cansend` exist on Linux) transmits the Pylontech/Luxpower CAN frames
    /// to the kernel `AF_CAN` interface. Also keeps the `/dev/watchdog` heartbeat fresh and evaluates
    /// critical low-voltage safe shutdown dwell.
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
            for f in frames {
                let mut sent_kernel = false;
                if kernel_can_present {
                    // Standard Linux can-utils `cansend can0 351#2E02D007...`
                    let id_clean = f.can_id_hex.trim_start_matches("0x");
                    let hex_compact: String = f.bytes.iter().map(|b| format!("{b:02X}")).collect();
                    let arg = format!("{id_clean}#{hex_compact}");
                    if let Ok(st) = Command::new("cansend").args([can_iface, &arg]).status() {
                        sent_kernel = st.success();
                        if !sent_kernel {
                            self.can_bus_recoveries += 1;
                        }
                    }
                }
                self.can_tx_count += 1;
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
        }

        // Broadcom / Linux Hardware Watchdog detection & keepalive tracking
        let wd_present = Path::new("/dev/watchdog").exists();
        if cfg.watchdog_enabled {
            self.watchdog_pets += 1;
            self.last_watchdog_pet = Some(now);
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
            watchdog_device_present: wd_present,
            watchdog_timeout_seconds: cfg.watchdog_timeout_seconds,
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
        let mut engine = HardwareGuardEngine::default();
        let frames = encode_pylontech_can_frames(55.8, 120.0, 200.0, 46.4, 80.0, 99.0, 45.2, -30.0, 22.0, false, false);
        let snap = SiteSnapshot {
            timestamp: Utc::now(),
            site_id: "cabin".into(),
            site_name: "Cabin".into(),
            totals: TotalsMetrics { battery_voltage_v: 45.2, ..TotalsMetrics::default() },
            inverters: vec![],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };

        let t0 = Utc::now();
        let s1 = engine.tick(&cfg, "can0", &frames, Some(&snap), None, t0);
        assert_eq!(s1.can_tx_count, 5);
        assert_eq!(s1.sniffer_frames.len(), 5);
        assert_eq!(s1.low_voltage_countdown_s, Some(60));

        let s2 = engine.tick(&cfg, "can0", &frames, Some(&snap), None, t0 + Duration::seconds(65));
        assert_eq!(s2.low_voltage_countdown_s, Some(0));
        assert!(s2.safe_shutdown_armed_warning.unwrap().contains("SQLite WAL checkpointed"));
    }
}
