//! Compact, zero-heap-churn telemetry data model and staleness watchdog.
//!
//! Designed against PLAN.md §4 (staleness rule) and §5 (memory budget):
//! - Fixed arrays (`[PvString; 4]`, `[PackReading; 10]`, `[u16; 288]`) — zero `Vec`s or `String`s
//!   in the telemetry hot path.
//! - Every sensor domain carries a monotonic millisecond timestamp; readings older than
//!   `STALE_AFTER_MS` (or never populated) render as `"—"` / stale so a dead poller can never
//!   look like a healthy system.

/// Number of PV strings on the RUiXU RX-12K (MPPT 1 = Strings 1–2, MPPT 2 = Strings 3–4).
pub const NUM_PV_STRINGS: usize = 4;
/// Number of RX-LFP48100 battery packs on RS485 #2 (51.2 kWh / 1,000 Ah @ 51.2 V nominal).
pub const NUM_PACKS: usize = 10;
/// 24-hour home-load history: 1 sample every 5 minutes = 288 samples (576 bytes).
pub const LOAD_HISTORY_LEN: usize = 288;
/// Default staleness threshold (5 seconds for a 1-second Modbus poll loop — PLAN.md §4).
pub const STALE_AFTER_MS: u64 = 5_000;
/// Nominal operating pack voltage used for the mini off-nominal deviation bars (53.0 V).
pub const PACK_NOMINAL_DECI_V: i16 = 530;
/// Full-scale voltage deviation (±0.5 V -> ±5 deci-volts) for the mini deviation bars.
pub const PACK_DEV_FULL_SCALE_DECI_V: i16 = 5;

/// Single PV string reading (fixed-point, 8 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PvString {
    /// Power in watts (e.g. 1720 = 1.72 kW).
    pub power_w: u16,
    /// Voltage in volts (e.g. 342 V).
    pub voltage_v: u16,
    /// Current in deci-amps (e.g. 50 = 5.0 A).
    pub current_da: u16,
    /// MPPT channel index (1 or 2).
    pub mppt_id: u8,
    pub _pad: u8,
}

impl PvString {
    pub const ZERO: Self = Self {
        power_w: 0,
        voltage_v: 0,
        current_da: 0,
        mppt_id: 1,
        _pad: 0,
    };
}

/// Single RX-LFP48100 battery pack reading (fixed-point, 10 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackReading {
    /// State of charge 0..=100%.
    pub soc_pct: u8,
    /// Pack health status: 0 = Good, 1 = Warn, 2 = Fault.
    pub health: u8,
    /// Pack voltage in deci-volts (e.g. 530 = 53.0 V).
    pub voltage_dv: i16,
    /// Pack temperature in whole °C.
    pub temp_c: i8,
    pub _pad: u8,
    /// Charge/discharge cycle count.
    pub cycles: u16,
}

impl PackReading {
    pub const ZERO: Self = Self {
        soc_pct: 0,
        health: 0,
        voltage_dv: 0,
        temp_c: 0,
        _pad: 0,
        cycles: 0,
    };

    /// Returns `(normalized_deviation, state)` where state is `0=nominal`, `1=under`, `2=over`.
    pub fn voltage_deviation(&self) -> (f32, i32) {
        let diff = self.voltage_dv - PACK_NOMINAL_DECI_V;
        if diff == 0 {
            (0.0, 0)
        } else {
            let norm = (diff as f32 / PACK_DEV_FULL_SCALE_DECI_V as f32).clamp(-1.0, 1.0);
            if diff < 0 {
                (norm, 1)
            } else {
                (norm, 2)
            }
        }
    }

    pub fn health_str(&self) -> &'static str {
        match self.health {
            0 => "Good",
            1 => "Check",
            _ => "Fault",
        }
    }
}

/// Inverter operational mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InverterMode {
    OffGrid,
    GridTied,
    GeneratorCharge,
    Standby,
    Fault,
}

impl InverterMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OffGrid => "Off-grid mode",
            Self::GridTied => "Grid-tied mode",
            Self::GeneratorCharge => "Generator charge",
            Self::Standby => "Standby",
            Self::Fault => "Fault",
        }
    }
}

