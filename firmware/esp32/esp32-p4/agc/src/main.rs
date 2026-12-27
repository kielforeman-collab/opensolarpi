//! OpenSolarPi ESP32 light monitor — AGC variant.
//!
//! Static phosphor-green wireframe UI on black. No Slint, no animations:
//! the renderer draws straight into a PSRAM RGB565 framebuffer and pushes
//! it to the DSI panel. Values refresh on a 1 s tick; the screen only
//! re-renders when something changed (or once a second for the clock).
//!
//! Separate binary from the slint build (`open-solar-esp32-slint`): own crate,
//! own `Cargo.toml`, own `.bin`. The only shared code is the model crate
//! (state, sample data, CRC, touch transitions).
//!
//! Live mode (Phase 4): the firmware boots into an empty state
//! (`SystemState::empty`, `demo_mode` false) and the Modbus gateway
//! polls the inverter and pack buses on its own thread (Phase 2.3 —
//! a dead bus's 500 ms timeout used to freeze touch in the main
//! loop), publishing through a double-buffered snapshot channel
//! (`open-solar-esp32-common-net`). Readings the gateway cannot
//! decode yet stay stale ("—"), never sample numbers.
//! The old demo ticker is gone from firmware; the host build still
//! renders the sample day for visual regression checks.
//!
//! Touch is ENABLED (GT911 on I2C0, SDA GPIO7 / SCL GPIO8, 0x5D with
//! 0x14 fallback — Waveshare docs, accepted by Kiel but still
//! hardware-unverified against the real board, PLAN.md Q1). If the probe
//! finds no device at either address, touch falls back to disabled and
//! the UI renders with taps doing nothing. The UI loop owns all UI
//! state; the poll thread only ever publishes snapshots into the
//! double-buffer, so the slint tap deadlock cannot occur here.
//!
//! Networking (Dec 12, Kiel): Ethernet only — the P4 has no Wi-Fi
//! radio, so this panel is hardwired (common::eth, internal EMAC +
//! RMII, DHCP or static from NVS; edits apply on reboot, as on
//! slint). MQTT telemetry publishing (common::mqtt) and OTA
//! check/install (common::ota, variant `agc-p4`) are configured on
//! the NETWORK screen (ETHERNET | MQTT | UPDATE tabs + keyboard,
//! `network.rs`, reachable from both UIs) and persisted to NVS
//! namespace `osp32` via common::netsettings. The network threads
//! share settings/telemetry with this single-threaded loop through
//! `Arc<Mutex<..>>` snapshots the loop refreshes; statuses mirror
//! back into the state on the 1 s tick. UNVERIFIED on hardware.

mod crow_hires;
mod crow_screens;
mod crow_theme;
mod font;
mod modbus;
mod network;
mod screens;

#[cfg(target_os = "espidf")]
use std::sync::{Arc, Mutex};
#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

#[cfg(target_os = "espidf")]
use esp_idf_hal::units::Hertz;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::cpu::{CpuMeter, CpuTemp};
use open_solar_esp32_common::demo;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::dsi::{Display, DsiConfig};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::eth::EthNetwork;
use open_solar_esp32_common::fb::Fb;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::gateway::{baud_switch, Gateway, GatewayView, PollPlan, StepOutcome};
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
use open_solar_esp32_common_net::{GatewaySnapshot, PollChannel};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common_ui::geometry::TouchScale;
// Host render main doesn't drive selection; the ESP main does.
#[cfg_attr(not(target_os = "espidf"), allow(unused_imports))]
use open_solar_esp32_common::selection::{self, BrandSelection};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::touch::{Gt911Config, Touch, TOUCH_ADDR, TOUCH_ADDR_ALT};
use open_solar_esp32_model as m;

#[cfg(target_os = "espidf")]
use crate::screens::{hit_at, Action, Layout};
use crate::screens::{render, AgcScreen};

/// Shared snapshots + handles the network threads read. The loop
/// refreshes the MQTT settings mutex whenever the Network screen
/// saves, and the telemetry mutex on the 1 s tick; the MQTT/OTA
/// threads only ever lock-copy-unlock, so they cannot stall the UI.
/// Ethernet itself is loop-owned (`EthNetwork` in `main`): bring-up
/// happens once at boot from the saved settings, as on slint.
#[cfg(target_os = "espidf")]
struct NetIo {
    mqtt_cfg: Arc<Mutex<MqttSettings>>,
    ota: OtaHandle,
}

