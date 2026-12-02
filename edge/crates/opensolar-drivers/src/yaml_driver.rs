use anyhow::Result;
use opensolar_core::{
    BatteryPackMetrics, DataType, DeviceConfig, DeviceProfile, InverterMetrics, MetricBinding,
    MpptReading, RegisterSpace, TransportConfig,
};
use opensolar_hal::{read_registers, BusArbitrator};
use std::collections::HashMap;
use std::time::Instant;

/// Poll an inverter using its declarative YAML Modbus profile with optional shared BusArbitrator lock.
pub async fn poll_inverter_with_bus(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> InverterMetrics {
    let _guard = match arbitrator {
        Some(arb) => Some(arb.lock_bus(&dev.transport).await),
        None => None,
    };
    poll_inverter(dev, profile).await
}

/// Poll a direct Battery BMS using its declarative YAML Modbus profile with optional shared BusArbitrator lock.
pub async fn poll_battery_bms_with_bus(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
    arbitrator: Option<&BusArbitrator>,
) -> BatteryPackMetrics {
    let _guard = match arbitrator {
        Some(arb) => Some(arb.lock_bus(&dev.transport).await),
        None => None,
    };
    poll_battery_bms(dev, profile).await
}

/// Poll an inverter using its declarative YAML Modbus profile.
pub async fn poll_inverter(dev: &DeviceConfig, profile: &DeviceProfile) -> InverterMetrics {
    let t0 = Instant::now();
    let mut metrics = InverterMetrics {
        id: dev.id.clone(),
        name: dev.name.clone(),
        profile_id: profile.id.clone(),
        model: profile.model.clone(),
        transport_mode: transport_label(&dev.transport),
        ..Default::default()
    };

    let raw_map = match read_profile_blocks(dev, profile).await {
        Ok(m) => m,
        Err(e) => {
            metrics.online = false;
            metrics.device_mode = "Offline".into();
            metrics.last_error = Some(e.to_string());
            metrics.poll_latency_ms = t0.elapsed().as_millis() as u64;
            return metrics;
        }
    };

    metrics.online = true;
    metrics.poll_latency_ms = t0.elapsed().as_millis() as u64;

    let mut mppts: HashMap<u8, MpptReading> = HashMap::new();

    for binding in &profile.metrics {
        let Some((val, raw_u16)) = decode_metric(binding, &raw_map) else {
            continue;
        };

        if let Some(rest) = binding.field.strip_prefix("pv_power_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts.entry(idx).or_insert_with(|| MpptReading {
                    index: idx,
                    ..Default::default()
                }).power_w = val;
                continue;
            }
        }
        if let Some(rest) = binding.field.strip_prefix("pv_voltage_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts.entry(idx).or_insert_with(|| MpptReading {
                    index: idx,
                    ..Default::default()
                }).voltage_v = val;
                continue;
            }
        }
        if let Some(rest) = binding.field.strip_prefix("pv_current_") {
            if let Ok(idx) = rest.parse::<u8>() {
                mppts.entry(idx).or_insert_with(|| MpptReading {
                    index: idx,
                    ..Default::default()
                }).current_a = val;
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
            "battery_temp" => metrics.battery_temp_c = val,
            "gen_power" => metrics.gen_power_w = val,
            "gen_voltage" => metrics.gen_voltage_v = val,
            "gen_frequency" => metrics.gen_frequency_hz = val,
            "smart_load_power" => metrics.smart_load_power_w = val,
            "inverter_temp" => metrics.inverter_temp_c = val,
            "mppt_temp" => metrics.mppt_temp_c = val,
            "dc_bus_voltage" => metrics.dc_bus_voltage_v = val,
            _ => {}
        }
    }

    let mut mppt_vec: Vec<MpptReading> = mppts.into_values().collect();
    mppt_vec.sort_by_key(|m| m.index);
    metrics.pv_total_power_w = mppt_vec.iter().map(|m| m.power_w).sum();
    metrics.mppts = mppt_vec;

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
    metrics.grid_present = metrics.grid_voltage_l1_v > 90.0 || metrics.grid_voltage_l2_v > 90.0;

    metrics
}

/// Poll a direct RS485/TCP Battery BMS using its declarative YAML profile.
pub async fn poll_battery_bms(dev: &DeviceConfig, profile: &DeviceProfile) -> BatteryPackMetrics {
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
        full_ah: 314.0,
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

    let Ok(raw_map) = read_profile_blocks(dev, profile).await else {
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

async fn read_profile_blocks(
    dev: &DeviceConfig,
    profile: &DeviceProfile,
) -> Result<HashMap<(RegisterSpace, u16), u16>> {
    let mut map = HashMap::new();
    for block in &profile.read_blocks {
        let (regs, _) = read_registers(
            &dev.transport,
            block.space,
            block.start,
            block.count,
            profile.transport_defaults.timeout_ms,
            profile.transport_defaults.inter_frame_delay_ms,
        )
        .await?;
        for (idx, val) in regs.into_iter().enumerate() {
            map.insert((block.space, block.start.wrapping_add(idx as u16)), val);
        }
    }
    Ok(map)
}

fn decode_metric(
    binding: &MetricBinding,
    raw: &HashMap<(RegisterSpace, u16), u16>,
) -> Option<(f64, u16)> {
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
