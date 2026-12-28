use anyhow::Result;
use clap::Parser;
use opensolar_hal::{serve_modbus_tcp, RegisterBank};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

#[derive(Parser, Debug)]
#[command(
    name = "opensolar-sim",
    about = "Virtual Modbus TCP hardware simulators for RUiXU RX-12K / SUNON 12 (demo-selectable, same port), EG4 12000XP, and 16S LiFePO4 BMS"
)]
struct Args {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 15020)]
    rx12k_port: u16,
    #[arg(long, default_value_t = 15021)]
    eg4_port: u16,
    #[arg(long, default_value_t = 15022)]
    bms_port: u16,
}

// Register maps below mirror the canonical YAML profiles in
// edge/profiles/ (Phase 3.3 refresh): every address/scale written here
// is a `field` in the matching profile, so the daemon's YAML driver
// decodes the sim exactly as it would the (unverified) real map.
//   RX-12K:  edge/profiles/inverters/ruixu_rx12k_saj_h2.yaml
//   Sunon12: edge/profiles/inverters/sunon12_sumry_ges48120.yaml
//   EG4:     edge/profiles/inverters/eg4_12000xp_luxpower.yaml
//   BMS:     edge/profiles/batteries/ruixu_lithi2_16.yaml

fn seed_rx_settings(b: &mut RegisterBank) {
    // SAJ H2 settings block (0x3600). The old work_mode / grid-charge /
    // TOU-hour / gen-SOC / smart-load settings do not exist in this
    // block; 13850/13851 are charge-schedule registers, not generator
    // SOC thresholds — never seed them as such.
    let h = &mut b.holding;
    h.insert(13895, 0); // work_mode = Self-Use (0x3647)
    h.insert(13878, 0); // passive_charge_enable = Standby (0x3636)
    h.insert(13892, 80); // battery_on_grid_discharge_depth = 80% (0x3644)
    h.insert(13893, 80); // battery_off_grid_discharge_depth = 80% (0x3645)
    h.insert(13894, 100); // battery_max_charge_soc = 100% (0x3646)
    h.insert(13901, 1000); // battery_charge_power_limit = 100% (0x364D)
    h.insert(13902, 1000); // battery_discharge_power_limit = 100% (0x364E)
    h.insert(13903, 1000); // grid_charge_power_limit = 100% (0x364F)
    h.insert(13904, 1000); // grid_discharge_power_limit = 100% (0x3650)
    h.insert(13914, 1000); // anti_reflux_power_limit = 100% of rated (0x365A)
    h.insert(13919, 0); // tou_outside_mode = Standby (0x365F)
    h.insert(13920, 0); // time_sharing_discharge_allow = Not allow (0x3660)
}

fn seed_eg4_settings(b: &mut RegisterBank) {
    // Rebuilt map (official EG4 18KPV protocol): charge/discharge rates
    // are PERCENT, not amps; the old work_mode / ac_charge_enable /
    // smart_load / TOU-hour / gen-SOC settings do not exist in the
    // protocol and are gone.
    let h = &mut b.holding;
    h.insert(20, 4); // pv_input_model = Two separate PV
    h.insert(60, 100); // active_power_percent = 100%
    h.insert(64, 100); // system_charge_rate_pct = 100%
    h.insert(65, 100); // system_discharge_rate_pct = 100%
    h.insert(66, 100); // ac_charge_rate_pct = 100%
    h.insert(67, 85); // ac_charge_soc_limit = 85%
    h.insert(105, 10); // discharge_cutoff_soc (EOD) = 10%
    h.insert(194, 440); // gen_charge_start_voltage = 44.0 V
    h.insert(195, 540); // gen_charge_end_voltage = 54.0 V
    h.insert(196, 15); // gen_charge_start_soc = 15%
    h.insert(197, 80); // gen_charge_end_soc = 80%
    h.insert(198, 60); // max_gen_charge_current = 60 A
}