/// Inverter telemetry from RS485 #1 (RUiXU RX-12K).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InverterReading {
    pub mode: InverterMode,
    /// Grid voltage present (drives the center title-bar pylon icon).
    pub grid_present: bool,
    /// AC output voltage in deci-volts (e.g. 1204 = 120.4 V).
    pub ac_out_dv: u16,
    /// AC frequency in deci-Hz (e.g. 600 = 60.0 Hz).
    pub ac_freq_dhz: u16,
    /// Inverter heatsink/internal temperature in °C.
    pub temp_c: i16,
    /// Current home load in watts (e.g. 3240 = 3.24 kW).
    pub load_w: u16,
    /// Today's PV production in deci-kWh (e.g. 318 = 31.8 kWh).
    pub pv_today_dkwh: u16,
    /// Peak PV today in deci-kW (e.g. 76 = 7.6 kW).
    pub pv_peak_dkw: u16,
    /// Configured array capacity in deci-kWp (e.g. 84 = 8.4 kWp).
    pub array_size_dkwp: u16,
    /// Today's home load energy in deci-kWh (e.g. 186 = 18.6 kWh).
    pub load_today_dkwh: u16,
    /// Peak home load today in deci-kW (e.g. 79 = 7.9 kW).
    pub load_peak_dkw: u16,
    /// Peak home load timestamp (minutes since 00:00, e.g. 19*60+40 = 1180 -> "19:40").
    pub load_peak_minute: u16,
    /// Day average load in centi-kW (e.g. 78 = 0.78 kW).
    pub load_avg_ckw: u16,
    /// Bank net power in watts (positive = charging, negative = discharging).
    pub batt_power_w: i32,
    /// Bank charge/discharge current in whole amps (signed).
    pub batt_current_a: i16,
    /// Bank live voltage in deci-volts (e.g. 531 = 53.1 V).
    pub batt_voltage_dv: u16,
    /// Bank overall SOC 0..=100%.
    pub bank_soc_pct: u8,
    /// Four PV strings.
    pub strings: [PvString; NUM_PV_STRINGS],
}

impl InverterReading {
    pub fn total_pv_w(&self) -> u32 {
        self.strings.iter().map(|s| s.power_w as u32).sum()
    }

    /// Remaining bank energy in deci-kWh based on 51.2 kWh nominal capacity.
    pub fn energy_remaining_dkwh(&self) -> u16 {
        ((512u32 * self.bank_soc_pct as u32 + 50) / 100) as u16
    }
}

/// Generator monitoring telemetry (from RS485 #1 once verified in Phase 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneratorTelemetry {
    pub running: bool,
    /// Generator output power in watts (e.g. 0 = 0.00 kW).
    pub output_w: u16,
    /// Generator AC voltage in volts (PLAN.md §6: displayed on main generator card).
    pub voltage_v: u16,
    /// Days since last run.
    pub last_run_days_ago: u16,
    /// Duration of last run in minutes (e.g. 84 = "1 h 24 min").
    pub last_run_minutes: u16,
    /// Lifetime runtime hours.
    pub total_runtime_hours: u16,
    /// Total generator start count.
    pub total_starts: u16,
}

/// Fixed 288-sample circular ring buffer for 24-hour home load (1 sample / 5 min = 576 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadHistory24h {
    /// Load samples in watts (0..=65535 W).
    pub samples_w: [u16; LOAD_HISTORY_LEN],
    /// Next write slot index in `0..LOAD_HISTORY_LEN`.
    pub head: u16,
    /// Number of populated samples (up to 288).
    pub count: u16,
}

impl LoadHistory24h {
    pub const fn new_empty() -> Self {
        Self {
            samples_w: [0; LOAD_HISTORY_LEN],
            head: 0,
            count: 0,
        }
    }

    /// Push a new 5-minute load sample in watts.
    pub fn push(&mut self, watts: u16) {
        let idx = (self.head as usize) % LOAD_HISTORY_LEN;
        self.samples_w[idx] = watts;
        self.head = ((idx + 1) % LOAD_HISTORY_LEN) as u16;
        if (self.count as usize) < LOAD_HISTORY_LEN {
            self.count += 1;
        }
    }

    /// Read sample `i` in chronological order (`0` = oldest, `count - 1` = newest).
    pub fn get_chronological(&self, i: usize) -> u16 {
        let c = self.count as usize;
        if c == 0 || i >= c {
            return 0;
        }
        let start = if c < LOAD_HISTORY_LEN {
            0
        } else {
            self.head as usize
        };
        self.samples_w[(start + i) % LOAD_HISTORY_LEN]
    }

    /// Downsample the 288-sample history into `N` display columns normalized to `[0.0, 1.0]`
    /// against `max_w` (e.g. 8000 W = 8 kW chart ceiling).
    pub fn normalized_columns<const N: usize>(&self, max_w: u16) -> [f32; N] {
        let mut out = [0.0f32; N];
        let c = self.count as usize;
        if c == 0 || max_w == 0 {
            return out;
        }
        for (col, slot) in out.iter_mut().enumerate() {
            let s0 = (col * c) / N;
            let s1 = (((col + 1) * c) / N).max(s0 + 1).min(c);
            let mut sum: u32 = 0;
            for idx in s0..s1 {
                sum += self.get_chronological(idx) as u32;
            }
            let avg = sum as f32 / (s1 - s0) as f32;
            *slot = (avg / max_w as f32).clamp(0.0, 1.0);
        }
        out
    }
}

