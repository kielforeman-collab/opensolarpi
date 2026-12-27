#[allow(unused_imports)]
use super::*;

/// Group enabled devices by physical bus key and poll distinct buses concurrently.
/// Devices sharing the same physical RS485 or TCP gateway bus are polled sequentially
/// in config order, while devices on separate buses run in parallel.
pub(crate) async fn poll_devices_concurrent_by_bus(
    devices: &[DeviceConfig],
    profiles: &ProfileRegistry,
    arb: &BusArbitrator,
) -> (Vec<InverterMetrics>, Vec<BatteryPackMetrics>, Option<f64>) {
    let mut bus_groups: BTreeMap<
        String,
        Vec<(usize, &DeviceConfig, &opensolar_core::DeviceProfile)>,
    > = BTreeMap::new();

    for (idx, dev) in devices.iter().enumerate() {
        if !dev.enabled {
            continue;
        }
        let Some(profile) = profiles.get(&dev.profile_id) else {
            tracing::warn!(
                "Unknown profile '{}' for device '{}'",
                dev.profile_id,
                dev.id
            );
            continue;
        };
        let key = BusArbitrator::bus_key(&dev.transport);
        bus_groups.entry(key).or_default().push((idx, dev, profile));
    }

    enum DevicePollOut {
        Inverter(usize, Box<InverterMetrics>),
        BatteryBms(usize, Box<BatteryPackMetrics>),
        SmartMeter(Option<f64>),
    }

    let bus_futs = bus_groups.into_values().map(|group| async move {
        let mut results = Vec::with_capacity(group.len());
        for (idx, dev, profile) in group {
            match profile.kind {
                DeviceKind::Inverter => {
                    let m = poll_inverter_with_bus(dev, profile, Some(arb)).await;
                    results.push(DevicePollOut::Inverter(idx, Box::new(m)));
                }
                DeviceKind::BatteryBms => {
                    let b = poll_battery_bms_with_bus(dev, profile, Some(arb)).await;
                    results.push(DevicePollOut::BatteryBms(idx, Box::new(b)));
                }
                DeviceKind::SmartMeter => {
                    let meter = poll_inverter_with_bus(dev, profile, Some(arb)).await;
                    let grid_w = if meter.online {
                        Some(meter.grid_power_w)
                    } else {
                        None
                    };
                    results.push(DevicePollOut::SmartMeter(grid_w));
                }
            }
        }
        results
    });

    let all_bus_results = join_all(bus_futs).await;

    let mut inv_indexed: Vec<(usize, InverterMetrics)> = Vec::new();
    let mut bms_indexed: Vec<(usize, BatteryPackMetrics)> = Vec::new();
    let mut smart_meter_grid_w: Option<f64> = None;

    for group_res in all_bus_results {
        for item in group_res {
            match item {
                DevicePollOut::Inverter(idx, m) => inv_indexed.push((idx, *m)),
                DevicePollOut::BatteryBms(idx, b) => bms_indexed.push((idx, *b)),
                DevicePollOut::SmartMeter(Some(w)) => {
                    smart_meter_grid_w = Some(smart_meter_grid_w.unwrap_or(0.0) + w);
                }
                DevicePollOut::SmartMeter(None) => {}
            }
        }
    }

    inv_indexed.sort_by_key(|(idx, _)| *idx);
    bms_indexed.sort_by_key(|(idx, _)| *idx);

    (
        inv_indexed.into_iter().map(|(_, m)| m).collect(),
        bms_indexed.into_iter().map(|(_, b)| b).collect(),
        smart_meter_grid_w,
    )
}