/// RX-12K dispatch inputs read back from the writable settings block,
/// so daemon writes to the sim affect live behaviour.
/// work_mode (13895): 0 Self-Use, 1 Time (TOU), 2 Backup, 3 Passive.
/// passive_charge_enable (13878): 0 Standby, 1 Discharge, 2 Charge
/// (only effective in Passive mode). anti_reflux_power_limit (13914)
/// is raw 0.1% of the 11.4 kW rating, returned here in watts.
fn rx_dispatch(holding: &BTreeMap<u16, u16>) -> (u16, u16, f64) {
    let work_mode = holding.get(&13895).copied().unwrap_or(0);
    let passive_charge = holding.get(&13878).copied().unwrap_or(0);
    let anti_reflux_raw = holding.get(&13914).copied().unwrap_or(1000) as f64;
    (
        work_mode,
        passive_charge,
        anti_reflux_raw / 1000.0 * 11_400.0,
    )
}

struct RxSample {
    dev_mode: u16,
    pv: [(f64, f64); 4], // (volts, watts) per MPPT
    pv_total: f64,
    grid_l1: f64,
    grid_l2: f64,
    load_l1: f64,
    load_l2: f64,
    batt_v: f64,
    batt_a: f64,
    batt_w: f64,
    soc_pct: f64,
}

fn write_rx_telemetry(b: &mut RegisterBank, s: &RxSample) {
    let h = &mut b.holding;
    h.insert(16388, s.dev_mode); // device_mode: 2 Running, 3 Off-grid, 4 On-grid
    h.insert(16400, 412); // inverter_temp 41.2 C @ 0.1
    h.insert(16401, 387); // environment_temp 38.7 C @ 0.1
                          // Grid R/S = L1/L2 (16433/16440 V @0.1, I @0.01, f @0.01, P W)
    h.insert(16433, 1214);
    h.insert(16434, ((s.grid_l1 / 121.4) * 100.0).round() as i16 as u16);
    h.insert(16435, 6001); // 60.01 Hz
    h.insert(16437, s.grid_l1.round() as i16 as u16);
    h.insert(16440, 1211);
    h.insert(16441, ((s.grid_l2 / 121.1) * 100.0).round() as i16 as u16);
    h.insert(16442, 6001);
    h.insert(16444, s.grid_l2.round() as i16 as u16);
    // Inverter output R/S (16454/16459) and off-grid load R/S
    // (16469/16475): same legs in the sim.
    for (v, i, f, p, load_w, volts) in [
        (16454u16, 16455u16, 16456u16, 16457u16, s.load_l1, 1212u16),
        (16459, 16460, 16461, 16462, s.load_l2, 1209),
    ] {
        h.insert(v, volts);
        h.insert(
            i,
            ((load_w / (volts as f64 / 10.0)) * 100.0).round() as i16 as u16,
        );
        h.insert(f, 6000);
        h.insert(p, load_w.round() as i16 as u16);
    }
    h.insert(16469, 1212); // load_voltage_l1
    h.insert(16470, ((s.load_l1 / 121.2) * 100.0).round() as u16);
    h.insert(16471, 6000); // load_frequency
    h.insert(16473, s.load_l1.round() as u16); // load_power_l1
    h.insert(16475, 1209); // load_voltage_l2
    h.insert(16476, ((s.load_l2 / 120.9) * 100.0).round() as u16);
    h.insert(16477, 6000);
    h.insert(16479, s.load_l2.round() as u16); // load_power_l2
    h.insert(16487, 4025); // dc_bus_voltage 402.5 V @ 0.1
                           // Battery (16489 V @0.1, 16490 A @0.01, 16493 W, 16494 temp @0.1,
                           // 16495 SOC % scale 1)
    h.insert(16489, (s.batt_v * 10.0).round() as u16);
    h.insert(16490, (s.batt_a * 100.0).round() as i16 as u16);
    h.insert(16493, s.batt_w.round() as i16 as u16);
    h.insert(16494, 264); // battery_temp 26.4 C
    h.insert(16495, s.soc_pct.round() as u16);
    // PV strings 1-4: 16497 stride 3 (V @0.1, I scale 1, P W)
    for (idx, (v, p)) in s.pv.iter().enumerate() {
        let base = 16497 + (idx as u16) * 3;
        h.insert(base, (v * 10.0).round() as u16);
        h.insert(base + 1, (p / v).round() as u16);
        h.insert(base + 2, p.round() as u16);
    }
    // Totals (16544 load, 16549 PV, 16550 battery, 16551 grid,
    // 16555 backup load)
    let load_total = s.load_l1 + s.load_l2;
    h.insert(16544, load_total.round() as i16 as u16);
    h.insert(16549, s.pv_total.round() as i16 as u16);
    h.insert(16550, s.batt_w.round() as i16 as u16);
    h.insert(16551, (s.grid_l1 + s.grid_l2).round() as i16 as u16);
    h.insert(16555, load_total.round() as u16);
    // Inverter's own view of the packs (0xA000 block)
    h.insert(40960, 10); // battery_pack_count
    h.insert(40971, 10); // battery_packs_online
}