/// Ethernet runtime status (hardwired 100 Mbps PoE only — NO Wi-Fi/BT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkRuntime {
    pub link_up: bool,
    pub speed_mbps: u16,
    pub dhcp_active: bool,
    pub active_ip: [u8; 4],
}

/// Complete shared monitor state guarded by a mutex between FreeRTOS tasks and the Slint UI.
#[derive(Debug, Clone, Copy)]
pub struct MonitorState {
    pub inverter: InverterReading,
    pub packs: [PackReading; NUM_PACKS],
    pub generator: GeneratorTelemetry,
    pub load_history: LoadHistory24h,
    pub network: NetworkRuntime,
    /// Monotonic timestamp (ms) of last valid RX-12K Modbus poll (`None` = never received).
    pub inverter_ts_ms: Option<u64>,
    /// Monotonic timestamp (ms) of last valid pack-bus Modbus poll (`None` = never received).
    pub packs_ts_ms: Option<u64>,
    /// True only when RS485 #1 link is actively communicating without errors.
    pub modbus_link_live: bool,
    /// Current CPU utilization 0..=100% (FreeRTOS run-time stats on ESP32-P4).
    pub cpu_pct: u8,
    /// Current wall-clock hour (0..23) and minute (0..59), 24-hour clock.
    pub clock_hour: u8,
    pub clock_min: u8,
    /// Whether wall-clock has been set / synced.
    pub clock_valid: bool,
}

impl MonitorState {
    /// Returns true if inverter readings are missing or older than `STALE_AFTER_MS` (PLAN.md §4).
    pub fn inverter_is_stale(&self, now_ms: u64) -> bool {
        match self.inverter_ts_ms {
            None => true,
            Some(ts) => now_ms.saturating_sub(ts) > STALE_AFTER_MS,
        }
    }

    /// Returns true if battery pack readings are missing or older than `STALE_AFTER_MS`.
    pub fn packs_is_stale(&self, now_ms: u64) -> bool {
        match self.packs_ts_ms {
            None => true,
            Some(ts) => now_ms.saturating_sub(ts) > STALE_AFTER_MS,
        }
    }

    /// Sample dataset matching `reference/gui-preview.html` for Phase 1 desktop simulator
    /// and Phase 2 initial display bring-up (explicitly marked sample data — NOT real hardware).
    pub fn preview_sample(now_ms: u64) -> Self {
        // 24 anchor points matching gui-preview.html:705, interpolated across 288 5-min samples
        // (y in preview SVG was 0..32 inverted from 8 kW ceiling: watts = (32 - y) / 32 * 8000).
        const ANCHORS_W: [u16; 24] = [
            1250, 1075, 1000, 1000, 1075, 1400, 2475, 3950, 3625, 3050, 2900, 3225, 3475, 3125,
            2975, 3300, 3875, 5100, 7000, 7900, 6100, 4775, 3725, 3240,
        ];
        let mut load_history = LoadHistory24h::new_empty();
        for i in 0..LOAD_HISTORY_LEN {
            let pos = (i as f32 / (LOAD_HISTORY_LEN - 1) as f32) * (ANCHORS_W.len() - 1) as f32;
            let idx = (pos as usize).min(ANCHORS_W.len() - 2);
            let frac = pos - idx as f32;
            let w0 = ANCHORS_W[idx] as f32;
            let w1 = ANCHORS_W[idx + 1] as f32;
            load_history.push((w0 + (w1 - w0) * frac) as u16);
        }

        const PACK_SOCS: [u8; NUM_PACKS] = [79, 78, 78, 77, 79, 78, 76, 78, 79, 77];
        let mut packs = [PackReading::ZERO; NUM_PACKS];
        for (i, pack) in packs.iter_mut().enumerate() {
            *pack = PackReading {
                soc_pct: PACK_SOCS[i],
                health: 0,
                voltage_dv: 526 + (i as i16 % 5) * 2, // 52.6..53.4 V (P3 & P8 at 53.0 V nominal)
                temp_c: 21 + (i as i8 % 4),
                _pad: 0,
                cycles: 212 + (i as u16) * 3,
            };
        }

        Self {
            inverter: InverterReading {
                mode: InverterMode::OffGrid,
                grid_present: false,
                ac_out_dv: 1204,
                ac_freq_dhz: 600,
                temp_c: 41,
                load_w: 3240,
                pv_today_dkwh: 318,
                pv_peak_dkw: 76,
                array_size_dkwp: 84,
                load_today_dkwh: 186,
                load_peak_dkw: 79,
                load_peak_minute: 19 * 60 + 40, // 19:40 (24h clock)
                load_avg_ckw: 78,
                batt_power_w: 3180,
                batt_current_a: 59,
                batt_voltage_dv: 531,
                bank_soc_pct: 78,
                strings: [
                    PvString { power_w: 1720, voltage_v: 342, current_da: 50, mppt_id: 1, _pad: 0 },
                    PvString { power_w: 1680, voltage_v: 338, current_da: 50, mppt_id: 1, _pad: 0 },
                    PvString { power_w: 1550, voltage_v: 345, current_da: 45, mppt_id: 2, _pad: 0 },
                    PvString { power_w: 1470, voltage_v: 336, current_da: 44, mppt_id: 2, _pad: 0 },
                ],
            },
            packs,
            generator: GeneratorTelemetry {
                running: false,
                output_w: 0,
                voltage_v: 0,
                last_run_days_ago: 6,
                last_run_minutes: 84,
                total_runtime_hours: 142,
                total_starts: 38,
            },
            load_history,
            network: NetworkRuntime {
                link_up: true,
                speed_mbps: 100,
                dhcp_active: true,
                active_ip: [192, 168, 1, 142],
            },
            inverter_ts_ms: Some(now_ms),
            packs_ts_ms: Some(now_ms),
            modbus_link_live: false, // Unverified until Phase 3 live Modbus scan
            cpu_pct: 24,
            clock_hour: 14,
            clock_min: 35,
            clock_valid: true,
        }
    }

