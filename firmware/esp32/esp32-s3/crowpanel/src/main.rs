//! OpenSolarPi ESP32 light monitor — CrowPanel variant.
//!
//! Clean-room best-practices UI for the Elecrow CrowPanel 7.0
//! (ESP32-S3, 800x480 RGB) — direct framebuffer drawing, no Slint, no
//! LVGL, no Python. Separate binary from the slint/agc builds (`crowpanel`):
//! own crate, own `Cargo.toml`, own `.bin`. The only shared code is the
//! model crate (state, sample data, CRC, touch transitions).
//!
//! First flash shows live data (Phase 4): the firmware boots into an
//! empty state (`SystemState::empty`, `demo_mode` false) and the Modbus
//! gateway polls the inverter and the BMS master on the shared bus
//! from its own thread (Phase 2.3 — a dead bus's 500 ms timeout used
//! to freeze touch in the main loop), publishing through a
//! double-buffered snapshot channel (`open-solar-esp32-common-net`) —
//! readings the gateway cannot decode yet stay stale ("—"), never
//! sample numbers. The old demo ticker is gone from firmware; the host
//! build still renders the sample day for visual regression checks.
//!
//! Touch is ENABLED (GT911 on I2C0, SDA GPIO19 / SCL GPIO20, 0x5D with
//! 0x14 fallback — Elecrow wiki, accepted by Kiel but still
//! hardware-unverified against the real unit's strapping). If the probe
//! finds no device at either address, touch falls back to disabled and
//! the UI renders with taps doing nothing. The UI loop owns all UI
//! state; the poll thread only publishes snapshots into the
//! double-buffer, so the slint tap deadlock cannot occur here.
//!
//! Generator Start/Stop lives ONLY on the Generator screen and stays
//! LOCKED (gen_locked) until a live Modbus link is verified — the button
//! renders disabled with a "LOCKED - NO LIVE LINK" note, and taps on it
//! do nothing. There is no write path in this crate at all.
//!
//! Networking (Dec 12, Kiel): Wi-Fi station only (common::wifi — joins
//! the house LAN as a client, no access-point mode), MQTT telemetry
//! publishing (common::mqtt) and OTA check/install (common::ota),
//! configured on the drawer's NETWORK screen (WIFI | MQTT | UPDATE
//! tabs + keyboard, `network.rs`) and persisted to NVS namespace
//! `osp32` via common::netsettings. The network threads share
//! settings/telemetry with this single-threaded loop through
//! `Arc<Mutex<..>>` snapshots the loop refreshes; statuses mirror
//! back into the state on the 1 s tick. UNVERIFIED on hardware.

#[cfg(all(target_os = "espidf", not(feature = "panel-480x320")))]
mod display;
#[cfg(all(target_os = "espidf", feature = "panel-480x320"))]
mod display_small;
mod fb;
mod font;
mod modbus;
mod network;
mod screens;
mod screens_small;
mod theme;

#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

#[cfg(target_os = "espidf")]
use open_solar_esp32_common::cpu::{CpuMeter, CpuTemp};
// Demo reshaping on brand cycle compiles everywhere (demo_mode is
// never set on firmware, so sample numbers never show there); the
// host render main also uses it for the sample day. Matches AGC.
use open_solar_esp32_common::demo;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::gateway::{
    shared_baud_switch, Gateway, GatewayView, PollPlan, StepOutcome,
};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::inverters::ruixu;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::mqtt::{self, MqttSettings, MqttStatus, Telemetry};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::netsettings;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::ota::{self as ota_client, OtaHandle};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::scanner::{self, ScanConfig, ScanTarget};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::wifi::{self, WifiCreds, WifiStatus};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common_net::{GatewaySnapshot, PollChannel};
#[cfg(target_os = "espidf")]
use std::sync::{Arc, Mutex};
// Host render main doesn't drive selection; the ESP main does.
#[cfg_attr(not(target_os = "espidf"), allow(unused_imports))]
use open_solar_esp32_common::selection::{self, BrandSelection};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::touch::{Gt911Config, Touch, TOUCH_ADDR, TOUCH_ADDR_ALT};
use open_solar_esp32_model as m;

#[cfg(all(target_os = "espidf", not(feature = "panel-480x320")))]
use crate::display::Display;
#[cfg(all(target_os = "espidf", feature = "panel-480x320"))]
use crate::display_small::Display;
use crate::fb::Fb;
#[cfg(not(feature = "panel-480x320"))]
use crate::screens::render;
#[cfg(target_os = "espidf")]
use crate::screens::Action;
#[cfg(all(target_os = "espidf", not(feature = "panel-480x320")))]
use crate::screens::{hit_at, Layout};
use crate::screens::{CrowScreen, Ui};
#[cfg(feature = "panel-480x320")]
use crate::screens_small::render;
#[cfg(all(target_os = "espidf", feature = "panel-480x320"))]
use crate::screens_small::{hit_at, LayoutSmall as Layout};
use crate::theme::Theme;