fn write_sunon_telemetry(b: &mut RegisterBank, s: &RxSample) {
    // SUNON 12 (Sumry GES48120) demo values in the same bank: when the
    // daemon's sim rig picks the SUNON 12 profile for port 15020, these
    // are the registers it polls. Two PV strings sum to the PV total;
    // battery power/current are POSITIVE while charging (Sumry
    // convention). No per-leg/gen/counter registers exist in the Sumry
    // map, so none are seeded — those slots stay dashes.
    let load_total = s.load_l1 + s.load_l2;
    let pv1 = s.pv_total * 0.55;
    let pv2 = s.pv_total * 0.45;
    let h = &mut b.holding;
    h.insert(100, 0); // fault bitmask low/high: none
    h.insert(101, 0);
    h.insert(108, 0); // warning bitmask: none
    h.insert(109, 0);
    h.insert(201, 3); // operation mode: off-grid
    h.insert(203, 0); // grid frequency: off-grid
    h.insert(231, 41); // inverter temperature, C
    h.insert(233, 0); // AC charge current: none
    h.insert(234, ((s.batt_w.max(0.0) / s.batt_v) * 10.0).round() as u16); // PV charge current
    h.insert(254, load_total.round() as u16); // load power, W
    h.insert(255, (load_total * 1.02).round() as u16); // load apparent, VA
    h.insert(256, (load_total / 120.0).round() as u16); // load rate, %
    h.insert(277, (s.batt_v * 10.0).round() as u16); // battery voltage
    h.insert(278, (s.batt_a * 10.0).round() as i16 as u16); // + charging
    h.insert(279, s.batt_w.round() as i16 as u16); // + charging
    h.insert(280, s.soc_pct.round() as u16); // battery SOC, %
    h.insert(281, 39); // DCDC temperature, C
    h.insert(302, s.pv_total.round() as u16); // PV total power, W
    h.insert(303, s.batt_w.max(0.0).round() as u16); // PV charge power, W
    h.insert(338, 0); // grid voltage: off-grid
    h.insert(340, 0); // grid power
    h.insert(351, 3650); // PV1 voltage 365.0 V
    h.insert(352, ((pv1 / 365.0) * 10.0).round() as u16);
    h.insert(353, pv1.round() as u16); // PV1 power
    h.insert(389, 3440); // PV2 voltage 344.0 V
    h.insert(390, ((pv2 / 344.0) * 10.0).round() as u16);
    h.insert(391, pv2.round() as u16); // PV2 power
    h.insert(601, 1); // output priority setting (read-only)
    h.insert(605, ((load_total / 240.1) * 10.0).round() as u16); // output current
    h.insert(606, 2401); // output voltage 240.1 V
    h.insert(607, 6000); // output frequency 60.00 Hz
    h.insert(630, 0); // battery type setting (read-only)
    h.insert(632, 0); // charge priority setting (read-only)
    h.insert(647, 20); // SOC limit setting (read-only)
    h.insert(648, 30); // SOC limit setting (read-only)
    h.insert(650, 85); // SOC limit setting (read-only)
    h.insert(691, 12000); // rated power, W
    h.insert(693, 1); // turn-on / remote switch setting
    h.insert(694, 1); // turn-on / remote switch setting
    h.insert(707, 1); // N-G bond setting (read-only)
}

struct EgSample {
    dev_mode: u16,
    pv1: f64,
    pv2: f64,
    load_l1: f64,
    load_l2: f64,
    batt_v: f64,
    batt_a: f64,
    batt_w: f64,
    grid_w: f64,
    ac_charging: bool,
    soc_pct: f64,
}

