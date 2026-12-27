use anyhow::Result;
use opensolar_core::{
    BatteryPackMetrics, DataType, DeviceConfig, DeviceProfile, InverterMetrics, MetricBinding,
    MpptReading, RegisterSpace, TransportConfig,
};
use opensolar_hal::{read_registers, BusArbitrator};
use std::collections::HashMap;
use std::time::Instant;

/// Poll an inverter using its declarative YAML Modbus profile with
/// optional shared BusArbitrator lock. Audit 2.4: the bus lock is
/// held per block transaction only — never across decoding — so a
/// write or scan on the same bus interleaves between blocks.
pub async fn poll_inverter_with_bus(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> InverterMetrics {
    poll_inverter_inner(dev, profile, arbitrator).await
}

/// Poll a direct Battery BMS using its declarative YAML Modbus profile with optional shared BusArbitrator lock.
pub async fn poll_battery_bms_with_bus(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> BatteryPackMetrics {
    poll_battery_bms_inner(dev, profile, arbitrator).await
}

/// Poll an inverter using its declarative YAML Modbus profile.
pub async fn poll_inverter(dev: &DeviceConfig, profile: &DeviceProfile) -> InverterMetrics {
    poll_inverter_inner(dev, profile, None).await
}

async fn poll_inverter_inner(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> InverterMetrics {
    let t0 = Instant::now();
    let mut metrics = InverterMetrics {
        id: dev.id.clone(),
        name: dev.name.clone(),
        profile_id: profile.id.clone(),
        model: profile.model.clone(),
        transport_mode: transport_label(&dev.transport),
        ..Default::default()
    };

    let (raw_map, partial_error) = match read_profile_blocks(dev, profile, arbitrator).await {
        Ok(pair) => pair,
        Err(e) => {
            metrics.online = false;
            metrics.device_mode = "Offline".into();
            metrics.last_error = Some(e.to_string());
            metrics.poll_latency_ms = t0.elapsed().as_millis() as u64;
            return metrics;
        }
    };

    metrics.online = true;
    // Optional (non-first) block failed: still online on the blocks
    // that answered, with the failure surfaced — not whole-device
    // Offline for one optional range (audit 2.4).
    metrics.last_error = partial_error;
    metrics.poll_latency_ms = t0.elapsed().as_millis() as u64;

    let mut mppts: HashMap<u8, MpptReading> = HashMap::new();
    // EG4 (Luxpower) profiles report battery/grid power as separate
    // charge/discharge and import/export registers instead of a single
    // signed value, so accumulate them here and combine after the loop
    // (order-independent: charge is not guaranteed to precede discharge).
    let mut batt_charge_w: Option<f64> = None;
    let mut batt_discharge_w: Option<f64> = None;
    let mut grid_import_w: Option<f64> = None;
    let mut grid_export_w: Option<f64> = None;

    for binding in &profile.metrics {
        let Some((val, raw_u16)) = decode_metric(binding, &raw_map) else {
            continue;
        };

        if let Some(rest) = binding.field.strip_prefix("pv_power_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts
                    .entry(idx)
                    .or_insert_with(|| MpptReading {
                        index: idx,
                        ..Default::default()
                    })
                    .power_w = val;
                continue;
            }
        }
        if let Some(rest) = binding.field.strip_prefix("pv_voltage_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts
                    .entry(idx)
                    .or_insert_with(|| MpptReading {
                        index: idx,
                        ..Default::default()
                    })
                    .voltage_v = val;
                continue;
            }
        }
        if let Some(rest) = binding.field.strip_prefix("pv_current_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts
                    .entry(idx)
                    .or_insert_with(|| MpptReading {
                        index: idx,
                        ..Default::default()
                    })
                    .current_a = val;
                continue;
            }
        }

        match binding.field.as_str() {
            "device_mode" => {
                metrics.device_mode = binding
                    .enum_map
                    .get(&raw_u16)
                    .cloned()
                    .unwrap_or_else(|| format!("Mode {raw_u16}"));
            }
            "grid_voltage_l1" => metrics.grid_voltage_l1_v = val,
            // Sumry (SUNON 12): single grid/output voltage registers,
            // no per-leg split documented — carried in the L1 slot,
            // L2 stays 0/unknown rather than invented.
            "grid_voltage" => metrics.grid_voltage_l1_v = val,
            "load_voltage" => metrics.load_voltage_l1_v = val,
            "grid_voltage_l2" => metrics.grid_voltage_l2_v = val,
            "grid_frequency" => metrics.grid_frequency_hz = val,
            "grid_power_l1" => metrics.grid_power_l1_w = val,
            "grid_power_l2" => metrics.grid_power_l2_w = val,
            "grid_power" => metrics.grid_power_w = val,
            "load_voltage_l1" => metrics.load_voltage_l1_v = val,
            "load_voltage_l2" => metrics.load_voltage_l2_v = val,
            "load_frequency" => metrics.load_frequency_hz = val,
            "load_power_l1" => metrics.load_power_l1_w = val,
            "load_power_l2" => metrics.load_power_l2_w = val,
            "load_power" => metrics.load_power_w = val,
            "load_percentage" => metrics.load_percentage = val,
            "battery_voltage" => metrics.battery_voltage_v = val,
            "battery_current" => metrics.battery_current_a = val,
            "battery_power" => metrics.battery_power_w = val,
            "battery_soc" => metrics.battery_soc_pct = val.clamp(0.0, 100.0),
            // EG4 (Luxpower) rebuilt map: addr 5 packs SOC (low byte) + SOH
            // (high byte) in one register; the schema has no byte-select, so
            // decode SOC from the low byte here. SOH has no canonical field
            // yet and is not surfaced (battery-bank SOH defaults to 100%).
            "battery_soc_soh_packed" => {
                metrics.battery_soc_pct = ((raw_u16 & 0xFF) as f64).clamp(0.0, 100.0)
            }
            // EG4 charge/discharge power are separate unsigned registers;
            // signed battery power (positive = charging) is combined below.
            "battery_charge_power" => batt_charge_w = Some(val),
            "battery_discharge_power" => batt_discharge_w = Some(val),
            // EG4 grid import/export are separate unsigned registers;
            // signed grid power (positive = importing) is combined below.
            "grid_import_power" => grid_import_w = Some(val),
            "grid_export_power" => grid_export_w = Some(val),
            // EG4 EPS per-leg power is the real per-leg load power
            // (the old load_power_l1/l2 registers have no equivalent in
            // the official protocol); load_power_w total comes from addr 24.
            "eps_power_l1n" => metrics.load_power_l1_w = val,
            "eps_power_l2n" => metrics.load_power_l2_w = val,
            // EG4 DC bus voltage (bus_voltage_1, addr 38).
            "bus_voltage_1" => metrics.dc_bus_voltage_v = val,
            "battery_temp" => metrics.battery_temp_c = val,
            "gen_power" => metrics.gen_power_w = val,
            "gen_voltage" => metrics.gen_voltage_v = val,
            "gen_frequency" => metrics.gen_frequency_hz = val,
            "smart_load_power" => metrics.smart_load_power_w = val,
            "inverter_temp" => metrics.inverter_temp_c = val,
            "mppt_temp" => metrics.mppt_temp_c = val,
            "dc_bus_voltage" => metrics.dc_bus_voltage_v = val,
            "environment_temp" => metrics.environment_temp_c = Some(val),
            "dc_transformer_temp" => metrics.dc_transformer_temp_c = Some(val),
            "fault_code" => {
                let code = val.max(0.0) as u32;
                metrics.fault_code = Some(code);
                metrics.fault_codes = match code {
                    0 => Vec::new(),
                    2 => vec!["2 BattEOD".into()],
                    3 => vec!["3 BattLowWarn".into()],
                    5 => vec!["5 BattOpen".into()],
                    18 => vec!["18 OverLoad".into()],
                    45 => vec!["45 AuxDspAbnormal".into()],
                    other => vec![format!("{other} Fault")],
                };
            }
            // Sumry fault/warning are bitmasks, NOT the SUNON HMI's
            // numeric fault codes — never label them with HMI text.
            "fault_bitmask" => {
                let code = val.max(0.0) as u32;
                metrics.fault_code = Some(code);
                metrics.fault_codes = if code == 0 {
                    Vec::new()
                } else {
                    vec![format!("Fault bitmask 0x{code:08X}")]
                };
            }
            "warning_bitmask" => {
                let code = val.max(0.0) as u32;
                metrics.warning_codes = if code == 0 {
                    Vec::new()
                } else {
                    vec![format!("Warning bitmask 0x{code:08X}")]
                };
            }
            "overall_state" => metrics.overall_state = Some(val.max(0.0) as u32),
            "grid_connected" => metrics.grid_connected = Some(val != 0.0),
            "battery_charge_limit_a" => metrics.battery_charge_limit_a = Some(val),
            "battery_discharge_limit_a" => metrics.battery_discharge_limit_a = Some(val),
            "daily_pv_kwh" => metrics.daily_pv_kwh = Some(val),
            "daily_load_kwh" => metrics.daily_load_kwh = Some(val),
            "daily_grid_import_kwh" => metrics.daily_grid_import_kwh = Some(val),
            "daily_grid_export_kwh" => metrics.daily_grid_export_kwh = Some(val),
            "daily_battery_charge_kwh" => metrics.daily_battery_charge_kwh = Some(val),
            "daily_battery_discharge_kwh" => metrics.daily_battery_discharge_kwh = Some(val),
            "total_pv_kwh" => metrics.total_pv_kwh = Some(val),
            "total_load_kwh" => metrics.total_load_kwh = Some(val),
            _ => {}
        }
    }

    let mut mppt_vec: Vec<MpptReading> = mppts.into_values().collect();
    mppt_vec.sort_by_key(|m| m.index);
    metrics.pv_total_power_w = mppt_vec.iter().map(|m| m.power_w).sum();
    metrics.mppts = mppt_vec;

    // Combine EG4-style split charge/discharge and import/export registers
    // into the canonical signed totals (positive battery = charging,
    // positive grid = importing). Profiles with a single signed register
    // (battery_power / grid_power arms above) are untouched.
    if batt_charge_w.is_some() || batt_discharge_w.is_some() {
        metrics.battery_power_w = batt_charge_w.unwrap_or(0.0) - batt_discharge_w.unwrap_or(0.0);
    }
    if grid_import_w.is_some() || grid_export_w.is_some() {
        metrics.grid_power_w = grid_import_w.unwrap_or(0.0) - grid_export_w.unwrap_or(0.0);
    }

    // Derive split-phase totals when per-leg registers are populated
    if metrics.grid_power_w == 0.0
        && (metrics.grid_power_l1_w != 0.0 || metrics.grid_power_l2_w != 0.0)
    {
        metrics.grid_power_w = metrics.grid_power_l1_w + metrics.grid_power_l2_w;
    }
    if metrics.load_power_w == 0.0
        && (metrics.load_power_l1_w != 0.0 || metrics.load_power_l2_w != 0.0)
    {
        metrics.load_power_w = metrics.load_power_l1_w + metrics.load_power_l2_w;
    }
    metrics.grid_voltage_l1_l2_v = metrics.grid_voltage_l1_v + metrics.grid_voltage_l2_v;
    // Grid presence is only known when the profile actually reports
    // grid voltage or a connected flag; otherwise None (unknown),
    // never a spurious outage on off-grid installs.
    let profile_reports_grid = profile.metrics.iter().any(|b| {
        matches!(
            b.field.as_str(),
            "grid_voltage_l1" | "grid_voltage_l2" | "grid_voltage" | "grid_connected"
        )
    });
    metrics.grid_present = if let Some(connected) = metrics.grid_connected {
        Some(connected)
    } else if profile_reports_grid {
        Some(metrics.grid_voltage_l1_v > 90.0 || metrics.grid_voltage_l2_v > 90.0)
    } else {
        None
    };

    metrics
}

