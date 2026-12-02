use anyhow::Result;
use clap::Parser;
use opensolar_hal::{serve_modbus_tcp, RegisterBank};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

#[derive(Parser, Debug)]
#[command(
    name = "opensolar-sim",
    about = "Virtual Modbus TCP hardware simulators for RUiXU RX-12K, EG4 12000XP, and 16S LiFePO4 BMS"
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

    // Seed realistic Phase 2 writable holding register defaults for RUiXU RX-12K
    {
        let mut b = rx12k_bank.write().await;
        let h = &mut b.holding;
        h.insert(13824, 0); // work_mode = Self-Use
        h.insert(13825, 0); // grid_charge_enable = Disabled
        h.insert(13830, 80); // max_grid_charge_current_a = 80 A
        h.insert(13831, 180); // max_solar_charge_current_a = 180 A
        h.insert(13832, 200); // max_discharge_current_a = 200 A
        h.insert(13833, 25); // backup_reserve_soc = 25%
        h.insert(13834, 8000); // grid_export_limit_w = 8000 W
        h.insert(13840, 0); // tou_charge_start_hour = 00:00
        h.insert(13841, 6); // tou_charge_end_hour = 06:00
        h.insert(13842, 85); // tou_charge_target_soc = 85%
        h.insert(13850, 15); // gen_auto_start_soc = 15%
        h.insert(13851, 80); // gen_auto_stop_soc = 80%
        h.insert(13856, 75); // smart_load_on_soc = 75%
        h.insert(13857, 45); // smart_load_off_soc = 45%
    }

    // Seed realistic Phase 2 writable holding register defaults for EG4 12000XP
    {
        let mut b = eg4_bank.write().await;
        let h = &mut b.holding;
        h.insert(20, 0); // work_mode = Solar + Battery (Off-Grid)
        h.insert(21, 0); // ac_charge_enable = Disabled
        h.insert(64, 200); // max_charge_current_a = 200 A
        h.insert(65, 220); // max_discharge_current_a = 220 A
        h.insert(66, 90); // max_ac_charge_current_a = 90 A
        h.insert(67, 85); // ac_charge_soc_limit = 85%
        h.insert(68, 20); // on_grid_cut_off_soc = 20%
        h.insert(69, 10); // off_grid_cut_off_soc = 10%
        h.insert(70, 1); // smart_load_enable = Enabled
        h.insert(71, 70); // smart_load_start_soc = 70%
        h.insert(72, 40); // smart_load_end_soc = 40%
        h.insert(74, 0); // tou_ac_charge_start_hour = 00:00
        h.insert(75, 6); // tou_ac_charge_end_hour = 06:00
        h.insert(78, 15); // gen_start_soc = 15%
        h.insert(79, 80); // gen_stop_soc = 80%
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
                let (eg_work_mode, eg_ac_chg, eg_sl_en, eg_sl_soc) = {
                    let b = eg.read().await;
                    (
                        b.holding.get(&20).copied().unwrap_or(0),
                        b.holding.get(&21).copied().unwrap_or(0),
                        b.holding.get(&70).copied().unwrap_or(1),
                        b.holding.get(&71).copied().unwrap_or(70) as f64,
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
                    let grid = (rx_load_total + rx_smart_load + batt - rx_pv_total).max(-rx_export_limit);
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
                let eg_smart_load = if eg_sl_en == 1 && soc_pct >= eg_sl_soc {
                    650.0
                } else {
                    0.0
                };
                let (eg_batt_w, eg_grid_w, eg_dev_mode) = if eg_ac_chg == 1 || eg_work_mode == 2 {
                    let batt = (eg_pv_total + 1800.0 - eg_load_total - eg_smart_load).clamp(-5000.0, 5200.0);
                    (batt, 1800.0, 20u16) // AC + Solar Charging
                } else if eg_work_mode == 1 {
                    (eg_pv_total.clamp(0.0, 5000.0), eg_load_total + eg_smart_load, 12u16) // Grid Bypass + Solar Charge
                } else {
                    let batt = (eg_pv_total - eg_load_total - eg_smart_load).clamp(-5000.0, 5000.0);
                    (batt, 0.0, 4u16) // Solar + Battery (Off-Grid)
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

                // Update EG4 12000XP input registers (0..72)
                {
                    let mut b = eg.write().await;
                    let i = &mut b.input;
                    i.insert(0, eg_dev_mode);
                    let v1 = 392.4f64;
                    let v2 = 381.8f64;
                    i.insert(1, (v1 * 10.0) as u16);
                    i.insert(2, (v2 * 10.0) as u16);
                    i.insert(3, ((eg_pv1 / v1) * 10.0) as u16);
                    i.insert(4, ((eg_pv2 / v2) * 10.0) as u16);
                    i.insert(5, (batt_v * 10.0) as u16);
                    i.insert(6, soc_pct.round() as u16);
                    i.insert(7, eg_pv1.round() as u16);
                    i.insert(8, eg_pv2.round() as u16);
                    i.insert(10, (eg_batt_w.round() as i16) as u16);
                    i.insert(11, ((eg_batt_a * 10.0).round() as i16) as u16);
                    i.insert(12, (25.8 * 10.0) as u16);
                    // Grid pass-through
                    i.insert(14, (121.3 * 10.0) as u16);
                    i.insert(15, (121.0 * 10.0) as u16);
                    i.insert(16, 6000);
                    i.insert(17, ((eg_grid_w * 0.5).round() as i16) as u16);
                    i.insert(18, ((eg_grid_w * 0.5).round() as i16) as u16);
                    // Load L1/L2
                    i.insert(20, (120.4 * 10.0) as u16);
                    i.insert(21, (120.2 * 10.0) as u16);
                    i.insert(22, 6000);
                    i.insert(23, eg_load_l1.round() as u16);
                    i.insert(24, eg_load_l2.round() as u16);
                    i.insert(
                        25,
                        (((eg_load_total + eg_smart_load) / 12000.0) * 1000.0) as u16,
                    );
                    // Gen & Smart Load
                    i.insert(30, 0);
                    i.insert(31, 0);
                    i.insert(32, eg_smart_load.round() as u16);
                    // Temps
                    i.insert(64, (43.5 * 10.0) as u16);
                    i.insert(65, (39.1 * 10.0) as u16);
                    i.insert(66, (398.0 * 10.0) as u16);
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
                        -4.0, 2.0, -1.0, 6.0, -3.0, 1.0, 4.0, -7.0, 0.0, 3.0, -2.0, 8.0, -5.0,
                        2.0, -1.0, 5.0,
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