/// Shared snapshots + handles the network threads read. The loop
/// refreshes the settings mutexes whenever the Network screen saves,
/// and the telemetry mutex on the 1 s tick; the Wi-Fi/MQTT threads
/// only ever lock-copy-unlock, so they cannot stall the UI.
#[cfg(target_os = "espidf")]
struct NetIo {
    wifi_cfg: Arc<Mutex<WifiCreds>>,
    mqtt_cfg: Arc<Mutex<MqttSettings>>,
    ota: OtaHandle,
}

/// Apply one tap action. Returns true if the visible screen changed.
/// ESP only (the host build renders, it does not take taps). Network
/// actions route through the pure editor logic in `network.rs`; this
/// function performs the side effects its outcome flags ask for
/// (NVS saves, shared-settings refresh, OTA thread requests).
#[cfg(target_os = "espidf")]
fn apply_action(
    action: Action,
    state: &mut m::SystemState,
    ui: &mut Ui,
    nvs: &Option<esp_idf_svc::nvs::EspDefaultNvs>,
    net: &NetIo,
) -> bool {
    match action {
        Action::OpenDrawer => {
            ui.drawer_open = true;
            true
        }
        Action::CloseDrawer => {
            ui.drawer_open = false;
            true
        }
        Action::Goto(sc) => {
            ui.screen = sc;
            ui.drawer_open = false;
            true
        }
        Action::BatteryPagePrev => {
            if ui.battery_page == 1 {
                ui.battery_page = 0;
                true
            } else {
                false
            }
        }
        Action::BatteryPageNext => {
            if ui.battery_page == 0 {
                ui.battery_page = 1;
                true
            } else {
                false
            }
        }
        Action::DetailPrev => {
            if ui.detail_page > 0 {
                ui.detail_page -= 1;
                true
            } else {
                false
            }
        }
        Action::DetailNext => {
            ui.detail_page = ui.detail_page.saturating_add(1);
            true
        }
        Action::ThemeLight => {
            if ui.theme != Theme::EInk {
                ui.theme = Theme::Light;
                true
            } else {
                false
            }
        }
        Action::ThemeDark => {
            if ui.theme != Theme::EInk {
                ui.theme = Theme::Dark;
                true
            } else {
                false
            }
        }
        Action::GenStart | Action::GenStop => {
            // No hardware control exists yet (Phase 3, verified register
            // map). This only ever fires when gen_locked is false, which
            // cannot happen in this build — log and do nothing.
            let _ = state;
            log::warn!("crowpanel: generator control requested but no live link — ignoring");
            false
        }
        Action::GenLocked => false,
        Action::CycleInverter => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_inverter(1);
            state.inverter_brand = sel.inverter.to_string();
            // Demo follows the pick (Dec 13); live reselects gateway.
            if state.demo_mode {
                demo::apply_demo_selection(state, &sel);
            }
            true
        }
        Action::CycleBattery => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_battery(1);
            state.battery_brand = sel.battery.to_string();
            if state.demo_mode {
                demo::apply_demo_selection(state, &sel);
            }
            true
        }
        Action::NetTab(_)
        | Action::WifiToggle
        | Action::WifiField(_)
        | Action::MqttToggle
        | Action::MqttField(_)
        | Action::OtaHostField
        | Action::OtaCheck
        | Action::OtaInstall
        | Action::Key(_)
        | Action::KeyShift
        | Action::KeySymbols
        | Action::KeyDone
        | Action::KeyCancel
        | Action::KeyNext
        | Action::ToggleShowPass => {
            let out = network::apply_net_action(action, state, ui);
            if out.save_wifi {
                let creds = netsettings::wifi_creds_from_state(state);
                if let Some(n) = nvs {
                    netsettings::save_wifi(n, &creds);
                }
                *net.wifi_cfg.lock().unwrap() = creds;
                log::info!(
                    "wifi: settings saved (enabled={}, ssid set={})",
                    state.wifi.enabled,
                    !state.wifi.ssid.is_empty()
                );
            }
            if out.save_mqtt {
                let settings = netsettings::mqtt_settings_from_state(state);
                if let Some(n) = nvs {
                    netsettings::save_mqtt(n, &settings);
                }
                *net.mqtt_cfg.lock().unwrap() = settings;
                log::info!("mqtt: settings saved (enabled={})", state.mqtt.enabled);
            }
            if out.save_ota {
                if let Some(n) = nvs {
                    netsettings::save_ota_host(n, &state.ota.host);
                }
            }
            if out.ota_host_changed {
                net.ota.reset(&state.ota.host);
            }
            if out.ota_check {
                state.ota.status = net.ota.request_check(&state.ota.host);
            }
            if out.ota_install {
                state.ota.status = net.ota.request_install(&state.ota.host);
            }
            if out.ota_check || out.ota_install || out.ota_host_changed {
                let (status, available) = net.ota.snapshot();
                state.ota.status = status;
                state.ota.available_version = available;
            }
            out.changed
        }
    }
}

