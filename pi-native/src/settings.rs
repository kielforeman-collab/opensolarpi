//! Settings draft engine for the native app.
//!
//! Mirrors `web/src/lib/components/Settings.svelte`: the same 14 sections,
//! the same field names/ranges, the same save endpoints
//! (PUT /api/v1/config for AppConfig sections, PUT /api/v1/offgrid/config
//! for Off-Grid sections, PUT /api/v1/plugins/config for Plugins), and
//! the same validation (device-id slug rule, required name/endpoint,
//! numeric ranges). The UI is a generic field editor driven by these
//! definitions instead of 14 hand-built forms.

use serde_json::Value;

#[derive(Clone, Copy)]
pub struct FieldDef {
    pub label: &'static str,
    pub path: &'static str,
    /// "text" | "num" | "bool"
    pub kind: &'static str,
    pub hint: &'static str,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// empty text means JSON null (nullable string fields)
    pub nullable: bool,
}

const fn t(label: &'static str, path: &'static str, hint: &'static str) -> FieldDef {
    FieldDef {
        label,
        path,
        kind: "text",
        hint,
        min: None,
        max: None,
        nullable: false,
    }
}
const fn tn(label: &'static str, path: &'static str, hint: &'static str) -> FieldDef {
    FieldDef {
        label,
        path,
        kind: "text",
        hint,
        min: None,
        max: None,
        nullable: true,
    }
}
const fn n(label: &'static str, path: &'static str, hint: &'static str) -> FieldDef {
    FieldDef {
        label,
        path,
        kind: "num",
        hint,
        min: None,
        max: None,
        nullable: false,
    }
}
const fn nr(
    label: &'static str,
    path: &'static str,
    hint: &'static str,
    min: f64,
    max: f64,
) -> FieldDef {
    FieldDef {
        label,
        path,
        kind: "num",
        hint,
        min: Some(min),
        max: Some(max),
        nullable: false,
    }
}
const fn b(label: &'static str, path: &'static str, hint: &'static str) -> FieldDef {
    FieldDef {
        label,
        path,
        kind: "bool",
        hint,
        min: None,
        max: None,
        nullable: false,
    }
}

pub const SECTION_TITLES: [&str; 14] = [
    "Site & Polling",
    "Devices",
    "Write Safety",
    "Generator (AGS)",
    "Battery & CAN-BMS",
    "Load Shedding",
    "Alerts",
    "Homestead & Hardware",
    "MQTT",
    "Plugins",
    "OTA & Appliance",
    "Profiles",
    "Appearance",
    "Security & 2FA",
];

pub fn section_note(section: usize) -> &'static str {
    match section {
        0 => "Site identity and polling. Tariff and forecast fields live here too (the web app edits them from Totals & Forecast); all save through the same PUT /api/v1/config call.",
        1 => "Devices from the daemon config. Add or edit a device, then press Save Devices. Transport is Modbus TCP by default; RTU fields appear when the transport type is serial.",
        2 => "Write Safety — the gate every write in this app respects. Turning read-only mode OFF or enabling unverified-register writes needs the acknowledgement tick below before Save enables (same two-step friction as the web).",
        3 => "Generator auto-start (AGS). Saved with PUT /api/v1/offgrid/config. AGS start/stop itself lives in Controls and always asks twice.",
        4 => "Battery bank capacity and CAN-BMS charge limits. Saved with PUT /api/v1/offgrid/config.",
        5 => "Load shedding tiers and dump loads. Saved with PUT /api/v1/offgrid/config. Each entry needs a name and a relay endpoint.",
        6 => "Alert channels (ntfy / gotify / telegram / discord / webhook) plus the local no-internet alert routes (LoRa, SMS modem, cabin beacon). Channels save with PUT /api/v1/config; local alerts with PUT /api/v1/offgrid/config.",
        7 => "Homestead sensors, hardware guard and scheduled backups. Saved with PUT /api/v1/offgrid/config.",
        8 => "MQTT broker and Home Assistant discovery. Blank password keeps the stored password (the server preserves the \"***\" sentinel). Saved with PUT /api/v1/config.",
        9 => "Ecosystem plugins — spot tariffs, smart meter, EV charger. The web Settings page shows these read-only and edits them from Ecosystem & Pi; this app edits them here with the same PUT /api/v1/plugins/config call. Blank token keeps the stored token.",
        10 => "OTA channel, manifest, watchdog and HDMI/appliance mode. Saved with PUT /api/v1/config. Key rotation is two-step; rollback needs a previous version installed.",
        11 => "Shipped hardware profiles (read-only) and custom profiles (Profile Studio). Deleting a custom profile removes the file; the daemon keeps using it until restart. Custom profiles can never be marked verified.",
        12 => "Display theme for the touchscreen. Saved on this device only.",
        13 => "Edge admin sign-in and two-factor sign-in. Read-only data stays public — only writes and settings need a sign-in. TOTP setup shows the secret as text (this display cannot render the QR code).",
        _ => "",
    }
}

