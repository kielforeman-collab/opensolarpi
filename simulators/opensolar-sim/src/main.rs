use anyhow::Result;
use clap::Parser;
use opensolar_hal::{serve_modbus_tcp, RegisterBank};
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

    // Seed realistic writable holding register defaults for RUiXU RX-12K
    // (SAJ H2 proxy map — the old work_mode / grid-charge / TOU-hour /
    // gen-SOC / smart-load settings do not exist in the SAJ settings
    // block and are gone; 13850/13851 are charge-schedule registers,
    // not generator SOC thresholds — never seed them as such).
    {
        let mut b = rx12k_bank.write().await;
        let h = &mut b.holding;
        h.insert(13895, 0); // work_mode = Self-Use (0x3647)
        h.insert(13878, 0); // passive_charge_enable = Disabled (0x3636)
        h.insert(13892, 80); // battery_on_grid_discharge_depth = 80% (0x3644)
        h.insert(13893, 80); // battery_off_grid_discharge_depth = 80% (0x3645)
        h.insert(13894, 100); // battery_max_charge_soc = 100% (0x3646)
        h.insert(13901, 1000); // battery_charge_power_limit = 100% (0x364D)
        h.insert(13902, 1000); // battery_discharge_power_limit = 100% (0x364E)
        h.insert(13903, 1000); // grid_charge_power_limit = 100% (0x364F)
        h.insert(13904, 1000); // grid_discharge_power_limit = 100% (0x3650)
        h.insert(13914, 0); // anti_reflux_power_limit = 0 (0x365A)
        h.insert(13919, 0); // tou_outside_mode = 0 (0x365F)
        h.insert(13920, 0); // time_sharing_discharge_allow = 0 (0x3660)
    }

    // Seed realistic Phase 2 writable holding register defaults for EG4 12000XP.
    // Addresses/meanings are from the rebuilt map (official EG4 18KPV protocol):
    // charge/discharge rates are PERCENT, not amps; the old work_mode /
    // ac_charge_enable / smart_load / TOU-hour / gen-SOC settings do not
    // exist in the protocol and are gone.
    {
        let mut b = eg4_bank.write().await;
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

                // Read current writable settings from holding registers so writes affect live behavior
                let (rx_work_mode, rx_grid_chg, rx_export_limit, rx_sl_on) = {
                    let b = rx.read().await;
                    (
                        b.holding.get(&13824).copied().unwrap_or(0),
                        b.holding.get(&13825).copied().unwrap_or(0),
                        b.holding.get(&13834).copied().unwrap_or(8000) as f64,
                        b.holding.get(&13856).copied().unwrap_or(75) as f64,
                    )
                };
                // EG4 AC charging follows the rebuilt map: active while the
                // AC charge rate is non-zero and SOC is below the AC charge
                // stop-SOC (hold 66/67). There is no work_mode, ac_charge_enable
                // or smart-load setting in the official protocol, so the sim
                // no longer models them; device_mode uses the Table 9 enum
                // (40 PV + AC charge, 192 PV + battery off-grid, 64 battery
                // off-grid).
                let (eg_ac_chg, eg_ac_soc_limit) = {
                    let b = eg.read().await;
                    (
                        b.holding.get(&66).copied().unwrap_or(100) > 0,
                        b.holding.get(&67).copied().unwrap_or(85) as f64,
                    )
                };

                // --- RUiXU RX-12K (4 MPPTs, 120/240V split-phase hybrid) ---
                let rx_pv1 = (1850.0 * cloud + 80.0 * (phase * 1.3).sin()).max(0.0);
                let rx_pv2 = (1720.0 * cloud + 60.0 * (phase * 1.1).cos()).max(0.0);
                let rx_pv3 = (1340.0 * cloud + 45.0 * (phase * 0.9).sin()).max(0.0);
                let rx_pv4 = (980.0 * cloud + 35.0 * (phase * 1.5).cos()).max(0.0);
                let rx_pv_total = rx_pv1 + rx_pv2 + rx_pv3 + rx_pv4;

                let rx_load_l1 = 1480.0 + 240.0 * (phase * 0.5).sin();
                let rx_load_l2 = 1320.0 + 190.0 * (phase * 0.6 + 1.0).cos();
                let rx_load_total = rx_load_l1 + rx_load_l2;
                let rx_smart_load = if soc_pct >= rx_sl_on { 420.0 } else { 0.0 };

                let rx_surplus = rx_pv_total - rx_load_total - rx_smart_load;
                let (rx_batt_w, rx_grid_w, rx_dev_mode) = if rx_grid_chg == 1 || rx_work_mode == 1 {
                    // Grid Charge / TOU active
                    let batt = (rx_surplus + 2200.0).clamp(-4500.0, 5000.0);
                    let grid =
                        (rx_load_total + rx_smart_load + batt - rx_pv_total).max(-rx_export_limit);
                    (batt, grid, 4u16)
                } else if rx_work_mode == 3 {
                    // Off-Grid Backup
                    let batt = rx_surplus.clamp(-4500.0, 4500.0);
                    (batt, 0.0, 3u16)
                } else {
                    let batt = (rx_surplus * 0.72).clamp(-4500.0, 4500.0);
                    let grid = (-(rx_surplus - batt)).max(-rx_export_limit);
                    (batt, grid, 2u16)
                };
                let rx_grid_l1 = rx_grid_w * 0.52;
                let rx_grid_l2 = rx_grid_w * 0.48;

                // --- EG4 12000XP (2 MPPTs, 120/240V off-grid split-phase) ---
                let eg_pv1 = (2420.0 * cloud + 110.0 * (phase * 0.8).sin()).max(0.0);
                let eg_pv2 = (2180.0 * cloud + 90.0 * (phase * 1.2).cos()).max(0.0);
                let eg_pv_total = eg_pv1 + eg_pv2;

                let eg_load_l1 = 1120.0 + 180.0 * (phase * 0.4).cos();
                let eg_load_l2 = 960.0 + 150.0 * (phase * 0.7).sin();
                let eg_load_total = eg_load_l1 + eg_load_l2;
                // No smart load in the rebuilt EG4 map (thresholds are not
                // in the official protocol); the sim models no smart load.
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
                let rx_batt_a = rx_batt_w / batt_v;
                let eg_batt_a = eg_batt_w / batt_v;

                // Update RUiXU RX-12K holding registers (0x4000 = 16384)
                {
                    let mut b = rx.write().await;
                    let h = &mut b.holding;
                    h.insert(16388, rx_dev_mode);
                    // MPPT 1..4
                    let mppts = [
                        (16390u16, 368.0f64, rx_pv1),
                        (16393, 354.0, rx_pv2),
                        (16396, 312.0, rx_pv3),
                        (16399, 286.0, rx_pv4),
                    ];
                    for (base, v, p) in mppts {
                        let a = p / v;
                        h.insert(base, (v * 10.0) as u16);
                        h.insert(base + 1, (a * 100.0) as u16);
                        h.insert(base + 2, p.round() as u16);
                    }
                    // Grid L1/L2
                    h.insert(16404, (121.4 * 10.0) as u16);
                    h.insert(16405, (121.1 * 10.0) as u16);
                    h.insert(16406, 6001); // 60.01 Hz
                    h.insert(16407, (rx_grid_l1.round() as i16) as u16);
                    h.insert(16408, (rx_grid_l2.round() as i16) as u16);
                    // Load L1/L2
                    h.insert(16412, (121.2 * 10.0) as u16);
                    h.insert(16413, (120.9 * 10.0) as u16);
                    h.insert(16414, 6000);
                    h.insert(16415, rx_load_l1.round() as u16);
                    h.insert(16416, rx_load_l2.round() as u16);
                    h.insert(16417, ((rx_load_total / 11400.0) * 1000.0) as u16);
                    // Closed-loop battery
                    h.insert(16420, (batt_v * 10.0) as u16);
                    h.insert(16421, ((rx_batt_a * 10.0).round() as i16) as u16);
                    h.insert(16422, (rx_batt_w.round() as i16) as u16);
                    h.insert(16423, (soc_pct * 10.0) as u16);
                    h.insert(16424, (26.4 * 10.0) as u16);
                    // Gen & Smart load
                    h.insert(16428, 0);
                    h.insert(16429, 0);
                    h.insert(16430, rx_smart_load.round() as u16);
                    // Temps & DC bus
                    h.insert(16434, (41.2 * 10.0) as u16);
                    h.insert(16435, (38.7 * 10.0) as u16);
                    h.insert(16436, (402.5 * 10.0) as u16);
                }

                // SUNON 12 (Sumry GES48120) demo values in the same
                // bank's holding registers (Dec 13 2026 demo inverter
                // selection; identity corrected Deye -> Sumry same
                // day): when the daemon's sim rig picks the SUNON 12
                // profile for port 15020, these are the registers it
                // polls. Two PV strings sum to the PV total register;
                // battery power/current are POSITIVE while charging
                // on the wire (Sumry convention, no inversion). No
                // per-leg/gen/counter registers exist in the Sumry
                // map, so none are seeded — those slots stay dashes.
                {
                    let mut b = rx.write().await;
                    let h = &mut b.holding;
                    let pv1 = rx_pv_total * 0.55;
                    let pv2 = rx_pv_total * 0.45;
                    h.insert(100, 0); // fault bitmask low/high: none
                    h.insert(101, 0);
                    h.insert(108, 0); // warning bitmask: none
                    h.insert(109, 0);
                    h.insert(201, 3); // operation mode: off-grid
                    h.insert(203, 0); // grid frequency: off-grid
                    h.insert(231, 41); // inverter temperature, C
                    h.insert(233, 0); // AC charge current: none
                    h.insert(234, ((rx_batt_w.max(0.0) / batt_v) * 10.0).round() as u16); // PV charge current
                    h.insert(254, rx_load_total.round() as u16); // load power, W
                    h.insert(255, (rx_load_total * 1.02).round() as u16); // load apparent, VA
                    h.insert(256, (rx_load_total / 120.0).round() as u16); // load rate, %
                    h.insert(277, (batt_v * 10.0).round() as u16); // battery voltage
                    h.insert(278, ((rx_batt_a * 10.0).round() as i16) as u16); // + charging
                    h.insert(279, (rx_batt_w.round() as i16) as u16); // + charging
                    h.insert(280, soc_pct.round() as u16); // battery SOC, %
                    h.insert(281, 39); // DCDC temperature, C
                    h.insert(302, rx_pv_total.round() as u16); // PV total power, W
                    h.insert(303, rx_batt_w.max(0.0).round() as u16); // PV charge power, W
                    h.insert(338, 0); // grid voltage: off-grid
                    h.insert(340, 0); // grid power
                    h.insert(351, 3650); // PV1 voltage 365.0 V
                    h.insert(352, ((pv1 / 365.0) * 10.0).round() as u16);
                    h.insert(353, pv1.round() as u16); // PV1 power
                    h.insert(389, 3440); // PV2 voltage 344.0 V
                    h.insert(390, ((pv2 / 344.0) * 10.0).round() as u16);
                    h.insert(391, pv2.round() as u16); // PV2 power
                    h.insert(601, 1); // output priority setting (read-only)
                    h.insert(605, ((rx_load_total / 240.1) * 10.0).round() as u16); // output current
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

                // Update EG4 12000XP input registers (rebuilt map, official
                // EG4 18KPV protocol Tables 7-9). Battery SOC/SOH share addr
                // 5 as a packed byte pair; battery/grid power are split
                // charge/discharge and import/export registers; load legs
                // come from the EPS L1N/L2N block (127-130).
                {
                    let mut b = eg.write().await;
                    let i = &mut b.input;
                    i.insert(0, eg_dev_mode);
                    let v1 = 392.4f64;
                    let v2 = 381.8f64;
                    i.insert(1, (v1 * 10.0) as u16);
                    i.insert(2, (v2 * 10.0) as u16);
                    // addr 4: battery voltage; addr 5: SOC (low) + SOH (high) packed.
                    i.insert(4, (batt_v * 10.0) as u16);
                    i.insert(5, (100u16 << 8) | (soc_pct.round() as u16));
                    i.insert(6, 0); // internal fault: none
                    i.insert(7, eg_pv1.round() as u16);
                    i.insert(8, eg_pv2.round() as u16);
                    // addr 10/11: charge / discharge power (unsigned, split).
                    i.insert(10, eg_batt_w.max(0.0).round() as u16);
                    i.insert(11, (-eg_batt_w).max(0.0).round() as u16);
                    // Grid legs + frequency; addr 16 grid-port power,
                    // addr 17 AC charge power, addr 26/27 export/import.
                    i.insert(12, (121.3 * 10.0) as u16);
                    i.insert(13, (121.0 * 10.0) as u16);
                    i.insert(15, 6000);
                    i.insert(16, eg_grid_w.round() as u16);
                    i.insert(17, if eg_ac_charging { 1800 } else { 0 });
                    // Load: frequency, total + apparent power, import/export.
                    i.insert(23, 6000);
                    i.insert(24, eg_load_total.round() as u16);
                    i.insert(25, eg_load_total.round() as u16);
                    i.insert(26, 0); // grid export: sim never exports
                    i.insert(27, eg_grid_w.round() as u16);
                    // DC bus + BMS limits/telemetry (scales per rebuilt map).
                    i.insert(38, (402.5 * 10.0) as u16);
                    i.insert(39, (401.0 * 10.0) as u16);
                    i.insert(64, 43); // inverter temp, scale 1.0
                    i.insert(65, 39); // radiator temp 1, scale 1.0
                    i.insert(66, 38); // radiator temp 2, scale 1.0
                    i.insert(67, 26); // battery temp, scale 1.0
                    i.insert(81, 10000); // bms max charge current, 100.00 A @ 0.01
                    i.insert(82, 10000); // bms max discharge current
                    i.insert(83, 560); // bms charge voltage ref 56.0 V
                    i.insert(84, 460); // bms discharge cutoff 46.0 V
                    i.insert(96, 2); // battery pack count
                    i.insert(97, 628); // battery capacity 628 Ah (2 x 314 Ah)
                    i.insert(98, ((eg_batt_a * 100.0).round() as i16) as u16);
                    i.insert(101, 3210); // max cell 3.210 V
                    i.insert(102, 3190); // min cell 3.190 V
                    i.insert(103, 261); // max cell temp 26.1 C
                    i.insert(104, 254); // min cell temp 25.4 C
                    i.insert(106, 47); // battery cycle count
                    i.insert(107, (batt_v * 10.0) as u16); // battery voltage sample
                    i.insert(108, 320); // inverter BT temp 32.0 C
                                        // Generator (idle) + EPS split-phase legs.
                    i.insert(120, (201.3 * 10.0) as u16); // half bus voltage
                    i.insert(121, 0); // gen voltage
                    i.insert(122, 0); // gen frequency
                    i.insert(123, 0); // gen power
                    i.insert(127, (120.4 * 10.0) as u16); // load voltage L1
                    i.insert(128, (120.2 * 10.0) as u16); // load voltage L2
                    i.insert(129, eg_load_l1.round() as u16); // EPS power L1N
                    i.insert(130, eg_load_l2.round() as u16); // EPS power L2N
                    i.insert(131, eg_load_l1.round() as u16);
                    i.insert(132, eg_load_l2.round() as u16);
                }

                // Update RUiXU Lithi2-16 16S LiFePO4 BMS holding registers (0..36)
                {
                    let mut b = bm.write().await;
                    let h = &mut b.holding;
                    let pack_a = (total_batt_w / batt_v) * 0.5; // 1 of 2 parallel 16kWh packs
                    let full_ah = 314.0;
                    let rem_ah = full_ah * (soc_pct / 100.0);
                    h.insert(0, (batt_v * 100.0) as u16);
                    h.insert(1, ((pack_a * 100.0).round() as i16) as u16);
                    h.insert(2, (soc_pct * 10.0) as u16);
                    h.insert(3, 998); // 99.8% SOH
                    h.insert(4, (rem_ah * 10.0) as u16);
                    h.insert(5, (full_ah * 10.0) as u16);
                    h.insert(6, 47); // 47 cycles
                    h.insert(7, 0x03); // Charge + Discharge MOSFETs ON
                    h.insert(8, if soc_pct > 75.0 { 1 } else { 0 });
                    h.insert(9, (25.6 * 10.0) as u16);
                    h.insert(10, (26.1 * 10.0) as u16);
                    h.insert(11, (25.8 * 10.0) as u16);
                    h.insert(12, (26.4 * 10.0) as u16);

                    let avg_cell_mv = (batt_v * 1000.0) / 16.0;
                    let offsets: [f64; 16] = [
                        -4.0, 2.0, -1.0, 6.0, -3.0, 1.0, 4.0, -7.0, 0.0, 3.0, -2.0, 8.0, -5.0, 2.0,
                        -1.0, 5.0,
                    ];
                    for (idx, off) in offsets.iter().enumerate() {
                        let jitter = ((phase + idx as f64) * 1.7).sin() * 2.0;
                        let mv = (avg_cell_mv + off + jitter).round() as u16;
                        h.insert(16 + idx as u16, mv);
                    }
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