fn write_eg4_telemetry(b: &mut RegisterBank, s: &EgSample) {
    // EG4 12000XP input registers (rebuilt map, official EG4 18KPV
    // protocol Tables 7-9). Battery SOC/SOH share addr 5 as a packed
    // byte pair; battery/grid power are split charge/discharge and
    // import/export registers; load legs come from the EPS L1N/L2N
    // block (127-130).
    let load_total = s.load_l1 + s.load_l2;
    let i = &mut b.input;
    i.insert(0, s.dev_mode);
    i.insert(1, 3924); // pv_voltage_1 392.4 V @ 0.1
    i.insert(2, 3818); // pv_voltage_2 381.8 V @ 0.1
    i.insert(4, (s.batt_v * 10.0).round() as u16); // battery voltage
    i.insert(5, (100u16 << 8) | (s.soc_pct.round() as u16)); // SOC low + SOH high
    i.insert(6, 0); // internal fault: none
    i.insert(7, s.pv1.round() as u16);
    i.insert(8, s.pv2.round() as u16);
    i.insert(10, s.batt_w.max(0.0).round() as u16); // charge power
    i.insert(11, (-s.batt_w).max(0.0).round() as u16); // discharge power
    i.insert(12, 1213); // grid_voltage_l1
    i.insert(13, 1210); // grid_voltage_l2
    i.insert(15, 6000); // grid frequency 60.00 Hz
    i.insert(16, s.grid_w.round() as u16); // inverter grid-port power
    i.insert(17, if s.ac_charging { 1800 } else { 0 }); // AC charge power
    i.insert(18, ((load_total / 240.0) * 100.0).round() as u16); // inverter current @0.01
    i.insert(23, 6000); // load frequency
    i.insert(24, load_total.round() as u16); // load power
    i.insert(25, load_total.round() as u16); // load apparent power
    i.insert(26, 0); // grid export: sim never exports
    i.insert(27, s.grid_w.round() as u16); // grid import
    i.insert(38, 4025); // bus_voltage_1 402.5 V
    i.insert(39, 4010); // bus_voltage_2 401.0 V
    i.insert(60, 0); // fault_code u32_le low
    i.insert(61, 0); // fault_code high
    i.insert(62, 0); // warning_code u32_le low
    i.insert(63, 0); // warning_code high
    i.insert(64, 43); // inverter temp, scale 1.0
    i.insert(65, 39); // radiator temp 1
    i.insert(66, 38); // radiator temp 2
    i.insert(67, 26); // battery temp
    i.insert(81, 10000); // bms max charge current, 100.00 A @ 0.01
    i.insert(82, 10000); // bms max discharge current
    i.insert(83, 560); // bms charge voltage ref 56.0 V
    i.insert(84, 460); // bms discharge cutoff 46.0 V
    i.insert(96, 2); // battery pack count
    i.insert(97, 628); // battery capacity 628 Ah (2 x 314 Ah)
    i.insert(98, (s.batt_a * 100.0).round() as i16 as u16); // battery current @0.01
    i.insert(101, 3210); // max cell 3.210 V @ 0.001
    i.insert(102, 3190); // min cell 3.190 V @ 0.001
    i.insert(103, 261); // max cell temp 26.1 C @ 0.1
    i.insert(104, 254); // min cell temp 25.4 C @ 0.1
    i.insert(106, 47); // battery cycle count
    i.insert(107, (s.batt_v * 10.0).round() as u16); // battery voltage sample
    i.insert(108, 320); // inverter BT temp 32.0 C @ 0.1
    i.insert(120, 2013); // half bus voltage 201.3 V
    i.insert(121, 0); // gen voltage (idle)
    i.insert(122, 0); // gen frequency
    i.insert(123, 0); // gen power
    i.insert(127, 1204); // load voltage L1
    i.insert(128, 1202); // load voltage L2
    i.insert(129, s.load_l1.round() as u16); // EPS power L1N
    i.insert(130, s.load_l2.round() as u16); // EPS power L2N
    i.insert(131, s.load_l1.round() as u16); // EPS apparent L1N
    i.insert(132, s.load_l2.round() as u16); // EPS apparent L2N
}