/// Scalar fields for a section. Paths are relative to the section's draft
/// root: AppConfig for config sections, OffGridConfig for off-grid ones,
/// PluginsConfig for Plugins. Sections 1/5/6/11 also have list rows.
pub fn section_fields(section: usize) -> Vec<FieldDef> {
    match section {
        0 => vec![
            t("Site name", "site_name", ""),
            nr(
                "Timezone offset (hours)",
                "tz_offset_hours",
                "Range −12 to +14.",
                -12.0,
                14.0,
            ),
            nr(
                "Poll interval (ms)",
                "poll_interval_ms",
                "Range 500–30000.",
                500.0,
                30000.0,
            ),
            nr(
                "Storage flush interval (s)",
                "storage_flush_interval_s",
                "Range 5–300.",
                5.0,
                300.0,
            ),
            t("Tariff plan name", "tariff.plan_name", ""),
            t("Tariff currency", "tariff.currency", "e.g. USD, CAD, EUR."),
            n(
                "Default import rate (per kWh)",
                "tariff.default_import_rate_usd",
                "",
            ),
            n(
                "Default export rate (per kWh)",
                "tariff.default_export_rate_usd",
                "",
            ),
            n("Fixed daily charge", "tariff.fixed_daily_charge_usd", ""),
            t(
                "Net-metering mode",
                "tariff.nem_mode",
                "net_billing | net_metering1_to1 | zero_export",
            ),
            b("Forecast enabled", "forecast.enabled", ""),
            t(
                "Forecast provider",
                "forecast.provider",
                "open_meteo | solcast | clear_sky_offline",
            ),
            n("Forecast latitude", "forecast.latitude", ""),
            n("Forecast longitude", "forecast.longitude", ""),
            nr(
                "Forecast refresh (min)",
                "forecast.refresh_interval_min",
                "Range 5–1440.",
                5.0,
                1440.0,
            ),
        ],
        2 => {
            vec![
            b(
                "Read-only mode (ON = no hardware writes)",
                "read_only_mode",
                "The master gate. While ON, every write control in this app stays disabled.",
            ),
            b("Allow UI writes", "control.allow_ui_writes", ""),
            b("Allow REST writes", "control.allow_rest_writes", ""),
            b("Allow automation writes", "control.allow_automation_writes", ""),
            b(
                "Global dry-run (log writes, don't send them)",
                "control.global_dry_run",
                "",
            ),
            nr(
                "Daily write cap per device",
                "control.default_daily_write_cap",
                "Server clamps 1–500. EEPROM wear guard.",
                1.0,
                500.0,
            ),
            b(
                "Allow unverified register writes",
                "control.allow_unverified_register_writes",
                "Only for maps bench-tested against your hardware. Needs the acknowledgement tick.",
            ),
        ]
        }
        3 => vec![
            b("AGS enabled", "ags.enabled", ""),
            t(
                "Relay mode",
                "ags.relay_mode",
                "inverter_dry_contact | gpio_pin | shelly_relay | dry_run",
            ),
            t(
                "Relay target",
                "ags.relay_target",
                "GPIO pin, Shelly URL, or dry-run label.",
            ),
            nr(
                "Start below SoC %",
                "ags.start_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Stop above SoC %",
                "ags.stop_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Emergency SoC %",
                "ags.emergency_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Start voltage (V)", "ags.start_voltage_v", ""),
            n("Overload assist (W)", "ags.overload_assist_w", ""),
            n("Overload dwell (s)", "ags.overload_dwell_s", ""),
            nr(
                "Quiet hours start (0–23)",
                "ags.quiet_hours_start",
                "",
                0.0,
                23.0,
            ),
            nr(
                "Quiet hours end (0–23)",
                "ags.quiet_hours_end",
                "",
                0.0,
                23.0,
            ),
            n("Warmup (s)", "ags.warmup_seconds", ""),
            n("Cooldown (s)", "ags.cooldown_seconds", ""),
            b("Exercise enabled", "ags.exercise_enabled", ""),
            nr(
                "Exercise every (days)",
                "ags.exercise_interval_days",
                "Min 1.",
                1.0,
                365.0,
            ),
            nr(
                "Exercise duration (min)",
                "ags.exercise_duration_min",
                "Min 1.",
                1.0,
                600.0,
            ),
            n("Rated power (kW)", "ags.rated_kw", ""),
            n(
                "Fuel rate at full load (per hour)",
                "ags.fuel_rate_full_load_per_hr",
                "",
            ),
            n("Fuel price (per unit)", "ags.fuel_price_per_unit", ""),
            t("Fuel unit", "ags.fuel_unit", "e.g. L, gal."),
            n(
                "Oil change interval (hours)",
                "ags.oil_change_interval_hours",
                "",
            ),
            nr(
                "Max run (minutes)",
                "ags.max_run_minutes",
                "Min 30.",
                30.0,
                100000.0,
            ),
            nr(
                "Min fuel cutoff %",
                "ags.min_fuel_cutoff_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Max temp cutoff (°C)", "ags.max_temp_cutoff_c", ""),
        ],
        4 => vec![
            n(
                "Battery bank capacity (kWh)",
                "battery_bank_capacity_kwh",
                "",
            ),
            nr(
                "Autonomy reserve SoC %",
                "autonomy_reserve_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            b("CAN-BMS enabled", "can_bms.enabled", ""),
            t("CAN interface", "can_bms.interface", "e.g. can0."),
            t(
                "CAN protocol",
                "can_bms.protocol",
                "pylontech_can | luxpower_can",
            ),
            n(
                "Target charge voltage (V)",
                "can_bms.target_charge_voltage_v",
                "",
            ),
            n("Max charge current (A)", "can_bms.max_charge_current_a", ""),
            n(
                "Max discharge current (A)",
                "can_bms.max_discharge_current_a",
                "",
            ),
            n("Cell taper start (mV)", "can_bms.cell_taper_start_mv", ""),
            n("Cell hard cutoff (mV)", "can_bms.cell_hard_cutoff_mv", ""),
            n(
                "Cold charge cutoff (°C)",
                "can_bms.cold_charge_cutoff_c",
                "",
            ),
            n("Heater on (°C)", "can_bms.heater_on_c", ""),
            n("Heater off (°C)", "can_bms.heater_off_c", ""),
            tn(
                "Heater relay endpoint",
                "can_bms.heater_relay_endpoint",
                "Blank = none. e.g. http://192.168.1.x/relay/0",
            ),
        ],
        5 => vec![
            b("Load shedding enabled", "load_shedding.enabled", ""),
            n(
                "Split-phase max imbalance (W)",
                "load_shedding.split_phase_max_imbalance_w",
                "",
            ),
            n("Leg overload (W)", "load_shedding.leg_overload_w", ""),
        ],
        6 => vec![
            b(
                "Meshtastic / LoRa enabled",
                "local_alerts.meshtastic_enabled",
                "",
            ),
            t(
                "Meshtastic endpoint",
                "local_alerts.meshtastic_endpoint",
                "",
            ),
            nr(
                "Meshtastic channel",
                "local_alerts.meshtastic_channel",
                "Range 0–255.",
                0.0,
                255.0,
            ),
            b(
                "USB GSM SMS modem enabled",
                "local_alerts.sms_modem_enabled",
                "",
            ),
            t("SMS modem port", "local_alerts.sms_modem_port", ""),
            tn(
                "SMS recipient (E.164)",
                "local_alerts.sms_recipient_e164",
                "e.g. +16041234567",
            ),
            b(
                "Cabin beacon / buzzer enabled",
                "local_alerts.cabin_beacon_enabled",
                "",
            ),
            nr(
                "Cabin beacon GPIO pin",
                "local_alerts.cabin_beacon_gpio_pin",
                "Range 0–27.",
                0.0,
                27.0,
            ),
        ],
        7 => vec![
            b("Homestead sensors enabled", "homestead.enabled", ""),
            tn(
                "Cistern endpoint",
                "homestead.cistern_endpoint",
                "e.g. http://esphome.local/sensor/cistern_pct",
            ),
            n(
                "Cistern capacity (gallons)",
                "homestead.cistern_capacity_gallons",
                "",
            ),
            nr(
                "Cistern stop-pump %",
                "homestead.cistern_stop_pump_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Cistern low-alert %",
                "homestead.cistern_low_alert_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            tn("Fuel tank endpoint", "homestead.fuel_tank_endpoint", ""),
            t(
                "Fuel tank type",
                "homestead.fuel_tank_type",
                "e.g. diesel, propane.",
            ),
            n(
                "Fuel tank capacity (units)",
                "homestead.fuel_tank_capacity_units",
                "",
            ),
            nr(
                "Fuel tank low-alert %",
                "homestead.fuel_tank_low_alert_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            tn(
                "Battery-room 1-Wire path",
                "homestead.battery_room_w1_path",
                "e.g. /sys/bus/w1/devices/28-…/w1_slave",
            ),
            tn("Barometer endpoint", "homestead.barometer_endpoint", ""),
            b(
                "SocketCAN TX enabled",
                "hardware_guard.socketcan_tx_enabled",
                "",
            ),
            b(
                "Hardware watchdog enabled",
                "hardware_guard.watchdog_enabled",
                "",
            ),
            nr(
                "Watchdog timeout (s)",
                "hardware_guard.watchdog_timeout_seconds",
                "Min 5.",
                5.0,
                3600.0,
            ),
            b(
                "Low-voltage safe shutdown enabled",
                "hardware_guard.low_voltage_shutdown_enabled",
                "",
            ),
            n(
                "Critical shutdown voltage (V)",
                "hardware_guard.critical_shutdown_voltage_v",
                "",
            ),
            n(
                "Shutdown dwell (s)",
                "hardware_guard.shutdown_dwell_seconds",
                "",
            ),
            b("Scheduled backups enabled", "backup.enabled", ""),
            tn(
                "Backup target dir",
                "backup.target_dir",
                "e.g. /mnt/usb-backup",
            ),
            nr(
                "Keep last (count)",
                "backup.keep_last",
                "Min 1.",
                1.0,
                100.0,
            ),
            nr(
                "Backup interval (hours)",
                "backup.interval_hours",
                "Min 1.",
                1.0,
                720.0,
            ),
        ],
        8 => vec![
            b("MQTT enabled", "mqtt.enabled", ""),
            t("MQTT host", "mqtt.host", ""),
            nr("MQTT port", "mqtt.port", "Range 1–65535.", 1.0, 65535.0),
            tn("MQTT username", "mqtt.username", ""),
            FieldDef {
                label: "MQTT password",
                path: "mqtt.password",
                kind: "password",
                hint: "Blank keeps the stored password.",
                min: None,
                max: None,
                nullable: false,
            },
            t("Topic prefix", "mqtt.topic_prefix", ""),
            b("Home Assistant discovery", "mqtt.ha_discovery", ""),
            b(
                "Allow /set writes via MQTT",
                "mqtt.allow_setting_writes",
                "",
            ),
        ],
        9 => vec![
            b("Spot tariffs enabled", "spot_tariff.enabled", ""),
            t(
                "Spot provider",
                "spot_tariff.provider",
                "nord_pool | epex_spot | octopus_agile | amber_electric",
            ),
            t("Spot zone", "spot_tariff.zone", ""),
            t("Spot currency", "spot_tariff.currency", ""),
            n(
                "Spot surcharge (per kWh)",
                "spot_tariff.surcharge_per_kwh",
                "",
            ),
            FieldDef {
                label: "Spot API token",
                path: "spot_tariff.api_token",
                kind: "password",
                hint: "Blank keeps the stored token.",
                min: None,
                max: None,
                nullable: true,
            },
            b("Smart meter enabled", "smart_meter.enabled", ""),
            t(
                "Smart meter kind",
                "smart_meter.kind",
                "shelly_pro3_em | shelly_em | emporia_vue",
            ),
            t("Smart meter endpoint", "smart_meter.endpoint", ""),
            FieldDef {
                label: "Smart meter API token",
                path: "smart_meter.api_token",
                kind: "password",
                hint: "Blank keeps the stored token.",
                min: None,
                max: None,
                nullable: true,
            },
            b("EV charger enabled", "ev_charger.enabled", ""),
            t(
                "EV charger kind",
                "ev_charger.kind",
                "open_evse | ocpp16j | v2c_trydan",
            ),
            t("EV charger endpoint", "ev_charger.endpoint", ""),
            b("EV excess-solar mode", "ev_charger.excess_solar_mode", ""),
            nr(
                "EV min battery SoC %",
                "ev_charger.min_battery_soc_pct",
                "Range 10–100.",
                10.0,
                100.0,
            ),
            nr(
                "EV min charge amps",
                "ev_charger.min_charge_amps",
                "Range 6–48.",
                6.0,
                48.0,
            ),
            nr(
                "EV max charge amps",
                "ev_charger.max_charge_amps",
                "Range 6–48.",
                6.0,
                48.0,
            ),
            nr(
                "EV line voltage (V)",
                "ev_charger.line_voltage_v",
                "Range 120–480.",
                120.0,
                480.0,
            ),
            n("EV export buffer (W)", "ev_charger.export_buffer_w", ""),
        ],
        10 => vec![
            t("OTA channel", "appliance.ota_channel", ""),
            t("OTA manifest URL", "appliance.ota_manifest_url", ""),
            nr(
                "OTA watchdog (s)",
                "appliance.ota_watchdog_seconds",
                "Range 15–600.",
                15.0,
                600.0,
            ),
            t(
                "HDMI mode",
                "appliance.hdmi_mode",
                "disabled | console | kiosk",
            ),
            t("SoftAP SSID prefix", "appliance.softap_ssid_prefix", ""),
            b(
                "BLE onboarding enabled",
                "appliance.ble_onboarding_enabled",
                "",
            ),
        ],
        _ => vec![],
    }
}

pub fn device_fields(transport_type: &str) -> Vec<FieldDef> {
    let mut f = vec![
        t("Device id (slug, no spaces/slashes)", "id", ""),
        t("Name", "name", ""),
        t("Profile id", "profile_id", "e.g. ruixu_rx12k_saj_h2"),
        b("Enabled", "enabled", ""),
        b("Allow writes to this device", "allow_writes", ""),
        t(
            "Transport type",
            "transport.type",
            "modbus_tcp | rtu_over_tcp | modbus_rtu | passive_rs485",
        ),
    ];
    match transport_type {
        "modbus_rtu" | "passive_rs485" => {
            f.push(t(
                "Serial port",
                "transport.port",
                "e.g. /dev/serial/by-id/…",
            ));
            f.push(nr("Baud rate", "transport.baud_rate", "", 300.0, 115200.0));
            f.push(nr(
                "Unit id",
                "transport.unit_id",
                "Range 1–247.",
                1.0,
                247.0,
            ));
        }
        _ => {
            f.push(t("Host", "transport.host", ""));
            f.push(nr("Port", "transport.port", "", 1.0, 65535.0));
            f.push(nr(
                "Unit id",
                "transport.unit_id",
                "Range 1–247.",
                1.0,
                247.0,
            ));
        }
    }
    f
}

pub fn channel_fields() -> Vec<FieldDef> {
    vec![
        t("Channel name", "name", ""),
        t(
            "Kind",
            "kind",
            "ntfy | gotify | telegram | discord | webhook",
        ),
        t(
            "Endpoint",
            "endpoint",
            "e.g. https://ntfy.sh/opensolarpi-alerts",
        ),
        FieldDef {
            label: "Token / secret",
            path: "token_or_secret",
            kind: "password",
            hint: "Blank keeps the stored token.",
            min: None,
            max: None,
            nullable: true,
        },
        b("Enabled", "enabled", ""),
    ]
}

pub fn tier_fields(is_dump: bool) -> Vec<FieldDef> {
    if is_dump {
        vec![
            t("Name", "name", ""),
            nr(
                "Enable above SoC %",
                "enable_above_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Disable below SoC %",
                "disable_below_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Min surplus (W)", "min_surplus_w", ""),
            n("Min dwell (s)", "min_dwell_seconds", ""),
            t("Relay kind", "relay_kind", "e.g. shelly_gen2"),
            t("Endpoint", "endpoint", "Relay URL, e.g. http://192.168.1.x"),
            n("Estimated watts", "estimated_watts", ""),
        ]
    } else {
        vec![
            t("Name", "name", ""),
            nr("Priority", "priority", "Min 1.", 1.0, 99.0),
            nr(
                "Shed below SoC %",
                "shed_below_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            nr(
                "Restore above SoC %",
                "restore_above_soc_pct",
                "Range 0–100.",
                0.0,
                100.0,
            ),
            n("Min dwell (s)", "min_dwell_seconds", ""),
            t("Relay kind", "relay_kind", "e.g. shelly_gen2"),
            t("Endpoint", "endpoint", "Relay URL, e.g. http://192.168.1.x"),
            n("Estimated watts", "estimated_watts", ""),
        ]
    }
}

/// JSON path helpers ("a.b.c" segments).
pub fn json_get<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in path.split('.') {
        cur = cur.get(seg)?;
    }
    Some(cur)
}

pub fn json_set(v: &mut Value, path: &str, val: Value) {
    let mut segs: Vec<&str> = path.split('.').collect();
    if let Some(last) = segs.pop() {
        let mut cur = v;
        for seg in segs {
            if !cur.get(seg).map(|x| x.is_object()).unwrap_or(false) {
                if let Some(o) = cur.as_object_mut() {
                    o.insert(seg.to_string(), Value::Object(Default::default()));
                }
            }
            cur = cur.get_mut(seg).unwrap();
        }
        if let Some(o) = cur.as_object_mut() {
            o.insert(last.to_string(), val);
        }
    }
}

pub fn fmt_value(v: Option<&Value>, kind: &str) -> String {
    // Password/token fields never show the stored value.
    if kind == "password" {
        return String::new();
    }
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 {
                    format!("{}", f as i64)
                } else {
                    format!("{f}")
                }
            }
        }
        Some(Value::String(s)) => {
            if s == "***" {
                String::new()
            } else {
                s.clone()
            }
        }
        Some(other) => other.to_string(),
    }
}