/// Load the persisted brand selection (NVS namespace "osp32", the
/// same one slint uses; default ruixu/ruixu). Returns the selection
/// and the open NVS handle for saving changes, if NVS came up.
#[cfg(target_os = "espidf")]
fn load_selection() -> (BrandSelection, Option<esp_idf_svc::nvs::EspDefaultNvs>) {
    use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs};
    let nvs = EspDefaultNvsPartition::take()
        .and_then(|part| EspNvs::new(part, "osp32", true))
        .ok();
    let mut buf = [0u8; 32];
    let (inv, batt) = match &nvs {
        Some(n) => (
            n.get_str(selection::NVS_KEY_INVERTER, &mut buf)
                .ok()
                .flatten()
                .map(|v| v.to_string()),
            n.get_str(selection::NVS_KEY_BATTERY, &mut buf)
                .ok()
                .flatten()
                .map(|v| v.to_string()),
        ),
        None => (None, None),
    };
    (
        BrandSelection::from_keys(inv.as_deref(), batt.as_deref()),
        nvs,
    )
}

#[cfg(target_os = "espidf")]
fn save_selection(nvs: &Option<esp_idf_svc::nvs::EspDefaultNvs>, sel: &BrandSelection) {
    if let Some(n) = nvs {
        let _ = n.set_str(selection::NVS_KEY_INVERTER, sel.inverter);
        let _ = n.set_str(selection::NVS_KEY_BATTERY, sel.battery);
    }
}