fn write_bms_telemetry(b: &mut RegisterBank, batt_v: f64, pack_a: f64, soc_pct: f64, phase: f64) {
    // RUiXU Lithi2-16 holding map (ruixu_lithi2_16.yaml): current 0
    // @0.01, voltage 1 @0.01, SOC 2 / SOH 3 scale 1, remaining/full/
    // design Ah 4/5/6 @0.01, cycles 7, flags 9-12, cells 15-30
    // @0.001, temps 31-36 @0.1.
    let full_ah = 314.0;
    let rem_ah = full_ah * (soc_pct / 100.0);
    let h = &mut b.holding;
    h.insert(0, (pack_a * 100.0).round() as i16 as u16);
    h.insert(1, (batt_v * 100.0).round() as u16);
    h.insert(2, soc_pct.round() as u16);
    h.insert(3, 100); // SOH 100%
    h.insert(4, (rem_ah * 100.0).round() as u16);
    h.insert(5, (full_ah * 100.0) as u16);
    h.insert(6, (full_ah * 100.0) as u16); // design capacity
    h.insert(7, 47); // cycles
    h.insert(9, 0); // warning flag: none
    h.insert(10, 0); // protection flag: none
    h.insert(11, 0x03); // status: charge + discharge MOSFETs on
    h.insert(12, if soc_pct > 75.0 { 1 } else { 0 }); // balance status
    let avg_cell_mv = (batt_v * 1000.0) / 16.0;
    let offsets: [f64; 16] = [
        -4.0, 2.0, -1.0, 6.0, -3.0, 1.0, 4.0, -7.0, 0.0, 3.0, -2.0, 8.0, -5.0, 2.0, -1.0, 5.0,
    ];
    for (idx, off) in offsets.iter().enumerate() {
        let jitter = ((phase + idx as f64) * 1.7).sin() * 2.0;
        let mv = (avg_cell_mv + off + jitter).round() as u16;
        h.insert(15 + idx as u16, mv);
    }
    h.insert(31, 256); // temp_1 25.6 C
    h.insert(32, 261); // temp_2 26.1 C
    h.insert(33, 258); // temp_3 25.8 C
    h.insert(34, 264); // temp_4 26.4 C
    h.insert(35, 310); // mosfet_temp 31.0 C
    h.insert(36, 250); // environment_temp 25.0 C
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "opensolar_sim=info,opensolar_hal=info".into()),
        )
        .init();

    let args = Args::parse();

    let rx12k_bank = Arc::new(RwLock::new(RegisterBank::default()));
    let eg4_bank = Arc::new(RwLock::new(RegisterBank::default()));
    let bms_bank = Arc::new(RwLock::new(RegisterBank::default()));

    seed_rx_settings(&mut *rx12k_bank.write().await);
    seed_eg4_settings(&mut *eg4_bank.write().await);

    // Spawn live physics / telemetry updater (1 Hz)
    {
        let rx = Arc::clone(&rx12k_bank);
        let eg = Arc::clone(&eg4_bank);
        let bm = Arc::clone(&bms_bank);
        tokio::spawn(async move {
            let mut tick: u64 = 0;
            let mut soc_pct: f64 = 74.2;

            loop {
                let phase = (tick as f64) * 0.08;
                let cloud = 0.90 + 0.10 * (phase * 0.7).sin();

                // Read writable settings back so writes affect behaviour.
                let (rx_work_mode, rx_passive_charge, rx_export_limit) = {
                    let b = rx.read().await;
                    rx_dispatch(&b.holding)
                };
                // EG4 AC charging follows the rebuilt map: active while
                // the AC charge rate is non-zero and SOC is below the AC
                // charge stop-SOC (hold 66/67). device_mode uses the
                // Table 9 enum (40 PV + AC charge, 192 PV + battery
                // off-grid, 64 battery off-grid).
                let (eg_ac_chg, eg_ac_soc_limit) = {
                    let b = eg.read().await;
                    (
                        b.holding.get(&66).copied().unwrap_or(100) > 0,
                        b.holding.get(&67).copied().unwrap_or(85) as f64,
                    )
                };

                // --- RUiXU RX-12K (4 MPPTs, 120/240V split-phase) ---
                let rx_pv = [
                    (
                        368.0,
                        (1850.0 * cloud + 80.0 * (phase * 1.3).sin()).max(0.0),
                    ),
                    (
                        354.0,
                        (1720.0 * cloud + 60.0 * (phase * 1.1).cos()).max(0.0),
                    ),
                    (
                        312.0,
                        (1340.0 * cloud + 45.0 * (phase * 0.9).sin()).max(0.0),
                    ),
                    (286.0, (980.0 * cloud + 35.0 * (phase * 1.5).cos()).max(0.0)),
                ];
                let rx_pv_total: f64 = rx_pv.iter().map(|(_, p)| p).sum();
                let rx_load_l1 = 1480.0 + 240.0 * (phase * 0.5).sin();
                let rx_load_l2 = 1320.0 + 190.0 * (phase * 0.6 + 1.0).cos();
                let rx_load_total = rx_load_l1 + rx_load_l2;
                // No smart-load register exists in the SAJ map, so the
                // sim models no phantom smart load.
                let rx_surplus = rx_pv_total - rx_load_total;
                let rx_charging =
                    rx_work_mode == 1 || (rx_work_mode == 3 && rx_passive_charge == 2);
                let (rx_batt_w, rx_grid_w, rx_dev_mode) = if rx_charging {
                    // TOU / passive charge: grid tops up the battery.
                    let batt = (rx_surplus + 2200.0).clamp(-4500.0, 5000.0);
                    let grid = (rx_load_total + batt - rx_pv_total).max(-rx_export_limit);
                    (batt, grid, 4u16) // On-grid
                } else if rx_work_mode == 2 {
                    // Backup: off-grid, battery carries the surplus.
                    let batt = rx_surplus.clamp(-4500.0, 4500.0);
                    (batt, 0.0, 3u16) // Off-grid
                } else {
                    // Self-Use.
                    let batt = (rx_surplus * 0.72).clamp(-4500.0, 4500.0);
                    let grid = (-(rx_surplus - batt)).max(-rx_export_limit);
                    (batt, grid, 2u16) // Running
                };

                // --- EG4 12000XP (2 MPPTs, 120/240V off-grid) ---
                let eg_pv1 = (2420.0 * cloud + 110.0 * (phase * 0.8).sin()).max(0.0);
                let eg_pv2 = (2180.0 * cloud + 90.0 * (phase * 1.2).cos()).max(0.0);
                let eg_pv_total = eg_pv1 + eg_pv2;
                let eg_load_l1 = 1120.0 + 180.0 * (phase * 0.4).cos();
                let eg_load_l2 = 960.0 + 150.0 * (phase * 0.7).sin();
                let eg_load_total = eg_load_l1 + eg_load_l2;
                let eg_ac_charging = eg_ac_chg && soc_pct < eg_ac_soc_limit;
                let (eg_batt_w, eg_grid_w, eg_dev_mode): (f64, f64, u16) = if eg_ac_charging {
                    let batt = (eg_pv_total + 1800.0 - eg_load_total).clamp(-5000.0, 5200.0);
                    (batt, 1800.0, 40u16) // PV + AC Charge mode
                } else if eg_pv_total > 0.0 {
                    let batt = (eg_pv_total - eg_load_total).clamp(-5000.0, 5000.0);
                    (batt, 0.0, 192u16) // PV + Battery off-grid mode
                } else {
                    let batt = (-eg_load_total).clamp(-5000.0, 5000.0);
                    (batt, 0.0, 64u16) // Battery off-grid mode
                };

                // Integrate simulated SOC slowly
                let total_batt_w = rx_batt_w + eg_batt_w;
                soc_pct = (soc_pct + (total_batt_w / 32_140.0) * (1.0 / 36.0)).clamp(15.0, 99.5);
                let batt_v = 51.2 + (soc_pct - 50.0) * 0.045 + (total_batt_w / 5000.0) * 0.35;

                let rx_sample = RxSample {
                    dev_mode: rx_dev_mode,
                    pv: rx_pv,
                    pv_total: rx_pv_total,
                    grid_l1: rx_grid_w * 0.52,
                    grid_l2: rx_grid_w * 0.48,
                    load_l1: rx_load_l1,
                    load_l2: rx_load_l2,
                    batt_v,
                    batt_a: rx_batt_w / batt_v,
                    batt_w: rx_batt_w,
                    soc_pct,
                };
                {
                    let mut b = rx.write().await;
                    write_rx_telemetry(&mut b, &rx_sample);
                    write_sunon_telemetry(&mut b, &rx_sample);
                }
                {
                    let mut b = eg.write().await;
                    write_eg4_telemetry(
                        &mut b,
                        &EgSample {
                            dev_mode: eg_dev_mode,
                            pv1: eg_pv1,
                            pv2: eg_pv2,
                            load_l1: eg_load_l1,
                            load_l2: eg_load_l2,
                            batt_v,
                            batt_a: eg_batt_w / batt_v,
                            batt_w: eg_batt_w,
                            grid_w: eg_grid_w,
                            ac_charging: eg_ac_charging,
                            soc_pct,
                        },
                    );
                }
                {
                    let mut b = bm.write().await;
                    // 1 of 2 parallel 16 kWh packs.
                    write_bms_telemetry(
                        &mut b,
                        batt_v,
                        (total_batt_w / batt_v) * 0.5,
                        soc_pct,
                        phase,
                    );
                }

                tick = tick.wrapping_add(1);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    let addr_rx = format!("{}:{}", args.host, args.rx12k_port);
    let addr_eg = format!("{}:{}", args.host, args.eg4_port);
    let addr_bm = format!("{}:{}", args.host, args.bms_port);

    tracing::info!("Starting OpenSolarPi Virtual Hardware Simulators:");
    tracing::info!("  • RUiXU RX-12K (SAJ H2 Modbus TCP)   -> {addr_rx}");
    tracing::info!("  • EG4 12000XP (Luxpower Modbus TCP)  -> {addr_eg}");
    tracing::info!("  • RUiXU Lithi2-16 16S BMS (Modbus)   -> {addr_bm}");

    tokio::try_join!(
        serve_modbus_tcp(&addr_rx, rx12k_bank),
        serve_modbus_tcp(&addr_eg, eg4_bank),
        serve_modbus_tcp(&addr_bm, bms_bank),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn rx_sample() -> RxSample {
        RxSample {
            dev_mode: 2,
            pv: [
                (368.0, 1840.0),
                (354.0, 1770.0),
                (312.0, 1248.0),
                (286.0, 858.0),
            ],
            pv_total: 5716.0,
            grid_l1: -520.0,
            grid_l2: -480.0,
            load_l1: 1500.0,
            load_l2: 1300.0,
            batt_v: 52.0,
            batt_a: 25.0,
            batt_w: 1300.0,
            soc_pct: 74.0,
        }
    }

    #[test]
    fn args_default_to_loopback_demo_ports() {
        let a = Args::try_parse_from(["opensolar-sim"]).unwrap();
        assert_eq!(a.host, "127.0.0.1");
        assert_eq!(
            (a.rx12k_port, a.eg4_port, a.bms_port),
            (15020, 15021, 15022)
        );
    }

    #[test]
    fn rx_settings_seed_and_dispatch_readback() {
        let mut b = RegisterBank::default();
        seed_rx_settings(&mut b);
        assert_eq!(b.holding[&13895], 0); // work_mode Self-Use
        assert_eq!(b.holding[&13878], 0); // passive charge Standby
        let (mode, passive, export_w) = rx_dispatch(&b.holding);
        assert_eq!((mode, passive), (0, 0));
        assert_eq!(export_w, 11_400.0); // anti-reflux 100% of rated
                                        // A daemon write to anti-reflux (50% = raw 500) halves export.
        b.holding.insert(13914, 500);
        b.holding.insert(13895, 3);
        b.holding.insert(13878, 2);
        let (mode, passive, export_w) = rx_dispatch(&b.holding);
        assert_eq!((mode, passive), (3, 2));
        assert_eq!(export_w, 5_700.0);
        // Empty bank defaults to Self-Use with full export allowance.
        assert_eq!(rx_dispatch(&BTreeMap::new()), (0, 0, 11_400.0));
    }

    #[test]
    fn rx_telemetry_matches_saj_profile_addresses_and_scales() {
        let mut b = RegisterBank::default();
        write_rx_telemetry(&mut b, &rx_sample());
        let h = &b.holding;
        assert_eq!(h[&16388], 2); // device_mode Running
        assert_eq!(h[&16433], 1214); // grid_voltage_l1 121.4 V
        assert_eq!(h[&16437] as i16, -520); // grid_power_l1 (export)
        assert_eq!(h[&16444] as i16, -480); // grid_power_l2
        assert_eq!(h[&16473], 1500); // load_power_l1
        assert_eq!(h[&16479], 1300); // load_power_l2
        assert_eq!(h[&16489], 520); // battery_voltage 52.0 V
        assert_eq!(h[&16490] as i16, 2500); // battery_current 25.00 A @0.01
        assert_eq!(h[&16493] as i16, 1300); // battery_power
        assert_eq!(h[&16495], 74); // battery_soc scale 1
        assert_eq!(h[&16497], 3680); // pv_voltage_1
        assert_eq!(h[&16499], 1840); // pv_power_1
        assert_eq!(h[&16508], 858); // pv_power_4
        assert_eq!(h[&16544] as i16, 2800); // load_power total
        assert_eq!(h[&16549] as i16, 5716); // pv_power_total
        assert_eq!(h[&16551] as i16, -1000); // grid_power total
        assert_eq!(h[&40960], 10); // battery_pack_count
    }

    #[test]
    fn sunon_telemetry_matches_sumry_profile() {
        let mut b = RegisterBank::default();
        write_sunon_telemetry(&mut b, &rx_sample());
        let h = &b.holding;
        assert_eq!(h[&201], 3); // device_mode off-grid
        assert_eq!(h[&254], 2800); // load_power
        assert_eq!(h[&277], 520); // battery_voltage 52.0 V
        assert_eq!(h[&278] as i16, 250); // battery_current 25.0 A @0.1, +charging
        assert_eq!(h[&280], 74); // battery_soc
        assert_eq!(h[&302], 5716); // pv_power_total
        assert_eq!(h[&353] as i16 + h[&391] as i16, 5716); // PV1+PV2 = total
        assert_eq!(h[&691], 12000); // rated_power_w
    }

    #[test]
    fn eg4_telemetry_matches_luxpower_profile() {
        let mut b = RegisterBank::default();
        seed_eg4_settings(&mut b);
        assert_eq!(b.holding[&66], 100); // ac_charge_rate_pct
        assert_eq!(b.holding[&67], 85); // ac_charge_soc_limit
        write_eg4_telemetry(
            &mut b,
            &EgSample {
                dev_mode: 192,
                pv1: 2400.0,
                pv2: 2200.0,
                load_l1: 1100.0,
                load_l2: 950.0,
                batt_v: 52.0,
                batt_a: -10.0,
                batt_w: -520.0,
                grid_w: 0.0,
                ac_charging: false,
                soc_pct: 74.0,
            },
        );
        let i = &b.input;
        assert_eq!(i[&0], 192); // device_mode PV + battery off-grid
        assert_eq!(i[&4], 520); // battery_voltage
        assert_eq!(i[&5], (100 << 8) | 74); // SOC low byte, SOH high byte
        assert_eq!(i[&10], 0); // charge power (discharging)
        assert_eq!(i[&11], 520); // discharge power
        assert_eq!(i[&24], 2050); // load_power
        assert_eq!(i[&98] as i16, -1000); // battery_current -10.00 A @0.01
        assert_eq!(i[&129], 1100); // eps_power_l1n
        assert_eq!(i[&130], 950); // eps_power_l2n
    }

    #[test]
    fn bms_telemetry_matches_lithi2_profile() {
        let mut b = RegisterBank::default();
        write_bms_telemetry(&mut b, 52.0, 12.5, 74.0, 0.0);
        let h = &b.holding;
        assert_eq!(h[&0] as i16, 1250); // current 12.50 A @0.01
        assert_eq!(h[&1], 5200); // voltage 52.00 V @0.01
        assert_eq!(h[&2], 74); // soc scale 1
        assert_eq!(h[&3], 100); // soh
        assert_eq!(h[&5], 31400); // full_ah 314.00 @0.01
        assert_eq!(h[&7], 47); // cycles
                               // Cells 15-30 near 52.0/16 = 3.250 V each.
        for addr in 15..=30u16 {
            let mv = h[&addr];
            assert!((3200..=3300).contains(&mv), "cell {addr} = {mv} mV");
        }
        assert_eq!(h[&31], 256); // temp_1 25.6 C
        assert_eq!(h[&36], 250); // environment_temp
    }
}