/// Parse edited text back into JSON. Empty text is null for nullable
/// fields, "" for plain text fields, 0/false otherwise.
pub fn parse_value(def: &FieldDef, text: &str) -> Value {
    let text = text.trim();
    match def.kind {
        "bool" => Value::Bool(text.eq_ignore_ascii_case("true") || text == "1"),
        "num" => {
            let mut f: f64 = text.parse().unwrap_or(0.0);
            if let Some(min) = def.min {
                if f < min {
                    f = min;
                }
            }
            if let Some(max) = def.max {
                if f > max {
                    f = max;
                }
            }
            if f.fract() == 0.0 && f.abs() < 9e15 {
                Value::from(f as i64)
            } else {
                Value::from(f)
            }
        }
        "password" => {
            if text.is_empty() {
                // Sentinel: the server preserves the stored secret.
                Value::String("***".to_string())
            } else {
                Value::String(text.to_string())
            }
        }
        _ => {
            if text.is_empty() && def.nullable {
                Value::Null
            } else {
                Value::String(text.to_string())
            }
        }
    }
}

/// Validate an item the way web Settings.svelte does on commit.
pub fn validate_device(d: &Value, is_new: bool, siblings: &[Value]) -> Result<(), String> {
    let id = d.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let profile = d
        .get("profile_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if id.is_empty() || name.is_empty() || profile.is_empty() {
        return Err("Device needs an id, a name, and a profile.".into());
    }
    if id.contains(char::is_whitespace) || id.contains('/') || id.contains("..") {
        return Err("Device id must be a plain slug with no spaces, slashes, or \"..\".".into());
    }
    if is_new
        && siblings
            .iter()
            .any(|s| s.get("id").and_then(|v| v.as_str()) == Some(id))
    {
        return Err(format!("A device with id \"{id}\" already exists."));
    }
    Ok(())
}

pub fn validate_channel(c: &Value) -> Result<(), String> {
    let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let ep = c
        .get("endpoint")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() || ep.is_empty() {
        return Err("Alert channel needs a name and an endpoint.".into());
    }
    Ok(())
}

pub fn validate_tier(t: &Value) -> Result<(), String> {
    let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    let ep = t
        .get("endpoint")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if name.is_empty() || ep.is_empty() {
        return Err("Load entry needs a name and a relay endpoint.".into());
    }
    Ok(())
}