    /// Empty boot state before the first Modbus poll succeeds (all readings stale -> `"—"`).
    pub fn boot_unpolled() -> Self {
        let mut s = Self::preview_sample(0);
        s.inverter_ts_ms = None;
        s.packs_ts_ms = None;
        s.modbus_link_live = false;
        s.load_history = LoadHistory24h::new_empty();
        s.clock_valid = false;
        s
    }
}

/// Static shape of generator last-run mini output graph (normalized 0..1 across 24 points).
pub const GEN_LAST_RUN_SHAPE: [f32; 24] = [
    0.06, 0.06, 0.06, 0.06, 0.07, 0.12, 0.25, 0.58, 0.72, 0.80, 0.81, 0.80, 0.79, 0.78, 0.76,
    0.72, 0.52, 0.22, 0.08, 0.06, 0.06, 0.06, 0.06, 0.06,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn memory_footprint_stays_ultra_tight() {
        // PLAN.md §5: keep telemetry structures compact so internal SRAM stays well under 512 KB.
        assert!(
            size_of::<LoadHistory24h>() <= 584,
            "LoadHistory24h grew to {} bytes",
            size_of::<LoadHistory24h>()
        );
        assert!(
            size_of::<MonitorState>() <= 1024,
            "MonitorState grew to {} bytes — keep it under 1 KB!",
            size_of::<MonitorState>()
        );
    }

    #[test]
    fn staleness_watchdog_detects_missing_and_expired_readings() {
        let unpolled = MonitorState::boot_unpolled();
        assert!(unpolled.inverter_is_stale(0));
        assert!(unpolled.packs_is_stale(0));

        let live = MonitorState::preview_sample(10_000);
        assert!(!live.inverter_is_stale(10_000));
        assert!(!live.inverter_is_stale(15_000));
        assert!(live.inverter_is_stale(15_001));
        assert!(live.packs_is_stale(15_001));
    }

    #[test]
    fn load_history_ring_buffer_wraps_chronologically() {
        let mut h = LoadHistory24h::new_empty();
        for i in 0..300u16 {
            h.push(i * 10);
        }
        assert_eq!(h.count as usize, LOAD_HISTORY_LEN);
        assert_eq!(h.get_chronological(0), 120); // sample #12
        assert_eq!(h.get_chronological(LOAD_HISTORY_LEN - 1), 2990); // sample #299
    }

    #[test]
    fn pack_voltage_deviation_classifies_under_nominal_over() {
        let mut p = PackReading::ZERO;
        p.voltage_dv = 526;
        assert_eq!(p.voltage_deviation().1, 1); // under -> yellow
        p.voltage_dv = 530;
        assert_eq!(p.voltage_deviation().1, 0); // nominal -> green
        p.voltage_dv = 534;
        assert_eq!(p.voltage_deviation().1, 2); // over -> red
    }
}