/// Perform the side effects a network action's outcome flags ask
/// for (NVS saves, shared-settings refresh, OTA thread requests).
/// Returns true if the visible screen changed.
#[cfg(target_os = "espidf")]
fn apply_net_outcome(
    action: network::NetAction,
    state: &mut m::SystemState,
    net_ui: &mut network::NetUi,
    nvs: &Option<esp_idf_svc::nvs::EspDefaultNvs>,
    net: &NetIo,
) -> bool {
    let out = network::apply_net_action(action, state, net_ui);
    if out.save_eth {
        if let Some(n) = nvs {
            netsettings::save_eth(n, &state.net);
        }
        log::info!(
            "network: ethernet settings saved (dhcp={}) - applies on reboot",
            state.net.dhcp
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

/// Apply one tap action. Returns true if the visible screen changed.
/// ESP only: the host build renders without input.
#[cfg(target_os = "espidf")]
fn apply_action(
    action: Action,
    state: &mut m::SystemState,
    screen: &mut AgcScreen,
    menu_open: &mut bool,
    net_ui: &mut network::NetUi,
    nvs: &Option<esp_idf_svc::nvs::EspDefaultNvs>,
    net: &NetIo,
) -> bool {
    match action {
        Action::OpenMenu => {
            *menu_open = true;
            true
        }
        Action::CloseMenu => {
            *menu_open = false;
            true
        }
        Action::Goto(sc) => {
            // Leaving the Network screen cancels any open editor.
            network::cancel_editors(state, net_ui);
            *screen = sc;
            *menu_open = false;
            true
        }
        Action::Back => {
            network::cancel_editors(state, net_ui);
            *screen = AgcScreen::Flow;
            true
        }
        Action::Net(a) => apply_net_outcome(a, state, net_ui, nvs, net),
        Action::ToggleSound => {
            state.sound_on = !state.sound_on;
            true
        }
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
        // Handled by the caller (needs the UiMode): switch UIs.
        Action::SwitchToCrow => false,
    }
}

/// Which UI is on screen: the wireframe AGC UI (boot default) or the
/// clean-room CrowPanel UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiMode {
    Agc,
    Crow,
}

#[cfg(target_os = "espidf")]
fn apply_crow_action(
    action: crow_screens::Action,
    state: &mut m::SystemState,
    ui: &mut crow_screens::Ui,
    mode: &mut UiMode,
    nvs: &Option<esp_idf_svc::nvs::EspDefaultNvs>,
    net: &NetIo,
) -> bool {
    use crow_screens::Action as CA;
    match action {
        CA::OpenDrawer => {
            ui.drawer_open = true;
            true
        }
        CA::CloseDrawer => {
            ui.drawer_open = false;
            true
        }
        CA::Goto(sc) => {
            network::cancel_editors(state, &mut ui.net);
            ui.screen = sc;
            ui.drawer_open = false;
            true
        }
        CA::Net(a) => apply_net_outcome(a, state, &mut ui.net, nvs, net),
        CA::BatteryPagePrev => {
            ui.battery_page = ui.battery_page.saturating_sub(1);
            true
        }
        CA::BatteryPageNext => {
            ui.battery_page = (ui.battery_page + 1).min(1);
            true
        }
        CA::DetailPrev => {
            ui.detail_page = ui.detail_page.saturating_sub(1);
            true
        }
        CA::DetailNext => {
            ui.detail_page = ui.detail_page.saturating_add(1);
            true
        }
        CA::ThemeLight => {
            ui.theme = crow_theme::Theme::Light;
            true
        }
        CA::ThemeDark => {
            ui.theme = crow_theme::Theme::Dark;
            true
        }
        CA::ThemeEink => {
            ui.theme = crow_theme::Theme::EInk;
            true
        }
        CA::CycleInverter => {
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
        CA::CycleBattery => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_battery(1);
            state.battery_brand = sel.battery.to_string();
            if state.demo_mode {
                demo::apply_demo_selection(state, &sel);
            }
            true
        }
        CA::GenLocked | CA::GenStart | CA::GenStop => false,
        CA::SwitchToAgc => {
            network::cancel_editors(state, &mut ui.net);
            *mode = UiMode::Agc;
            ui.drawer_open = false;
            true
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
    log::info!("agc: OpenSolarPi ESP32 AGC variant starting");

    // Panel size from the feature flag (default 10.1-inch 1280x800).
    #[cfg(feature = "panel-800x480")]
    let dsi_cfg = DsiConfig::p4_800x480();
    #[cfg(not(feature = "panel-800x480"))]
    let dsi_cfg = DsiConfig::p4_1280x800();
    let display = match Display::new(dsi_cfg) {
        Ok(d) => Some(d),
        Err(e) => {
            // Headless is not fatal: keep ticking (and logging) so the
            // failure is visible instead of a silent hang.
            log::error!("agc: display init failed ({:?}) — running headless", e);
            None
        }
    };

    // One full RGB565 frame in PSRAM (~2 MB at 1280x800, ~750 KB at 800x480).
    let mut fb = Fb::new_sized(dsi_cfg.width, dsi_cfg.height);
    let lay = Layout::for_size(fb.width() as i32, fb.height() as i32);
    log::info!(
        "agc: framebuffer {} KB in {}",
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
    // stays HERE, before any networking: an Ethernet bring-up must
    // never gate rollback confirmation (a bad network config would
    // roll back a good image).
    match open_solar_esp32_common::ota::mark_running_valid() {
        Ok(()) => log::info!("ota: running image confirmed (rollback cancelled)"),
        Err(e) => log::warn!("{e}"),
    }

    let mut state = m::SystemState::empty();
    let mut meter = CpuMeter::new();
    let mut temp = CpuTemp::new();
    // Touch (GT911 on I2C0, SDA GPIO7 / SCL GPIO8, 0x5D with 0x14
    // fallback — Waveshare docs, hardware-unverified). If init or the
    // probe fails, log and continue with touch disabled; never panic.
    let peripherals = esp_idf_svc::hal::peripherals::Peripherals::take()?;
    let mut touch = match Touch::new(
        peripherals.i2c0,
        peripherals.pins.gpio7.into(),
        peripherals.pins.gpio8.into(),
        // GT911 wiring (Waveshare docs, hardware-unverified, PLAN.md Q1).
        // Touch range = display size = the actual panel (Phase 2.3,
        // audit §2.7: this hardcoded 1280x800 even for the 800x480
        // build, scaling every tap by 0.625).
        {
            let scale = TouchScale::for_panel(dsi_cfg.width, dsi_cfg.height);
            Gt911Config {
                addr: TOUCH_ADDR,
                addr_alt: TOUCH_ADDR_ALT,
                touch_w: scale.touch_w,
                touch_h: scale.touch_h,
                display_w: scale.display_w,
                display_h: scale.display_h,
            }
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
    // --- Modbus channels + gateway (Phase 4, live mode). UART1 =
    // --- inverter bus, UART2 = pack bus (PLAN.md §5). Pins are the Q1
    // --- placeholders in `modbus` — set them from the schematic; a
    // --- wrong pin fails safe (no link, stale readings).
    // --- Installed brands from settings (NVS, default ruixu/ruixu).
    // --- Same UARTs as the slint variant — the two binaries never
    // --- run at once.
    let (sel, nvs) = load_selection();
    state.inverter_brand = sel.inverter.to_string();
    state.battery_brand = sel.battery.to_string();
    // Network settings (Ethernet / MQTT / OTA daemon host) from the
    // same NVS namespace, through the shared loaders every variant
    // uses. Defaults: DHCP on, MQTT off, no daemon host — an
    // unconfigured panel makes no connection attempts beyond DHCP.
    if let Some(n) = &nvs {
        netsettings::apply_eth_to_state(&netsettings::load_eth(n), &mut state);
        netsettings::apply_mqtt_to_state(&netsettings::load_mqtt(n), &mut state);
        netsettings::apply_ota_host_to_state(&netsettings::load_ota_host(n), &mut state);
    }
    log::info!(
        "network: ethernet dhcp={}, mqtt enabled={}, ota host set={}",
        state.net.dhcp,
        state.mqtt.enabled,
        !state.ota.host.is_empty()
    );
    log::info!(
        "modbus: brands inverter={} battery={}",
        sel.inverter,
        sel.battery
    );
    let plan = PollPlan::for_selection(&sel, ruixu::SLAVE_ID, modbus::SLAVE_PACK_MASTER);
    if plan.shared_bus_conflict {
        log::warn!("modbus: inverter/pack RTU settings conflict — separate UARTs in use");
    }
    let baud_inv = plan.inverter_baud();
    let baud_packs = plan.packs_baud();
    log::info!(
        "modbus: UART1 TX/RX/DE GPIO {}/{}/{} @ {} baud; UART2 TX/RX/DE GPIO {}/{}/{} @ {} baud",
        modbus::UART1_TX_GPIO,
        modbus::UART1_RX_GPIO,
        modbus::UART1_DE_GPIO,
        baud_inv,
        modbus::UART2_TX_GPIO,
        modbus::UART2_RX_GPIO,
        modbus::UART2_DE_GPIO,
        baud_packs
    );
    let mut modbus = modbus::Modbus::unconfigured();
    match modbus::Rs485Channel::new(
        peripherals.uart1,
        peripherals.pins.gpio4.into(),
        peripherals.pins.gpio5.into(),
        peripherals.pins.gpio6.into(),
        Hertz(baud_inv),
    ) {
        Ok(ch) => modbus.inverter = Some(ch),
        Err(e) => log::error!("modbus: UART1 init failed ({:?}) — inverter bus dead", e),
    }
    match modbus::Rs485Channel::new(
        peripherals.uart2,
        peripherals.pins.gpio9.into(),
        peripherals.pins.gpio10.into(),
        peripherals.pins.gpio11.into(),
        Hertz(baud_packs),
    ) {
        Ok(ch) => modbus.packs = Some(ch),
        Err(e) => log::error!("modbus: UART2 init failed ({:?}) — pack bus dead", e),
    }

    // --- Networking (Ethernet / MQTT / OTA). Ethernet bring-up
    // --- happens once, here, from the saved settings — the same
    // --- boot-only pattern as slint, so DHCP/static edits apply on
    // --- reboot (the Network screen says so). Failure logs and the
    // --- panel continues fully usable offline. Settings/telemetry
    // --- cross to the MQTT/OTA threads as Arc<Mutex<..>> snapshots
    // --- this loop refreshes; statuses mirror back on the 1 s tick.
    let net = NetIo {
        mqtt_cfg: Arc::new(Mutex::new(netsettings::mqtt_settings_from_state(&state))),
        ota: OtaHandle::new(),
    };
    net.ota.reset(&state.ota.host);
    {
        let (status, available) = net.ota.snapshot();
        state.ota.status = status;
        state.ota.available_version = available;
    }
    let ethernet = match esp_idf_svc::eventloop::EspSystemEventLoop::take() {
        Ok(sysloop) => match EthNetwork::bring_up(peripherals.mac, sysloop, &state.net) {
            Ok(n) => {
                log::info!("network: ethernet up");
                Some(n)
            }
            Err(e) => {
                log::error!(
                    "network: ethernet bring-up failed ({:?}) - continuing offline",
                    e
                );
                None
            }
        },
        Err(e) => {
            log::error!("network: system event loop unavailable ({e:?}) - ethernet disabled");
            None
        }
    };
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
    if ota_client::spawn(m::ota::VARIANT_AGC_P4, net.ota.clone()) {
        log::info!(
            "ota: update client registered, thread spawns on first tap (firmware {}, variant {})",
            ota_client::FIRMWARE_VERSION,
            m::ota::VARIANT_AGC_P4
        );
    }

    // --- Modbus poll thread (Phase 2.3, audit §2.7). Owns the
    // --- gateway + both UART channels; the boot/brand-change scan
    // --- and every 500 ms bus timeout happen here, never on the
    // --- touch loop. Publishes through the double-buffer; brand
    // --- changes arrive as PollChannel requests.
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
                let (mut baud_inv, mut baud_packs) = (baud_inv, baud_packs);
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
                let scan = |modbus: &mut modbus::Modbus, gateway: &mut Gateway| {
                    let (inv, batt) = gateway.brands();
                    let target = ScanTarget {
                        inverter_brand: inv,
                        battery_brand: batt,
                        inverter_slave: ruixu::SLAVE_ID,
                        pack_master_slave: modbus::SLAVE_PACK_MASTER,
                    };
                    let report = scanner::run(modbus, &target, &ScanConfig::default());
                    log::info!("modbus scan: {:?}", report);
                    if let Some(base) = report.sunspec_802_base {
                        gateway.set_sunspec_802_base(base);
                    }
                };
                // Cleared view first (UI shows "—"), then the boot
                // scan, then polling. The scan no longer waits for
                // the first frame — it never blocks it now.
                publish(&gateway, applied, false);
                scan(&mut modbus, &mut gateway);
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
                        let plan = PollPlan::for_selection(
                            &want,
                            ruixu::SLAVE_ID,
                            modbus::SLAVE_PACK_MASTER,
                        );
                        if plan.shared_bus_conflict {
                            log::warn!("modbus: inverter/pack RTU settings conflict — separate UARTs in use");
                        }
                        let switch = baud_switch(baud_inv, baud_packs, &plan);
                        if let Some(baud) = switch.inverter {
                            match modbus.inverter.as_mut().map(|ch| ch.set_baud(baud)) {
                                Some(Ok(())) => {
                                    log::info!("modbus: UART1 baud {} -> {} (live)", baud_inv, baud);
                                    baud_inv = baud;
                                }
                                Some(Err(e)) => log::error!(
                                    "modbus: UART1 baud switch to {} failed ({:?}) — staying at {}",
                                    baud, e, baud_inv
                                ),
                                None => baud_inv = baud,
                            }
                        }
                        if let Some(baud) = switch.packs {
                            match modbus.packs.as_mut().map(|ch| ch.set_baud(baud)) {
                                Some(Ok(())) => {
                                    log::info!("modbus: UART2 baud {} -> {} (live)", baud_packs, baud);
                                    baud_packs = baud;
                                }
                                Some(Err(e)) => log::error!(
                                    "modbus: UART2 baud switch to {} failed ({:?}) — staying at {}",
                                    baud, e, baud_packs
                                ),
                                None => baud_packs = baud,
                            }
                        }
                        gateway.reselect(plan, &want);
                        publish(&gateway, applied, false);
                        scan(&mut modbus, &mut gateway);
                    }
                    let now_ms = boot.elapsed().as_millis() as u64;
                    let outcome = gateway.step(&mut modbus, now_ms);
                    publish(
                        &gateway,
                        applied,
                        matches!(outcome, StepOutcome::Polled { ok: true, .. }),
                    );
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
        match spawned {
            Ok(_) => log::info!("modbus: poll thread started"),
            Err(e) => log::error!("modbus: poll thread spawn failed: {e} — no live data"),
        }
    }

    let mut touch_pressed = false;
    let mut screen = AgcScreen::Flow;
    let mut menu_open = false;
    let mut mode = UiMode::Agc;
    let mut crow_ui = crow_screens::Ui::default();
    let mut last_tick = Instant::now();
    let mut dirty = true;

    loop {
        // Touch -> tap action. No shared mutex anywhere in this loop, so
        // dispatch cannot deadlock (cf. slint's Dec 8 tap deadlock).
        if let Some(poll) = touch.poll() {
            let (ev, now_pressed) = m::touch_transition(touch_pressed, Some(poll));
            touch_pressed = now_pressed;
            if let Some(m::TouchEvent::Released { x, y }) = ev {
                match mode {
                    UiMode::Agc => {
                        if let Some(a) = hit_at(
                            x as i32,
                            y as i32,
                            &state,
                            screen,
                            menu_open,
                            &lay,
                            &crow_ui.net,
                        ) {
                            if a == Action::SwitchToCrow {
                                network::cancel_editors(&mut state, &mut crow_ui.net);
                                mode = UiMode::Crow;
                                menu_open = false;
                                dirty = true;
                            } else if apply_action(
                                a,
                                &mut state,
                                &mut screen,
                                &mut menu_open,
                                &mut crow_ui.net,
                                &nvs,
                                &net,
                            ) {
                                dirty = true;
                            }
                        }
                    }
                    UiMode::Crow => {
                        if let Some(a) = crow_screens::hit_at_physical(
                            x as i32,
                            y as i32,
                            &state,
                            &crow_ui,
                            fb.width() as i32,
                            fb.height() as i32,
                        ) {
                            if apply_crow_action(a, &mut state, &mut crow_ui, &mut mode, &nvs, &net)
                            {
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }

        // Brand picker changed the selection: persist, clear the
        // readings locally at once (old-brand values must not show
        // as live under the new label), and post the change to the
        // poll thread, which rebuilds the plan, switches any UART
        // baud the new brands change, and re-probes — off this loop.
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
                state.link_up,
                state.current_ip,
                state.mqtt.status,
                state.mqtt.daemon,
                state.ota.status.clone(),
                state.ota.available_version,
            );
            state.link_up = ethernet.as_ref().map(|n| n.is_connected()).unwrap_or(false);
            state.current_ip = ethernet.as_ref().and_then(|n| n.ip());
            state.mqtt.status = mqtt_status.state.load(std::sync::atomic::Ordering::Relaxed);
            state.mqtt.daemon = mqtt_status
                .daemon
                .load(std::sync::atomic::Ordering::Relaxed);
            let (ota_status, ota_available) = net.ota.snapshot();
            state.ota.status = ota_status;
            state.ota.available_version = ota_available;
            let after = (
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
            match mode {
                UiMode::Agc => render(&mut fb, &state, screen, menu_open, &crow_ui.net),
                UiMode::Crow => crow_screens::render(&mut fb, &state, &crow_ui),
            }
            if let Some(d) = &display {
                if let Err(e) = d.push(&fb.buf) {
                    log::error!("agc: panel push failed ({:?})", e);
                }
            }
        }

        // Idle-friendly sleep: the old slint loop rendered every 5 ms and
        // starved IDLE0, tripping the task watchdog. This loop sleeps
        // 20 ms per pass and only renders on change or the 1 s tick.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Host build: render every screen (plus the menu) to PPM files under
/// `out/` and assert none of them clips a draw. This is the visual
/// verification path — run `cargo run --release`, then view the PNGs.
/// Covers both UIs: the AGC wireframe (8 screens + menu) and the
/// clean-room Crow UI (6 screens x 3 themes, drawer open, battery
/// page 2, generator running), plus the Network screen's three tabs
/// and keyboard overlays in both UIs at both sizes.
#[cfg(not(target_os = "espidf"))]
fn main() {
    let mut state = demo::sample_state_for(&BrandSelection::default());
    demo::tick_demo(&mut state, 120.0);
    state.cpu_temp_c = Some(42.0);
    let out = std::path::Path::new("out");
    std::fs::create_dir_all(out).unwrap();
    let mut failed = false;
    for (w, h) in [(1280, 800), (800, 480)] {
        for sc in AgcScreen::ALL {
            let mut fb = Fb::new_sized(w, h);
            render(&mut fb, &state, sc, false, &network::NetUi::default());
            let name = format!("agc-{:?}-{}x{}.ppm", sc, w, h).to_lowercase();
            write_ppm(&out.join(name), &fb);
            if fb.clipped {
                eprintln!("FAIL: screen {:?} clipped a draw at {}x{}", sc, w, h);
                failed = true;
            }
        }
        let mut fb = Fb::new_sized(w, h);
        render(
            &mut fb,
            &state,
            AgcScreen::Flow,
            true,
            &network::NetUi::default(),
        );
        write_ppm(&out.join(format!("agc-menu-{}x{}.ppm", w, h)), &fb);
        if fb.clipped {
            eprintln!("FAIL: menu clipped a draw at {}x{}", w, h);
            failed = true;
        }
        // Clean-room UI: every screen in every theme, plus the drawer
        // open, battery page 2, and the generator running.
        for theme in [
            crow_theme::Theme::Light,
            crow_theme::Theme::Dark,
            crow_theme::Theme::EInk,
        ] {
            for sc in crow_screens::CrowScreen::ALL {
                let mut fb = Fb::new_sized(w, h);
                let ui = crow_screens::Ui {
                    screen: sc,
                    theme,
                    ..Default::default()
                };
                crow_screens::render(&mut fb, &state, &ui);
                let name = format!("crow-{:?}-{:?}-{}x{}.ppm", sc, theme, w, h).to_lowercase();
                write_ppm(&out.join(name), &fb);
                if fb.clipped {
                    eprintln!(
                        "FAIL: crow {:?} theme {:?} clipped a draw at {}x{}",
                        sc, theme, w, h
                    );
                    failed = true;
                }
            }
            let mut fb = Fb::new_sized(w, h);
            let ui = crow_screens::Ui {
                screen: crow_screens::CrowScreen::Flow,
                theme,
                drawer_open: true,
                ..Default::default()
            };
            crow_screens::render(&mut fb, &state, &ui);
            write_ppm(
                &out.join(format!("crow-drawer-{:?}-{}x{}.ppm", theme, w, h).to_lowercase()),
                &fb,
            );
            if fb.clipped {
                eprintln!("FAIL: crow drawer theme {:?} clipped at {}x{}", theme, w, h);
                failed = true;
            }
            let mut fb = Fb::new_sized(w, h);
            let ui = crow_screens::Ui {
                screen: crow_screens::CrowScreen::Battery,
                theme,
                battery_page: 1,
                ..Default::default()
            };
            crow_screens::render(&mut fb, &state, &ui);
            write_ppm(
                &out.join(format!("crow-battery-p2-{:?}-{}x{}.ppm", theme, w, h).to_lowercase()),
                &fb,
            );
            if fb.clipped {
                eprintln!(
                    "FAIL: crow battery page 2 theme {:?} clipped at {}x{}",
                    theme, w, h
                );
                failed = true;
            }
        }
        let mut gen_state = state.clone();
        gen_state.gen_kw = Some(1.8);
        gen_state.gen_v = Some(121.0);
        gen_state.gen_locked = false;
        let mut fb = Fb::new_sized(w, h);
        let ui = crow_screens::Ui {
            screen: crow_screens::CrowScreen::Generator,
            theme: crow_theme::Theme::Light,
            ..Default::default()
        };
        crow_screens::render(&mut fb, &gen_state, &ui);
        write_ppm(
            &out.join(format!("crow-generator-running-{}x{}.ppm", w, h)),
            &fb,
        );
        if fb.clipped {
            eprintln!("FAIL: crow generator running clipped at {}x{}", w, h);
            failed = true;
        }
    }
    // Demo inverter selection (Dec 13): SUNON 12 + RX-12K demo days
    // in both UIs — Crow Flow/Inverter/drawer + AGC Flow/Inverter —
    // both sizes, Light (Crow) so the DEMO labelling reads clearly.
    for key in ["sunon12", "ruixu"] {
        let sel = BrandSelection::from_keys(Some(key), Some("ruixu"));
        let mut demo_state = demo::sample_state_for(&sel);
        demo::tick_demo(&mut demo_state, 120.0);
        demo_state.cpu_temp_c = Some(42.0);
        assert!(demo_state.demo_mode && !demo_state.detail_rows.is_empty());
        for (w, h) in [(1280usize, 800usize), (800, 480)] {
            for (sc, drawer) in [
                (crow_screens::CrowScreen::Flow, false),
                (crow_screens::CrowScreen::Inverter, false),
                (crow_screens::CrowScreen::Flow, true),
            ] {
                let mut fb = Fb::new_sized(w, h);
                let ui = crow_screens::Ui {
                    screen: sc,
                    theme: crow_theme::Theme::Light,
                    drawer_open: drawer,
                    ..Default::default()
                };
                crow_screens::render(&mut fb, &demo_state, &ui);
                let name = format!(
                    "demo-{key}-crow-{:?}{}-light-{w}x{h}.ppm",
                    sc,
                    if drawer { "-drawer" } else { "" }
                )
                .to_lowercase();
                write_ppm(&out.join(name), &fb);
                if fb.clipped {
                    eprintln!("FAIL: demo {key} crow {sc:?} clipped at {w}x{h}");
                    failed = true;
                }
            }
            for sc in AgcScreen::ALL {
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &demo_state, sc, false, &network::NetUi::default());
                let name = format!("demo-{key}-agc-{:?}-{w}x{h}.ppm", sc).to_lowercase();
                write_ppm(&out.join(name), &fb);
                if fb.clipped {
                    eprintln!("FAIL: demo {key} agc {sc:?} clipped at {w}x{h}");
                    failed = true;
                }
            }
        }
    }
    // Sunon 12 fixture: Flow + Inverter detail + drawer, both sizes.
    {
        let fixture =
            open_solar_esp32_common::gateway::fixture_live_state("sunon12", "ruixu", 1, 2, 120_000);
        for (w, h) in [(1280, 800), (800, 480)] {
            for sc in [
                crow_screens::CrowScreen::Flow,
                crow_screens::CrowScreen::Inverter,
            ] {
                for theme in [
                    crow_theme::Theme::Light,
                    crow_theme::Theme::Dark,
                    crow_theme::Theme::EInk,
                ] {
                    let mut fb = Fb::new_sized(w, h);
                    let ui = crow_screens::Ui {
                        screen: sc,
                        theme,
                        ..Default::default()
                    };
                    crow_screens::render(&mut fb, &fixture, &ui);
                    let name =
                        format!("sunon12-crow-{:?}-{:?}-{}x{}.ppm", sc, theme, w, h).to_lowercase();
                    write_ppm(&out.join(name), &fb);
                    if fb.clipped {
                        eprintln!("FAIL: sunon12 crow {:?} clipped at {}x{}", sc, w, h);
                        failed = true;
                    }
                }
            }
        }
    }
    // --- Network screen pass: three tabs + keyboard overlays in
    // --- both UIs at both sizes. Static IP (DHCP off) so the
    // --- Ethernet fields are unlocked; MQTT password editor open
    // --- for the full QWERTY/symbols keyboard.
    {
        let mut net_state = state.clone();
        net_state.net.dhcp = false;
        net_state.net_edit = [
            m::fmt_ip(net_state.net.ip),
            m::fmt_ip(net_state.net.mask),
            m::fmt_ip(net_state.net.gateway),
            m::fmt_ip(net_state.net.dns),
        ];
        for (w, h) in [(1280usize, 800usize), (800, 480)] {
            for tab in 0..3u8 {
                let net_ui = network::NetUi {
                    tab,
                    ..Default::default()
                };
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &net_state, AgcScreen::Network, false, &net_ui);
                write_ppm(&out.join(format!("agc-network-tab{tab}-{w}x{h}.ppm")), &fb);
                if fb.clipped {
                    eprintln!("FAIL: wire network tab {tab} clipped at {w}x{h}");
                    failed = true;
                }
                for theme in [
                    crow_theme::Theme::Light,
                    crow_theme::Theme::Dark,
                    crow_theme::Theme::EInk,
                ] {
                    let mut fb = Fb::new_sized(w, h);
                    let ui = crow_screens::Ui {
                        screen: crow_screens::CrowScreen::Network,
                        theme,
                        net: net_ui,
                        ..Default::default()
                    };
                    crow_screens::render(&mut fb, &net_state, &ui);
                    write_ppm(
                        &out.join(
                            format!("crow-network-tab{tab}-{:?}-{w}x{h}.ppm", theme).to_lowercase(),
                        ),
                        &fb,
                    );
                    if fb.clipped {
                        eprintln!(
                            "FAIL: crow network tab {tab} theme {theme:?} clipped at {w}x{h}"
                        );
                        failed = true;
                    }
                }
            }
            // Keyboards: IP pad (Ethernet) and MQTT password QWERTY.
            for (name, field, tab) in [
                ("ip-pad", network::NetAction::EthField(0), 0u8),
                ("mqtt-kb", network::NetAction::MqttField(3), 1u8),
            ] {
                let mut kb_state = net_state.clone();
                let mut net_ui = network::NetUi {
                    tab,
                    ..Default::default()
                };
                network::apply_net_action(field, &mut kb_state, &mut net_ui);
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &kb_state, AgcScreen::Network, false, &net_ui);
                write_ppm(&out.join(format!("agc-network-{name}-{w}x{h}.ppm")), &fb);
                if fb.clipped {
                    eprintln!("FAIL: wire network {name} clipped at {w}x{h}");
                    failed = true;
                }
                let mut fb = Fb::new_sized(w, h);
                let ui = crow_screens::Ui {
                    screen: crow_screens::CrowScreen::Network,
                    theme: crow_theme::Theme::Light,
                    net: net_ui,
                    ..Default::default()
                };
                crow_screens::render(&mut fb, &kb_state, &ui);
                write_ppm(&out.join(format!("crow-network-{name}-{w}x{h}.ppm")), &fb);
                if fb.clipped {
                    eprintln!("FAIL: crow network {name} clipped at {w}x{h}");
                    failed = true;
                }
            }
        }
    }
    // --- live pass: the gateway's two host fixtures, same screens.
    // --- Wireframe Flow/Battery/HomeLoad/Generator x 2 sizes, Crow
    // --- Flow/Battery/History/Generator x Light theme. No demo data:
    // --- the fixtures come from the gateway's fake transport.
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
            "live-ruixu",
            open_solar_esp32_common::gateway::fixture_live_state("ruixu", "ruixu", 1, 2, 120_000),
        ),
    ] {
        for (w, h) in [(1280, 800), (800, 480)] {
            for sc in [
                AgcScreen::Flow,
                AgcScreen::Battery,
                AgcScreen::HomeLoad,
                AgcScreen::Generator,
            ] {
                let mut fb = Fb::new_sized(w, h);
                render(&mut fb, &fixture, sc, false, &network::NetUi::default());
                let name = format!("{}-agc-{:?}-{}x{}.ppm", prefix, sc, w, h).to_lowercase();
                write_ppm(&out.join(name), &fb);
                if fb.clipped {
                    eprintln!("FAIL: live {:?} clipped a draw at {}x{}", sc, w, h);
                    failed = true;
                }
            }
            for sc in [
                crow_screens::CrowScreen::Flow,
                crow_screens::CrowScreen::Battery,
                crow_screens::CrowScreen::History,
                crow_screens::CrowScreen::Generator,
            ] {
                let mut fb = Fb::new_sized(w, h);
                let ui = crow_screens::Ui {
                    screen: sc,
                    theme: crow_theme::Theme::Light,
                    ..Default::default()
                };
                crow_screens::render(&mut fb, &fixture, &ui);
                let name = format!("{}-crow-{:?}-light-{}x{}.ppm", prefix, sc, w, h).to_lowercase();
                write_ppm(&out.join(name), &fb);
                if fb.clipped {
                    eprintln!("FAIL: live crow {:?} clipped a draw at {}x{}", sc, w, h);
                    failed = true;
                }
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
    println!("ok: AGC 8 screens + menu and Crow 6 screens x 3 themes + drawer + battery p2 + generator running + network tabs/keyboards rendered at 1280x800 and 800x480 with no clipped draws");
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
