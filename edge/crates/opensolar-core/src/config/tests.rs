#[allow(unused_imports)]
use super::*;

#[test]
pub(super) fn default_config_ships_no_devices() {
    // Phase 2 #12: a fresh install must not assume Kiel's sim rig.
    let cfg = AppConfig::default();
    assert!(
        cfg.devices.is_empty(),
        "AppConfig::default() must ship an empty device list, got {:?}",
        cfg.devices.iter().map(|d| &d.id).collect::<Vec<_>>()
    );
    assert!(
        !cfg.devices.iter().any(|d| matches!(
            d.transport,
            TransportConfig::ModbusTcp {
                port: 15020..=15022,
                ..
            }
        )),
        "default config must not point at the localhost simulator ports"
    );
    // With no devices there is no main inverter for AGS to target.
    assert!(
        cfg.offgrid.ags.relay_target.is_empty(),
        "default AGS relay_target must be empty, got {:?}",
        cfg.offgrid.ags.relay_target
    );
    assert!(!cfg.offgrid.ags.enabled, "AGS stays disabled by default");
}
#[test]
pub(super) fn sim_rig_is_an_explicit_opt_in_with_the_old_three_devices() {
    let cfg = AppConfig::sim_rig();
    assert_eq!(cfg.devices.len(), 3);
    assert_eq!(cfg.devices[0].id, "inverter_1");
    assert_eq!(cfg.devices[0].profile_id, "ruixu_rx12k_saj_h2");
    assert_eq!(cfg.devices[1].id, "inverter_2");
    assert_eq!(cfg.devices[1].profile_id, "eg4_12000xp_luxpower");
    assert_eq!(cfg.devices[2].id, "battery_1");
    assert_eq!(cfg.devices[2].profile_id, "ruixu_rxlfp48100");
    for (dev, port) in cfg.devices.iter().zip([15020u16, 15021, 15022]) {
        match dev.transport {
            TransportConfig::ModbusTcp {
                ref host, port: p, ..
            } => {
                assert_eq!(host, "127.0.0.1");
                assert_eq!(p, port);
            }
            _ => panic!("sim rig device {} must use ModbusTcp", dev.id),
        }
    }
    // sim_rig() must not be what Default gives you.
    assert_ne!(AppConfig::default().devices.len(), cfg.devices.len());
}
#[test]
pub(super) fn sim_rig_inverter_selection_follows_pick() {
    let cfg = AppConfig::sim_rig_with_inverter("sunon12_sumry_ges48120");
    assert_eq!(cfg.devices[0].profile_id, "sunon12_sumry_ges48120");
    // Legacy Deye-proxy picks still land on the SUNON 12 demo.
    let cfg = AppConfig::sim_rig_with_inverter("sunon12_deye_sg01lp1");
    assert_eq!(cfg.devices[0].profile_id, "sunon12_sumry_ges48120");
    assert_eq!(cfg.devices[0].name, "RUiXU SUNON 12");
    // Battery + second inverter unchanged; unknown picks fall back.
    assert_eq!(cfg.devices[2].profile_id, "ruixu_rxlfp48100");
    let cfg = AppConfig::sim_rig_with_inverter("victron_venus_vebus");
    assert_eq!(cfg.devices[0].profile_id, "ruixu_rx12k_saj_h2");
    // Selection is a seeding choice only: Default stays device-free.
    assert!(AppConfig::default().devices.is_empty());
}
#[test]
pub(super) fn default_config_round_trips_through_serde_with_empty_devices() {
    let cfg = AppConfig::default();
    let json = serde_json::to_string(&cfg).unwrap();
    let back: AppConfig = serde_json::from_str(&json).unwrap();
    assert!(back.devices.is_empty());
    assert!(back.offgrid.ags.relay_target.is_empty());
}
#[test]
pub(super) fn ota_mldsa87_default_key_tracks_build_env() {
    // Compiled with the bake env var -> the default carries that key;
    // without it -> None, so OTA apply fails closed.
    let def = ApplianceConfig::default();
    match option_env!("OPENSOLAR_OTA_MLDSA87_PUBLIC_KEY_HEX") {
        Some(v) => assert_eq!(def.ota_mldsa87_public_key_hex.as_deref(), Some(v.trim())),
        None => assert_eq!(def.ota_mldsa87_public_key_hex, None),
    }
}
#[test]
#[allow(clippy::field_reassign_with_default)] // mutate one bound at a time
pub(super) fn settings_bounds_accept_defaults_and_boundaries() {
    // Factory defaults must always be inside the enforced bounds,
    // or a fresh install could not save its own Settings.
    assert!(validate_settings_bounds(&AppConfig::default()).is_ok());
    let mut cfg = AppConfig::default();
    cfg.tz_offset_hours = -12;
    cfg.offgrid.ags.start_soc_pct = 0.0;
    cfg.offgrid.ags.stop_soc_pct = 100.0;
    cfg.offgrid.ags.quiet_hours_start = 23;
    cfg.offgrid.can_bms.cell_hard_cutoff_mv = 3650;
    assert!(validate_settings_bounds(&cfg).is_ok());
    cfg.tz_offset_hours = 14;
    assert!(validate_settings_bounds(&cfg).is_ok());
}
#[test]
pub(super) fn settings_bounds_reject_out_of_range_values() {
    // One representative rejection per bound family, each naming
    // the offending field so the UI/API error is actionable.
    type Mutator = Box<dyn Fn(&mut AppConfig)>;
    let cases: Vec<(&str, Mutator)> = vec![
        ("tz_offset_hours", Box::new(|c| c.tz_offset_hours = 15)),
        ("tz_offset_hours", Box::new(|c| c.tz_offset_hours = -13)),
        ("mqtt.port", Box::new(|c| c.mqtt.port = 0)),
        (
            "offgrid.ags.start_soc_pct",
            Box::new(|c| c.offgrid.ags.start_soc_pct = 100.1),
        ),
        (
            "offgrid.ags.start_soc_pct",
            Box::new(|c| c.offgrid.ags.start_soc_pct = -0.1),
        ),
        (
            "offgrid.ags.quiet_hours_start",
            Box::new(|c| c.offgrid.ags.quiet_hours_start = 24),
        ),
        (
            "offgrid.ags.max_run_minutes",
            Box::new(|c| c.offgrid.ags.max_run_minutes = 29),
        ),
        (
            "offgrid.ags.rated_kw",
            Box::new(|c| c.offgrid.ags.rated_kw = 500.1),
        ),
        (
            "offgrid.can_bms.target_charge_voltage_v",
            Box::new(|c| c.offgrid.can_bms.target_charge_voltage_v = 100.1),
        ),
        (
            "offgrid.can_bms.cell_taper_start_mv",
            Box::new(|c| c.offgrid.can_bms.cell_taper_start_mv = 1999),
        ),
        (
            "offgrid.can_bms.cold_charge_cutoff_c",
            Box::new(|c| c.offgrid.can_bms.cold_charge_cutoff_c = -40.1),
        ),
        (
            "offgrid.hardware_guard.watchdog_timeout_seconds",
            Box::new(|c| c.offgrid.hardware_guard.watchdog_timeout_seconds = 121),
        ),
        (
            "offgrid.battery_bank_capacity_kwh",
            Box::new(|c| c.offgrid.battery_bank_capacity_kwh = f64::NAN),
        ),
        (
            "offgrid.local_alerts.cabin_beacon_gpio_pin",
            Box::new(|c| c.offgrid.local_alerts.cabin_beacon_gpio_pin = 28),
        ),
        (
            "offgrid.backup.keep_last",
            Box::new(|c| c.offgrid.backup.keep_last = 0),
        ),
        (
            "offgrid.homestead.cistern_capacity_gallons",
            Box::new(|c| c.offgrid.homestead.cistern_capacity_gallons = -1.0),
        ),
    ];
    for (field, mutate) in cases {
        let mut cfg = AppConfig::default();
        mutate(&mut cfg);
        let err = validate_settings_bounds(&cfg)
            .expect_err(&format!("{field} out-of-range value must be rejected"));
        assert!(err.contains(field), "error should name {field}: {err}");
    }
}
#[test]
pub(super) fn settings_bounds_reject_bad_device_transport_and_tiers() {
    let mut cfg = AppConfig::sim_rig();
    if let TransportConfig::ModbusTcp { unit_id, .. } = &mut cfg.devices[0].transport {
        *unit_id = 248;
    }
    let err = validate_settings_bounds(&cfg).expect_err("unit_id 248 must be rejected");
    assert!(err.contains("unit_id"), "{err}");

    let mut cfg = AppConfig::default();
    cfg.offgrid.load_shedding.tiers.push(LoadShedTier {
        id: "t1".into(),
        name: "Tier 1".into(),
        priority: 100,
        shed_below_soc_pct: 20.0,
        restore_above_soc_pct: 40.0,
        min_dwell_seconds: 60,
        relay_kind: String::new(),
        endpoint: String::new(),
        estimated_watts: 500.0,
    });
    let err = validate_settings_bounds(&cfg).expect_err("tier priority 100 must be rejected");
    assert!(err.contains("priority"), "{err}");
}
/// Phase 2.1 drift test: container `#[serde(default)]` must make
/// `{}` deserialize to exactly `Default::default()` for every
/// config struct that has one — serde and `Default` can never
/// drift apart again.
#[test]
pub(super) fn serde_empty_object_matches_default_for_every_config_struct() {
    fn check<T>(name: &str)
    where
        T: Default + Serialize + serde::de::DeserializeOwned,
    {
        let from_empty: T = serde_json::from_value(serde_json::json!({}))
            .unwrap_or_else(|e| panic!("{name}: {{}} must deserialize: {e}"));
        assert_eq!(
            serde_json::to_value(&from_empty).unwrap(),
            serde_json::to_value(T::default()).unwrap(),
            "{name}: serde defaults drifted from Default"
        );
    }
    check::<AppConfig>("AppConfig");
    check::<ControlConfig>("ControlConfig");
    check::<MqttConfig>("MqttConfig");
    check::<RemoteConfig>("RemoteConfig");
    check::<TariffConfig>("TariffConfig");
    check::<ForecastConfig>("ForecastConfig");
    check::<ApplianceConfig>("ApplianceConfig");
    check::<SpotTariffPluginConfig>("SpotTariffPluginConfig");
    check::<SmartMeterPluginConfig>("SmartMeterPluginConfig");
    check::<EvChargerPluginConfig>("EvChargerPluginConfig");
    check::<OffGridConfig>("OffGridConfig");
    check::<GeneratorAgsConfig>("GeneratorAgsConfig");
    check::<VirtualCanBmsConfig>("VirtualCanBmsConfig");
    check::<LoadSheddingConfig>("LoadSheddingConfig");
    check::<OfflineBackupConfig>("OfflineBackupConfig");
    check::<DcShuntConfig>("DcShuntConfig");
    check::<HomesteadSensorsConfig>("HomesteadSensorsConfig");
    check::<LocalAlertingConfig>("LocalAlertingConfig");
    check::<HardwareGuardConfig>("HardwareGuardConfig");
    check::<PluginsConfig>("PluginsConfig");
}