/// Poll a direct RS485/TCP Battery BMS using its declarative YAML profile.
pub async fn poll_battery_bms(dev: &DeviceConfig, profile: &DeviceProfile) -> BatteryPackMetrics {
    poll_battery_bms_inner(dev, profile, None).await
}

async fn poll_battery_bms_inner(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> BatteryPackMetrics {
    let mut pack = BatteryPackMetrics {
        id: dev.id.clone(),
        name: dev.name.clone(),
        profile_id: profile.id.clone(),
        online: false,
        soc_pct: 0.0,
        soh_pct: 100.0,
        voltage_v: 0.0,
        current_a: 0.0,
        remaining_ah: 0.0,
        // Pre-read placeholder: one RUiXU RX-LFP48100 pack = 100 Ah at
        // 51.2 V (5.12 kWh). Overwritten by the live BMS read when available;
        // never present it as a measured bank capacity.
        full_ah: 100.0,
        cycles: 0,
        cell_voltages_mv: Vec::new(),
        cell_min_mv: 0,
        cell_max_mv: 0,
        cell_delta_mv: 0,
        cell_min_index: 1,
        cell_max_index: 1,
        temperatures_c: Vec::new(),
        mosfet_charge_on: true,
        mosfet_discharge_on: true,
        balancing_active: false,
        alarms: Vec::new(),
        warnings: Vec::new(),
    };

    let Ok((raw_map, _partial_error)) = read_profile_blocks(dev, profile, arbitrator).await else {
        return pack;
    };
    pack.online = true;

    let mut cells: Vec<(u8, u16)> = Vec::new();
    let mut temps: Vec<(u8, f64)> = Vec::new();

    for binding in &profile.metrics {
        let Some((val, raw_u16)) = decode_metric(binding, &raw_map) else {
            continue;
        };
        if let Some(rest) = binding.field.strip_prefix("cell_voltage_") {
            if let Ok(idx) = rest.parse::<u8>() {
                if raw_u16 > 500 {
                    cells.push((idx, raw_u16));
                }
                continue;
            }
        }
        if let Some(rest) = binding.field.strip_prefix("temp_") {
            if let Ok(idx) = rest.parse::<u8>() {
                temps.push((idx, val));
                continue;
            }
        }
        match binding.field.as_str() {
            "voltage" => pack.voltage_v = val,
            "current" => pack.current_a = val,
            "soc" => pack.soc_pct = val.clamp(0.0, 100.0),
            "soh" => pack.soh_pct = val.clamp(0.0, 100.0),
            "remaining_ah" => pack.remaining_ah = val,
            "full_ah" => pack.full_ah = val,
            "cycles" => pack.cycles = raw_u16 as u32,
            "mosfet_status" => {
                pack.mosfet_charge_on = (raw_u16 & 0x01) != 0;
                pack.mosfet_discharge_on = (raw_u16 & 0x02) != 0;
            }
            "balancing_active" => pack.balancing_active = raw_u16 != 0,
            _ => {}
        }
    }

    cells.sort_by_key(|(idx, _)| *idx);
    temps.sort_by_key(|(idx, _)| *idx);
    pack.temperatures_c = temps.into_iter().map(|(_, t)| t).collect();

    if !cells.is_empty() {
        let (min_idx, min_mv) = cells.iter().min_by_key(|(_, v)| *v).copied().unwrap();
        let (max_idx, max_mv) = cells.iter().max_by_key(|(_, v)| *v).copied().unwrap();
        pack.cell_min_mv = min_mv;
        pack.cell_max_mv = max_mv;
        pack.cell_delta_mv = max_mv.saturating_sub(min_mv);
        pack.cell_min_index = min_idx;
        pack.cell_max_index = max_idx;
        pack.cell_voltages_mv = cells.into_iter().map(|(_, v)| v).collect();

        if pack.cell_delta_mv > 50 {
            pack.warnings.push(format!(
                "Cell imbalance elevated ({} mV)",
                pack.cell_delta_mv
            ));
        }
        if pack.cell_min_mv < 2800 {
            pack.alarms.push(format!(
                "Cell #{} under-voltage ({} mV)",
                pack.cell_min_index, pack.cell_min_mv
            ));
        }
        if pack.cell_max_mv > 3600 {
            pack.alarms.push(format!(
                "Cell #{} over-voltage ({} mV)",
                pack.cell_max_index, pack.cell_max_mv
            ));
        }
    }

    pack
}

/// Read every declared block, locking the bus per transaction.
/// The first block is the identifying/main block: its failure is
/// the device being offline. Later blocks are optional — a failure
/// there (exception on an unsupported range, transient timeout)
/// returns the registers that did answer plus a partial-error note
/// instead of discarding the whole poll (audit 2.4).
async fn read_profile_blocks(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> Result<(HashMap<(RegisterSpace, u16), u16>, Option<String>)> {
    let mut map = HashMap::new();
    let mut partial_error: Option<String> = None;
    for (idx, block) in profile.read_blocks.iter().enumerate() {
        let read = match arbitrator {
            Some(arb) => {
                let _guard = arb.lock_bus(&dev.transport).await;
                read_registers(
                    &dev.transport,
                    block.space,
                    block.start,
                    block.count,
                    profile.transport_defaults.timeout_ms,
                    profile.transport_defaults.inter_frame_delay_ms,
                )
                .await
            }
            None => {
                read_registers(
                    &dev.transport,
                    block.space,
                    block.start,
                    block.count,
                    profile.transport_defaults.timeout_ms,
                    profile.transport_defaults.inter_frame_delay_ms,
                )
                .await
            }
        };
        match read {
            Ok((regs, _)) => {
                for (i, val) in regs.into_iter().enumerate() {
                    map.insert((block.space, block.start.wrapping_add(i as u16)), val);
                }
            }
            Err(e) if idx == 0 => return Err(e),
            Err(e) => {
                partial_error = Some(format!(
                    "optional block '{}' (@{} x{}) failed: {e}",
                    block.name, block.start, block.count
                ));
            }
        }
    }
    Ok((map, partial_error))
}

/// Decode one metric binding from a raw register map.
/// Shared with the detection scorer (`detection.rs`) so the poller and the
/// wizard agree on scaled values.
pub(crate) fn decode_metric(
    binding: &MetricBinding,
    raw: &HashMap<(RegisterSpace, u16), u16>,
) -> Option<(f64, u16)> {
    // String registers (model name, serial number, ...) are identity
    // info, not telemetry: no numeric decode exists for them.
    if binding.data_type == DataType::Str {
        return None;
    }
    let r0 = *raw.get(&(binding.space, binding.address))?;
    let base: f64 = match binding.data_type {
        DataType::U16 => r0 as f64,
        DataType::I16 => (r0 as i16) as f64,
        DataType::U32Be => {
            let r1 = *raw.get(&(binding.space, binding.address.wrapping_add(1)))?;
            (((r0 as u32) << 16) | (r1 as u32)) as f64
        }
        DataType::I32Be => {
            let r1 = *raw.get(&(binding.space, binding.address.wrapping_add(1)))?;
            ((((r0 as u32) << 16) | (r1 as u32)) as i32) as f64
        }
        DataType::U32Le => {
            let r1 = *raw.get(&(binding.space, binding.address.wrapping_add(1)))?;
            (((r1 as u32) << 16) | (r0 as u32)) as f64
        }
        DataType::I32Le => {
            let r1 = *raw.get(&(binding.space, binding.address.wrapping_add(1)))?;
            ((((r1 as u32) << 16) | (r0 as u32)) as i32) as f64
        }
        // Handled by the early return above: strings have no numeric decode.
        DataType::Str => unreachable!("string metrics return early in decode_metric"),
    };
    let mut val = base * binding.scale + binding.offset;
    if binding.invert_sign {
        val = -val;
    }
    Some((val, r0))
}

fn transport_label(t: &TransportConfig) -> String {
    match t {
        TransportConfig::ModbusTcp { host, port, .. } => format!("Modbus TCP ({host}:{port})"),
        TransportConfig::RtuOverTcp { host, port, .. } => format!("RTU/TCP ({host}:{port})"),
        TransportConfig::ModbusRtu {
            port, baud_rate, ..
        } => format!("RS485 ({port} @ {baud_rate})"),
        TransportConfig::PassiveRs485 { port, .. } => format!("Passive RS485 ({port})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileRegistry;
    use opensolar_hal::{serve_modbus_tcp, RegisterBank};
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::RwLock;

    /// The rebuilt EG4 map reports battery SOC as a packed SOC/SOH byte pair,
    /// battery/grid power as split charge/discharge and import/export
    /// registers, and load legs as EPS L1N/L2N power. Polling the real
    /// profile against a seeded Modbus server must decode all of them into
    /// the canonical signed telemetry (positive battery = charging,
    /// positive grid = importing) instead of leaving them at zero.
    #[tokio::test]
    async fn eg4_rebuilt_map_decodes_packed_soc_and_split_power_registers() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            let i = &mut b.input;
            // addr 5: SOC 74% (low byte) + SOH 100% (high byte), packed.
            i.insert(5, (100u16 << 8) | 74);
            // addr 4: battery voltage 51.2 V; addr 98: battery current 19.53 A.
            i.insert(4, 512);
            i.insert(98, 1953);
            // addr 10/11: charging 1500 W, discharging 500 W -> +1000 W net.
            i.insert(10, 1500);
            i.insert(11, 500);
            // addr 26/27: export 200 W, import 1200 W -> +1000 W net.
            i.insert(26, 200);
            i.insert(27, 1200);
            // addr 24: load total 3000 W; addr 129/130: EPS legs 1600/1400 W.
            i.insert(24, 3000);
            i.insert(129, 1600);
            i.insert(130, 1400);
            // addr 12/13: grid legs; addr 38: DC bus 402.5 V.
            i.insert(12, 1213);
            i.insert(13, 1210);
            i.insert(38, 4025);
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;

        let reg = ProfileRegistry::load(None).unwrap();
        let profile = reg.get("eg4_12000xp_luxpower").unwrap();
        let dev = DeviceConfig {
            id: "inverter_2".into(),
            name: "EG4 12000XP".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };

        let m = poll_inverter(&dev, profile).await;
        assert!(m.online, "EG4 poll against seeded server must be online");
        assert_eq!(m.battery_soc_pct, 74.0, "packed SOC low byte");
        assert_eq!(m.battery_voltage_v, 51.2);
        assert_eq!(m.battery_power_w, 1000.0, "1500 charge - 500 discharge");
        assert_eq!(m.grid_power_w, 1000.0, "1200 import - 200 export");
        assert_eq!(m.load_power_w, 3000.0);
        assert_eq!(m.load_power_l1_w, 1600.0, "EPS L1N leg power");
        assert_eq!(m.load_power_l2_w, 1400.0, "EPS L2N leg power");
        assert_eq!(m.dc_bus_voltage_v, 402.5);
        assert_eq!(m.battery_current_a, 19.53);
    }
    /// Audit 2.4: an optional (non-first) block returning an
    /// exception must not mark the whole inverter Offline.
    #[tokio::test]
    async fn optional_block_exception_keeps_inverter_online() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let reg = ProfileRegistry::load(None).unwrap();
        let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
        // Keep the identifying first block; make the second block a
        // range the simulator rejects with Illegal Data Address.
        profile.read_blocks.truncate(2);
        let first_start = profile.read_blocks[0].start;
        profile.read_blocks[1].start = 9999;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                        let count = u16::from_be_bytes([pdu[3], pdu[4]]);
                        let resp = if start == 9999 {
                            vec![pdu[0] | 0x80, 0x02]
                        } else {
                            let mut r = vec![pdu[0], (count * 2) as u8];
                            for _ in 0..count {
                                r.extend_from_slice(&1210u16.to_be_bytes());
                            }
                            r
                        };
                        let _ = first_start;
                        let mut frame = Vec::new();
                        frame.extend_from_slice(&mbap[0..2]);
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&((resp.len() + 1) as u16).to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let dev = DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };
        let m = poll_inverter(&dev, &profile).await;
        assert!(m.online, "optional block failure must stay online: {m:?}");
        assert!(
            m.last_error
                .as_deref()
                .map(|e| e.contains("optional block"))
                .unwrap_or(false),
            "partial error surfaced: {:?}",
            m.last_error
        );
    }
}
