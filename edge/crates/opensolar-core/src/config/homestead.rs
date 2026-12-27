#[allow(unused_imports)]
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OfflineBackupConfig {
    pub enabled: bool,
    /// Local USB mount point (e.g. `/mnt/usb-backup`) or fallback `<data_dir>/backups`.
    pub target_dir: Option<String>,
    pub keep_last: usize,
    pub interval_hours: u32,
}
impl Default for OfflineBackupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_dir: None,
            keep_last: 14,
            interval_hours: 24,
        }
    }
}
// --- Phase 6: Whole-Homestead Off-Grid OS, Hardware Resilience & Zero-Internet Alerting ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DcShuntConfig {
    pub enabled: bool,
    /// Serial device path for Victron SmartShunt / BMV-712 VE.Direct USB cable (19200 8N1).
    pub vedirect_port: String,
    /// Optional second VE.Direct serial port for Victron SmartSolar external DC MPPT.
    pub external_mppt_vedirect_port: Option<String>,
    /// Alert threshold for parallel inverter load-sharing divergence (%).
    pub parallel_divergence_alert_pct: f64,
}
impl Default for DcShuntConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            vedirect_port: "/dev/serial/by-id/usb-Victron_SmartShunt-if00-port0".into(),
            external_mppt_vedirect_port: None,
            parallel_divergence_alert_pct: 15.0,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HomesteadSensorsConfig {
    pub enabled: bool,
    /// Optional local ESPHome HTTP URL for cistern ultrasonic level (`/sensor/cistern_pct`).
    pub cistern_endpoint: Option<String>,
    pub cistern_capacity_gallons: f64,
    /// Gate well-pump opportunity dump load once cistern reaches this fill %.
    pub cistern_stop_pump_pct: f64,
    pub cistern_low_alert_pct: f64,
    /// Optional local ESPHome/Modbus URL for propane or diesel generator tank (`/sensor/fuel_pct`).
    pub fuel_tank_endpoint: Option<String>,
    pub fuel_tank_type: String,
    pub fuel_tank_capacity_units: f64,
    pub fuel_tank_low_alert_pct: f64,
    /// Optional Linux 1-Wire DS18B20 probe path (`/sys/bus/w1/devices/28-.../w1_slave`).
    pub battery_room_w1_path: Option<String>,
    /// Optional local ESPHome/I2C weather/barometer endpoint.
    pub barometer_endpoint: Option<String>,
}
impl Default for HomesteadSensorsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cistern_endpoint: None,
            cistern_capacity_gallons: 2500.0,
            cistern_stop_pump_pct: 90.0,
            cistern_low_alert_pct: 25.0,
            fuel_tank_endpoint: None,
            fuel_tank_type: "propane".into(),
            fuel_tank_capacity_units: 250.0,
            fuel_tank_low_alert_pct: 20.0,
            battery_room_w1_path: None,
            barometer_endpoint: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalAlertingConfig {
    pub meshtastic_enabled: bool,
    /// Local Meshtastic Wi-Fi node HTTP URL (e.g. `http://meshtastic.local`) or serial port.
    pub meshtastic_endpoint: String,
    pub meshtastic_channel: u8,
    pub sms_modem_enabled: bool,
    pub sms_modem_port: String,
    pub sms_recipient_e164: Option<String>,
    pub cabin_beacon_enabled: bool,
    pub cabin_beacon_gpio_pin: u8,
}
impl Default for LocalAlertingConfig {
    fn default() -> Self {
        Self {
            meshtastic_enabled: false,
            meshtastic_endpoint: "http://meshtastic.local".into(),
            meshtastic_channel: 0,
            sms_modem_enabled: false,
            sms_modem_port: "/dev/ttyUSB2".into(),
            sms_recipient_e164: None,
            cabin_beacon_enabled: true,
            cabin_beacon_gpio_pin: 17,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwareGuardConfig {
    pub socketcan_tx_enabled: bool,
    pub watchdog_enabled: bool,
    pub watchdog_timeout_seconds: u32,
    pub low_voltage_shutdown_enabled: bool,
    /// Trigger clean SQLite WAL checkpoint + safe Pi poweroff below this bus voltage (V).
    pub critical_shutdown_voltage_v: f64,
    pub shutdown_dwell_seconds: u64,
}
impl Default for HardwareGuardConfig {
    fn default() -> Self {
        Self {
            socketcan_tx_enabled: false,
            watchdog_enabled: true,
            watchdog_timeout_seconds: 15,
            low_voltage_shutdown_enabled: false, // Safety opt-in before powering off host Pi
            critical_shutdown_voltage_v: 46.0,
            shutdown_dwell_seconds: 60,
        }
    }
}