#[cfg(target_os = "espidf")]
fn main() -> anyhow::Result<()> {
    use esp_idf_svc::log::EspLogger;
    use esp_idf_svc::sys::link_patches;

    link_patches();
    EspLogger::initialize_default();
    log::info!("crowpanel: OpenSolarPi ESP32 CrowPanel variant starting");

    let peripherals = esp_idf_svc::hal::peripherals::Peripherals::take()?;
    #[cfg(not(feature = "panel-480x320"))]
    let mut display = match Display::new(peripherals.pins.gpio2.into()) {
        Ok(d) => Some(d),
        Err(e) => {
            // Headless is not fatal: keep ticking (and logging) so the
            // failure is visible instead of a silent hang.
            log::error!(
                "crowpanel: display init failed ({:?}) — running headless",
                e
            );
            None
        }
    };

    // 480x320 small panel: SPI ILI9488-class driver, UNVERIFIED
    // pinout (SCLK 12 / MOSI 11 / CS 10 / DC 9 / RST 8 / BL 2) —
    // no board SKU named yet, see display_small.rs + PLAN.md.
    #[cfg(feature = "panel-480x320")]
    let mut display = match Display::new(
        peripherals.spi2,
        peripherals.pins.gpio12.into(),
        peripherals.pins.gpio11.into(),
        peripherals.pins.gpio10.into(),
        peripherals.pins.gpio9.into(),
        peripherals.pins.gpio8.into(),
        peripherals.pins.gpio2.into(),
    ) {
        Ok(d) => Some(d),
        Err(e) => {
            log::error!(
                "smallpanel: display init failed ({:?}) — running headless",
                e
            );
            None
        }
    };

    // One full RGB565 frame in PSRAM (800x480 = 768 KB; 480x320 =
    // 300 KB on the small panel).
    #[cfg(not(feature = "panel-480x320"))]
    let mut fb = Fb::new_sized(crate::display::PANEL_W, crate::display::PANEL_H);
    #[cfg(feature = "panel-480x320")]
    let mut fb = Fb::new_sized(crate::display_small::PANEL_W, crate::display_small::PANEL_H);
    #[cfg(not(feature = "panel-480x320"))]
    let lay = Layout::for_800x480();
    #[cfg(feature = "panel-480x320")]
    let lay = Layout::for_480x320();
    log::info!(
        "crowpanel: framebuffer {} KB in {}",
        fb.buf.len() * 2 / 1024,
        if fb.buf.as_ptr() as usize >= 0x3C00_0000 {
            "PSRAM"
        } else {
            "internal RAM"
        }
    );

    // OTA rollback confirm (OTA.md): display init was attempted and
    // the framebuffer is up, so this boot demonstrably works — confirm
    // the running image, cancelling bootloader rollback for a freshly
    // OTA-installed image (harmless on a factory/USB image). This
    // stays HERE, before any networking: a Wi-Fi join must never gate
    // rollback confirmation (a bad network config would roll back a
    // good image).
    match open_solar_esp32_common::ota::mark_running_valid() {
        Ok(()) => log::info!("ota: running image confirmed (rollback cancelled)"),
        Err(e) => log::warn!("{e}"),
    }

    let mut state = m::SystemState::empty();
    let mut meter = CpuMeter::new();
    let mut temp = CpuTemp::new();
    // Touch (GT911 on I2C0, SDA GPIO19 / SCL GPIO20, 0x5D with 0x14
    // fallback — Elecrow wiki, hardware-unverified). If init or the
    // probe fails, log and continue with touch disabled; never panic.
    let mut touch = match Touch::new(
        peripherals.i2c0,
        peripherals.pins.gpio19.into(),
        peripherals.pins.gpio20.into(),
        // GT911 wiring (Elecrow wiki, hardware-unverified). The touch
        // IC's coordinate range is the panel size, 800x480.
        Gt911Config {
            addr: TOUCH_ADDR,
            addr_alt: TOUCH_ADDR_ALT,
            // GT911 assumed on the small panel too (FT6236-class is
            // the other common option) — UNVERIFIED, see PLAN.md.
            #[cfg(not(feature = "panel-480x320"))]
            touch_w: 800.0,
            #[cfg(feature = "panel-480x320")]
            touch_w: 480.0,
            #[cfg(not(feature = "panel-480x320"))]
            touch_h: 480.0,
            #[cfg(feature = "panel-480x320")]
            touch_h: 320.0,
            #[cfg(not(feature = "panel-480x320"))]
            display_w: 800.0,
            #[cfg(feature = "panel-480x320")]
            display_w: 480.0,
            #[cfg(not(feature = "panel-480x320"))]
            display_h: 480.0,
            #[cfg(feature = "panel-480x320")]
            display_h: 320.0,
        },
    ) {
        Ok(t) => t,
        Err(e) => {
            log::error!(
                "touch: init failed ({:?}) — continuing with touch disabled",
                e
            );
            Touch::disabled()
        }
    };
    // --- Gateway poll plan (Phase 4, live mode). The inverter and the
    // --- BMS master share one bus, so their RTU settings must agree —
    // --- a conflict means they cannot share these wires at all.
    // --- Installed brands from settings (NVS, default ruixu/ruixu).
    // --- Plan first: the bus is created at the plan's agreed baud.
    let (sel, nvs) = load_selection();
    state.inverter_brand = sel.inverter.to_string();
    state.battery_brand = sel.battery.to_string();
    // Network settings (Wi-Fi / MQTT / OTA daemon host) from the same
    // NVS namespace, through the shared loaders every variant uses.
    // Defaults are all-off/empty: an unconfigured panel makes no
    // connection attempts.
    if let Some(n) = &nvs {
        netsettings::apply_wifi_to_state(&netsettings::load_wifi(n), &mut state);
        netsettings::apply_mqtt_to_state(&netsettings::load_mqtt(n), &mut state);
        netsettings::apply_ota_host_to_state(&netsettings::load_ota_host(n), &mut state);
    }
    log::info!(
        "network: wifi enabled={} ssid set={}, mqtt enabled={}, ota host set={}",
        state.wifi.enabled,
        !state.wifi.ssid.is_empty(),
        state.mqtt.enabled,
        !state.ota.host.is_empty()
    );
    log::info!(
        "modbus: brands inverter={} battery={}",
        sel.inverter,
        sel.battery
    );
    let plan = PollPlan::for_selection(&sel, ruixu::SLAVE_ID, modbus::SLAVE_BMS);
    if plan.shared_bus_conflict {
        log::warn!("modbus: inverter/pack RTU settings conflict — the two devices cannot share one bus; use the second bus (UART2) fallback");
    }
    // On conflict no baud satisfies both: start at the default and
    // stay there until the selection agrees (logged above).
    let bus_baud = plan.shared_baud().unwrap_or(modbus::BUS_BAUD);
    // Modbus shared bus (UART1, TX 43 / RX 44, DE 38 if the module needs
    // one). Read-only: the gateway polls it in the loop below. A bus
    // that answers nothing leaves the UI on stale ("—") readings.
    log::info!("modbus: UART1 TX/RX/DE GPIO 43/44/38 @ {} baud", bus_baud);
    let mut bus = match modbus::SharedBus::new(
        peripherals.uart1,
        peripherals.pins.gpio43.into(),
        peripherals.pins.gpio44.into(),
        Some(peripherals.pins.gpio38.into()),
        bus_baud,
    ) {
        Ok(b) => Some(b),
        Err(e) => {
            log::error!("modbus: UART1 init failed ({:?}) — no live data", e);
            None
        }
    };

    // --- Networking threads (Wi-Fi STA / MQTT / OTA). Settings and
    // --- telemetry cross to the threads as Arc<Mutex<..>> snapshots
    // --- this loop refreshes; statuses mirror back on the 1 s tick.
    // --- Spawn failures log and leave the panel fully usable offline.
    let net = NetIo {
        wifi_cfg: Arc::new(Mutex::new(netsettings::wifi_creds_from_state(&state))),
        mqtt_cfg: Arc::new(Mutex::new(netsettings::mqtt_settings_from_state(&state))),
        ota: OtaHandle::new(),
    };
    net.ota.reset(&state.ota.host);
    {
        let (status, available) = net.ota.snapshot();
        state.ota.status = status;
        state.ota.available_version = available;
    }
    let wifi_status = Arc::new(WifiStatus::default());
    match esp_idf_svc::eventloop::EspSystemEventLoop::take() {
        Ok(sysloop) => {
            let cfg = net.wifi_cfg.clone();
            if wifi::spawn(
                peripherals.modem,
                sysloop,
                move || cfg.lock().map(|g| g.clone()).unwrap_or_default(),
                wifi_status.clone(),
            ) {
                log::info!("wifi: station thread started (station only, no AP mode)");
            }
        }
        Err(e) => log::error!("wifi: system event loop unavailable ({e:?}) — Wi-Fi disabled"),
    }
    let mqtt_status = Arc::new(MqttStatus::default());
    let telemetry = Arc::new(Mutex::new(Telemetry::from_state(&state)));
    {
        let cfg = net.mqtt_cfg.clone();
        let snap = telemetry.clone();
        if mqtt::spawn(
            move || cfg.lock().map(|g| g.clone()).unwrap_or_default(),
            mqtt_status.clone(),
            move || snap.lock().map(|g| *g).unwrap_or_default(),
        ) {
            log::info!("mqtt: client thread started");
        }
    }
    #[cfg(not(feature = "panel-480x320"))]
    let ota_variant = m::ota::VARIANT_CROWPANEL_S3;
    #[cfg(feature = "panel-480x320")]
    let ota_variant = m::ota::VARIANT_CROWPANEL_S3_SMALL;
    if ota_client::spawn(ota_variant, net.ota.clone()) {
        log::info!(
            "ota: update client registered, thread spawns on first tap (firmware {}, variant {})",
            ota_client::FIRMWARE_VERSION,
            ota_variant
        );
    }

    // --- Modbus poll thread (Phase 2.3, audit §2.7). Owns the
    // --- gateway + shared bus; the boot/brand-change scan and every
    // --- 500 ms bus timeout happen here, never on the touch loop.
    // --- Publishes through the double-buffer; brand changes arrive
    // --- as PollChannel requests. No bus: the thread still applies
    // --- brand changes and publishes the cleared view.
    let boot = Instant::now();
    let poll_channel = PollChannel::new(sel);
    let mut requested = sel;
    let mut poll_generation = 0u32;
    let mut poll_seen = 0u32;
    {
        let channel = poll_channel.clone();
        let spawned = std::thread::Builder::new()
            .name("modbus-poll".into())
            .stack_size(8192)
            .spawn(move || {
                let mut bus_baud = bus_baud;
                let mut gateway = Gateway::new(plan, sel.inverter, sel.battery);
                let mut applied = 0u32;
                let publish = |gateway: &Gateway, generation: u32, polled_ok: bool| {
                    let (inverter_brand, battery_brand) = gateway.brands();
                    channel.snapshots.publish(GatewaySnapshot {
                        generation,
                        inverter_brand,
                        battery_brand,
                        polled_ok,
                        view: gateway.view().clone(),
                    });
                };
                let scan = |bus: &mut Option<modbus::SharedBus>, gateway: &mut Gateway| {
                    if let Some(b) = bus {
                        let (inv, batt) = gateway.brands();
                        let target = ScanTarget {
                            inverter_brand: inv,
                            battery_brand: batt,
                            inverter_slave: ruixu::SLAVE_ID,
                            pack_master_slave: modbus::SLAVE_BMS,
                        };
                        let report = scanner::run(b, &target, &ScanConfig::default());
                        log::info!("modbus scan: {:?}", report);
                        if let Some(base) = report.sunspec_802_base {
                            gateway.set_sunspec_802_base(base);
                        }
                    }
                };
                publish(&gateway, applied, false);
                scan(&mut bus, &mut gateway);
                loop {
                    let req = channel.latest_request();
                    if req.generation != applied {
                        applied = req.generation;
                        let want = req.selection;
                        log::info!(
                            "modbus: brands changed to inverter={} battery={} — re-probing",
                            want.inverter,
                            want.battery
                        );
                        let plan =
                            PollPlan::for_selection(&want, ruixu::SLAVE_ID, modbus::SLAVE_BMS);
                        if plan.shared_bus_conflict {
                            log::warn!("modbus: inverter/pack RTU settings conflict — the two devices cannot share one bus; use the second bus (UART2) fallback");
                        }
                        if let Some(baud) = shared_baud_switch(bus_baud, &plan) {
                            match bus.as_mut().map(|b| b.set_baud(baud)) {
                                Some(Ok(())) => {
                                    log::info!(
                                        "modbus: shared bus baud {} -> {} (live)",
                                        bus_baud, baud
                                    );
                                    bus_baud = baud;
                                }
                                Some(Err(e)) => log::error!(
                                    "modbus: shared bus baud switch to {} failed ({:?}) — staying at {}",
                                    baud, e, bus_baud
                                ),
                                None => bus_baud = baud,
                            }
                        }
                        gateway.reselect(plan, &want);
                        publish(&gateway, applied, false);
                        scan(&mut bus, &mut gateway);
                    }
                    if let Some(b) = &mut bus {
                        let now_ms = boot.elapsed().as_millis() as u64;
                        let outcome = gateway.step(b, now_ms);
                        publish(
                            &gateway,
                            applied,
                            matches!(outcome, StepOutcome::Polled { ok: true, .. }),
                        );
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        match spawned {
            Ok(_) => log::info!("modbus: poll thread started"),
            Err(e) => log::error!("modbus: poll thread spawn failed: {e} — no live data"),
        }
    }

    let mut ui = Ui::default();
    let mut touch_pressed = false;
    let mut last_tick = Instant::now();
    let mut dirty = true;

    loop {
        // Touch -> tap action. No shared mutex anywhere in this loop, so
        // dispatch cannot deadlock (cf. slint's Dec 8 tap deadlock).
        if let Some(poll) = touch.poll() {
            let (ev, now_pressed) = m::touch_transition(touch_pressed, Some(poll));
            touch_pressed = now_pressed;
            if let Some(m::TouchEvent::Released { x, y }) = ev {
                if let Some(a) = hit_at(x as i32, y as i32, &state, &ui, &lay) {
                    if apply_action(a, &mut state, &mut ui, &nvs, &net) {
                        dirty = true;
                    }
                }
            }
        }

        // Brand picker changed the selection: persist, clear the
        // readings locally at once (old-brand values must not show
        // as live under the new label), and post the change to the
        // poll thread, which rebuilds the plan, switches the shared
        // bus baud if the new brands agree on a different one, and
        // re-probes — off this loop. A shared-bus RTU conflict keeps
        // the current baud and is logged by the poll thread.
        let want =
            BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
        if want.inverter != requested.inverter || want.battery != requested.battery {
            save_selection(&nvs, &want);
            requested = want;
            poll_generation = poll_channel.request(want);
            Gateway::apply_view_to_state(
                &GatewayView::default(),
                want.inverter,
                want.battery,
                &mut state,
            );
            dirty = true;
        }

        // Newest poll snapshot, if one landed since the last pass.
        // Snapshots from before the latest brand request are stale
        // and ignored; applying one never waits on a bus.
        if let Some((snap, seen)) = poll_channel.snapshots.take_new(poll_seen) {
            poll_seen = seen;
            if snap.generation >= poll_generation {
                Gateway::apply_view_to_state(
                    &snap.view,
                    snap.inverter_brand,
                    snap.battery_brand,
                    &mut state,
                );
                if snap.polled_ok {
                    dirty = true;
                }
            }
        }

        // 1 s tick: clock, CPU load + temp. (No demo ticker in
        // firmware — the poll above is the only source of readings.)
        if last_tick.elapsed() >= Duration::from_secs(1) {
            last_tick = Instant::now();
            // Clock is uptime until SNTP lands (Phase 4). Honest,
            // not a real wall clock yet.
            let secs = boot.elapsed().as_secs();
            state.clock_hhmm = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
            // Staleness clock (PLAN.md §4).
            state.now_ms = boot.elapsed().as_millis() as u64;
            state.cpu_pct = meter.sample();
            if let Some(t) = temp.sample() {
                state.cpu_temp_c = Some(t);
            }
            // Telemetry snapshot for the MQTT thread (fresh readings
            // only — Telemetry::from_state drops stale/demo values).
            *telemetry.lock().unwrap() = Telemetry::from_state(&state);
            // Mirror network statuses into the state the UI renders.
            let before = (
                state.wifi.status,
                state.link_up,
                state.current_ip,
                state.mqtt.status,
                state.mqtt.daemon,
                state.ota.status.clone(),
                state.ota.available_version,
            );
            state.wifi.status = wifi_status.state();
            state.link_up = state.wifi.status == 2;
            state.current_ip = wifi_status.ip();
            state.mqtt.status = mqtt_status.state.load(std::sync::atomic::Ordering::Relaxed);
            state.mqtt.daemon = mqtt_status
                .daemon
                .load(std::sync::atomic::Ordering::Relaxed);
            let (ota_status, ota_available) = net.ota.snapshot();
            state.ota.status = ota_status;
            state.ota.available_version = ota_available;
            let after = (
                state.wifi.status,
                state.link_up,
                state.current_ip,
                state.mqtt.status,
                state.mqtt.daemon,
                state.ota.status.clone(),
                state.ota.available_version,
            );
            if before != after {
                dirty = true;
            }
            dirty = true;
        }

        if dirty {
            dirty = false;
            render(&mut fb, &state, &ui);
            if let Some(d) = &mut display {
                if let Err(e) = d.push(&fb.buf) {
                    log::error!("crowpanel: panel push failed ({:?})", e);
                }
            }
        }

        // Idle-friendly sleep: the old slint loop rendered every 5 ms and
        // starved IDLE0, tripping the task watchdog. This loop sleeps
        // 20 ms per pass and only renders on change or the 1 s tick.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Host build: render every screen in every theme to PPM files under
/// `out/` and assert none of them clips a draw. This is the visual
/// verification path — run `cargo run --release`, then view the PNGs
/// (convert with `ffmpeg -i out/x.ppm out/x.png`).
#[cfg(not(target_os = "espidf"))]
fn main() {
    let mut state = demo::sample_state_for(&BrandSelection::default());
    demo::tick_demo(&mut state, 120.0);
    state.cpu_temp_c = Some(42.0);
    let out = std::path::Path::new("out");
    std::fs::create_dir_all(out).unwrap();
    let mut failed = false;
    let mut n = 0usize;

    // 6 screens x 3 themes.
    for sc in CrowScreen::ALL {
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let ui = Ui {
                screen: sc,
                theme,
                ..Default::default()
            };
            let name = format!("crowpanel-{:?}-{:?}.ppm", sc, theme).to_lowercase();
            render_one(&out.join(name), &state, &ui, &mut failed);
            n += 1;
        }
    }
    // Drawer open (Flow, all themes).
    for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
        let ui = Ui {
            screen: CrowScreen::Flow,
            theme,
            drawer_open: true,
            ..Default::default()
        };
        let name = format!("crowpanel-drawer-{:?}.ppm", theme).to_lowercase();
        render_one(&out.join(name), &state, &ui, &mut failed);
        n += 1;
    }
    // Network screen: 3 tabs x 3 themes, configured + connected, so
    // the field rows/status lines render their real shapes.
    let mut net_state = state.clone();
    net_state.wifi.enabled = true;
    net_state.wifi.ssid = "HomeNet".to_string();
    net_state.wifi.password = "correct horse".to_string();
    net_state.wifi.sync_edit();
    net_state.wifi.status = 2;
    net_state.link_up = true;
    net_state.current_ip = Some([192, 168, 1, 142]);
    net_state.mqtt.enabled = true;
    net_state.mqtt.host = "192.168.1.10".to_string();
    net_state.mqtt.username = "panel".to_string();
    net_state.mqtt.password = "secret".to_string();
    net_state.mqtt.sync_edit();
    net_state.mqtt.status = 2;
    net_state.mqtt.daemon = 1;
    net_state.ota.host = "192.168.1.10".to_string();
    net_state.ota.edit = net_state.ota.host.clone();
    net_state.ota.status = m::ota::OtaState::Idle;
    for (tab, tab_name) in [(0u8, "wifi"), (1, "mqtt"), (2, "update")] {
        for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
            let ui = Ui {
                screen: CrowScreen::Network,
                theme,
                net_tab: tab,
                ..Default::default()
            };
            let name = format!("crowpanel-network-{}-{:?}.ppm", tab_name, theme).to_lowercase();
            render_one(&out.join(name), &net_state, &ui, &mut failed);
            n += 1;
        }
    }
    // UPDATE with a verified newer version on offer (INSTALL lit).
    let mut avail = net_state.clone();
    avail.ota.status = m::ota::OtaState::Available {
        version: m::ota::Version::new(0, 2, 0),
    };
    avail.ota.available_version = Some(m::ota::Version::new(0, 2, 0));
    let ui = Ui {
        screen: CrowScreen::Network,
        theme: Theme::Light,
        net_tab: 2,
        ..Default::default()
    };
    render_one(
        &out.join("crowpanel-network-update-available-light.ppm"),
        &avail,
        &ui,
        &mut failed,
    );
    n += 1;
    // Keyboard overlay: Wi-Fi password (all themes), MQTT password
    // symbols layer, OTA host (restricted charset).
    let mut kb_wifi = net_state.clone();
    kb_wifi.wifi.begin_edit(1);
    for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
        let ui = Ui {
            screen: CrowScreen::Network,
            theme,
            net_tab: 0,
            ..Default::default()
        };
        let name = format!("crowpanel-keyboard-wifi-{:?}.ppm", theme).to_lowercase();
        render_one(&out.join(name), &kb_wifi, &ui, &mut failed);
        n += 1;
    }
    let mut kb_mqtt = net_state.clone();
    kb_mqtt.mqtt.begin_edit(3);
    kb_mqtt.mqtt.symbols = true;
    let ui = Ui {
        screen: CrowScreen::Network,
        theme: Theme::Light,
        net_tab: 1,
        ..Default::default()
    };
    render_one(
        &out.join("crowpanel-keyboard-mqtt-symbols-light.ppm"),
        &kb_mqtt,
        &ui,
        &mut failed,
    );
    n += 1;
    let mut kb_ota = net_state.clone();
    kb_ota.ota.begin_edit();
    let ui = Ui {
        screen: CrowScreen::Network,
        theme: Theme::Light,
        net_tab: 2,
        ..Default::default()
    };
    render_one(
        &out.join("crowpanel-keyboard-ota-light.ppm"),
        &kb_ota,
        &ui,
        &mut failed,
    );
    n += 1;

    // Battery detail page 2 (all themes).
    for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
        let ui = Ui {
            screen: CrowScreen::Battery,
            theme,
            battery_page: 1,
            ..Default::default()
        };
        let name = format!("crowpanel-battery-p2-{:?}.ppm", theme).to_lowercase();
        render_one(&out.join(name), &state, &ui, &mut failed);
        n += 1;
    }
    // Generator running (unlocked — the post-verification layout).
    let mut running = state.clone();
    running.gen_kw = Some(1.8);
    running.gen_v = Some(121.0);
    running.gen_locked = false;
    for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
        let ui = Ui {
            screen: CrowScreen::Generator,
            theme,
            ..Default::default()
        };
        let name = format!("crowpanel-gen-running-{:?}.ppm", theme).to_lowercase();
        render_one(&out.join(name), &running, &ui, &mut failed);
        n += 1;
        let ui = Ui {
            screen: CrowScreen::Flow,
            theme,
            ..Default::default()
        };
        let name = format!("crowpanel-flow-running-{:?}.ppm", theme).to_lowercase();
        render_one(&out.join(name), &running, &ui, &mut failed);
        n += 1;
    }
    // --- demo inverter selection (Dec 13): SUNON 12 + RX-12K demo
    // --- days, Flow/Inverter detail/drawer picker, all themes. The
    // --- size follows the panel feature (800x480 / 480x320).
    for key in ["sunon12", "ruixu"] {
        let sel = BrandSelection::from_keys(Some(key), Some("ruixu"));
        let mut demo_state = demo::sample_state_for(&sel);
        demo::tick_demo(&mut demo_state, 120.0);
        demo_state.cpu_temp_c = Some(42.0);
        assert!(demo_state.demo_mode && !demo_state.detail_rows.is_empty());
        for (sc, drawer) in [
            (CrowScreen::Flow, false),
            (CrowScreen::Inverter, false),
            (CrowScreen::Flow, true),
        ] {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                let ui = Ui {
                    screen: sc,
                    theme,
                    drawer_open: drawer,
                    ..Default::default()
                };
                let name = format!(
                    "demo-{key}-crowpanel-{:?}{}-{:?}.ppm",
                    sc,
                    if drawer { "-drawer" } else { "" },
                    theme
                )
                .to_lowercase();
                render_one(&out.join(name), &demo_state, &ui, &mut failed);
                n += 1;
            }
        }
    }

    // --- live pass: the gateway's two host fixtures, Flow/Battery/
    // --- History/Generator x 3 themes. No demo data anywhere: the
    // --- fixtures come from the gateway's fake transport.
    for (prefix, fixture) in [
        (
            "live-sigenergy-sok",
            open_solar_esp32_common::gateway::fixture_live_state(
                "sigenergy",
                "sok",
                247,
                2,
                120_000,
            ),
        ),
        (
            "live-sunon12",
            open_solar_esp32_common::gateway::fixture_live_state("sunon12", "ruixu", 1, 2, 120_000),
        ),
        (
            "live-ruixu",
            open_solar_esp32_common::gateway::fixture_live_state("ruixu", "ruixu", 1, 2, 120_000),
        ),
    ] {
        for sc in [
            CrowScreen::Flow,
            CrowScreen::Battery,
            CrowScreen::History,
            CrowScreen::Generator,
            CrowScreen::Inverter,
        ] {
            for theme in [Theme::Light, Theme::Dark, Theme::EInk] {
                let ui = Ui {
                    screen: sc,
                    theme,
                    ..Default::default()
                };
                let name = format!("{}-crowpanel-{:?}-{:?}.ppm", prefix, sc, theme).to_lowercase();
                render_one(&out.join(name), &fixture, &ui, &mut failed);
                n += 1;
            }
        }
    }

    if failed {
        std::process::exit(1);
    }
    #[cfg(not(feature = "panel-480x320"))]
    println!("ok: {} renders at 800x480 with no clipped draws", n);
    #[cfg(feature = "panel-480x320")]
    println!("ok: {} renders at 480x320 with no clipped draws", n);
}

#[cfg(not(target_os = "espidf"))]
fn render_one(path: &std::path::Path, s: &m::SystemState, ui: &Ui, failed: &mut bool) {
    #[cfg(not(feature = "panel-480x320"))]
    let mut fb = Fb::new_sized(800, 480);
    #[cfg(feature = "panel-480x320")]
    let mut fb = Fb::new_sized(480, 320);
    render(&mut fb, s, ui);
    write_ppm(path, &fb);
    if fb.clipped {
        eprintln!("FAIL: {} clipped a draw", path.display());
        *failed = true;
    }
}

#[cfg(not(target_os = "espidf"))]
fn write_ppm(path: &std::path::Path, fb: &Fb) {
    use std::io::Write;
    let mut f = std::fs::File::create(path).unwrap();
    writeln!(f, "P6\n{} {}\n255", fb.width(), fb.height()).unwrap();
    let mut rgb = Vec::with_capacity(fb.buf.len() * 3);
    for &p in &fb.buf {
        let r = ((p >> 11) & 0x1F) as u8;
        let g = ((p >> 5) & 0x3F) as u8;
        let b = (p & 0x1F) as u8;
        rgb.push((r << 3) | (r >> 2));
        rgb.push((g << 2) | (g >> 4));
        rgb.push((b << 3) | (b >> 2));
    }
    f.write_all(&rgb).unwrap();
}
