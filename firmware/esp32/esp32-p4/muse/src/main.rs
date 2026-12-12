//! OpenSolarPi ESP32 light monitor — firmware entry.
//!
//! ESP-IDF v5.5.x + std Rust + Slint (PLAN.md). One full-screen window
//! (1280x800, RGB565 in PSRAM), driven from this thread; Modbus poll and
//! housekeeping run on their own FreeRTOS-backed std threads.
//!
//! Live mode (Phase 4): the firmware boots into an empty state
//! (`SystemState::empty`, `demo_mode` false) and the poll thread fills
//! it from the Modbus gateway — readings the gateway cannot decode yet
//! stay stale ("—"), never sample numbers. No hardware is in hand while
//! this is written, so the display / touch / Ethernet / RS485 pins are
//! the plan's placeholders (Q1) — a wrong pin fails safe (no link,
//! stale readings), never a crash.

mod chirp;
mod modbus;
mod network;
mod platform;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use esp_idf_hal::units::Hertz;
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::log::EspLogger;
use esp_idf_svc::nvs::{EspDefaultNvs, EspDefaultNvsPartition, EspNvs};
use esp_idf_svc::sys::link_patches;
use open_solar_esp32_model as m;
use slint::platform::software_renderer::Rgb565Pixel;
use slint::ComponentHandle;

use open_solar_esp32_common::cpu::CpuMeter;
use open_solar_esp32_common::dsi::{Display, DsiConfig};
use open_solar_esp32_common::gateway::{baud_switch, Gateway, PollPlan};
use open_solar_esp32_common::inverters::ruixu;
use open_solar_esp32_common::mqtt::{self, MqttSettings, MqttStatus, Telemetry};
use open_solar_esp32_common::ota::{self, OtaHandle};
use open_solar_esp32_common::scanner::{self, ScanConfig, ScanTarget};
use open_solar_esp32_common::selection::{self, BrandSelection};
use open_solar_esp32_common::touch::Touch;

use crate::chirp::Chirp;
use crate::platform::EspPlatform;
use open_solar_esp32::ui_glue::{push_state, tick_ui, wire_callbacks, UiActions};
use open_solar_esp32::{MainWindow, Model};

/// NVS namespace for this monitor's settings.
const NVS_NAMESPACE: &str = "osp32";

/// Shared app state. The UI thread (this one) owns the Slint window; the
/// Modbus tasks only ever touch `state` through this mutex.
struct Shared {
    state: m::SystemState,
    /// A settings change needs an NVS write (done in the main loop).
    settings_dirty: bool,
    /// Generator start/stop requested from the UI (honoured only when unlocked).
    gen_start: bool,
    gen_stop: bool,
    /// A tap happened — play the chirp once (if sound is on).
    chirp: bool,
    /// OTA taps for the main loop to hand to the OTA thread handle
    /// (explicit CHECK / INSTALL only — nothing runs on its own).
    ota_check: bool,
    ota_install: bool,
    /// Daemon host was edited: prior check results no longer apply.
    ota_host_changed: bool,
    menu_open: bool,
    touch_pressed: bool,
    boot: Instant,
}

struct Actions {
    shared: Arc<Mutex<Shared>>,
}

impl Actions {
    fn with_state(&self, f: impl FnOnce(&mut m::SystemState)) {
        let mut g = self.shared.lock().unwrap();
        f(&mut g.state);
        g.settings_dirty = true;
    }
    fn tap(&self) {
        let mut g = self.shared.lock().unwrap();
        g.chirp = true;
    }
}

impl UiActions for Actions {
    fn navigate(&self, screen: i32) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.screen = m::Screen::from_index(screen);
        g.menu_open = false;
    }
    fn toggle_theme(&self) {
        self.tap();
        self.with_state(|s| {
            s.light_theme = !s.light_theme;
            s.eink_theme = false;
        });
    }
    fn toggle_sound(&self) {
        self.tap();
        self.with_state(|s| s.sound_on = !s.sound_on);
    }
    fn toggle_menu(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.menu_open = !g.menu_open;
    }
    fn toggle_dhcp(&self) {
        self.tap();
        self.with_state(|s| {
            s.net.dhcp = !s.net.dhcp;
            if !s.net.dhcp {
                // Start editing from the saved values.
                s.net_edit = [
                    m::fmt_ip(s.net.ip),
                    m::fmt_ip(s.net.mask),
                    m::fmt_ip(s.net.gateway),
                    m::fmt_ip(s.net.dns),
                ];
            } else {
                // Back to DHCP: discard the edit, re-apply on next connect.
                s.net_edit = [
                    m::fmt_ip(s.net.ip),
                    m::fmt_ip(s.net.mask),
                    m::fmt_ip(s.net.gateway),
                    m::fmt_ip(s.net.dns),
                ];
            }
        });
    }
    fn cycle_inverter_brand(&self) {
        self.tap();
        self.with_state(|s| {
            let mut sel =
                BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
            sel.cycle_inverter(1);
            s.inverter_brand = sel.inverter.to_string();
        });
    }
    fn cycle_battery_brand(&self) {
        self.tap();
        self.with_state(|s| {
            let mut sel =
                BrandSelection::from_keys(Some(&s.inverter_brand), Some(&s.battery_brand));
            sel.cycle_battery(1);
            s.battery_brand = sel.battery.to_string();
        });
    }
    fn keypad_press(&self, key: slint::SharedString) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        let field = g.state.keypad_field as usize;
        let cur = &mut g.state.net_edit[field];
        match key.as_str() {
            "⌫" => {
                cur.pop();
            }
            "." => {
                if cur.len() < 15 && !cur.ends_with('.') && cur.matches('.').count() < 3 {
                    cur.push('.');
                }
            }
            d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
                if cur.len() < 15 {
                    cur.push_str(d);
                }
            }
            _ => {}
        }
        g.settings_dirty = true;
    }
    fn next_field(&self) {
        self.tap();
        self.commit_field();
        let mut g = self.shared.lock().unwrap();
        g.state.keypad_field = (g.state.keypad_field + 1) % 4;
    }
    fn select_field(&self, field: i32) {
        self.tap();
        self.commit_field();
        let mut g = self.shared.lock().unwrap();
        g.state.keypad_field = field.clamp(0, 3) as u8;
    }
    fn set_start_soc(&self, v: i32) {
        self.with_state(|s| {
            s.gen.start_soc = v.clamp(10, 50) as u8;
            s.gen.clamp();
        });
    }
    fn set_stop_soc(&self, v: i32) {
        self.with_state(|s| {
            s.gen.stop_soc = v.clamp(60, 100) as u8;
            s.gen.clamp();
        });
    }
    fn set_min_run(&self, v: i32) {
        self.with_state(|s| {
            s.gen.min_run_h = v.clamp(1, 4) as u8;
        });
    }
    fn gen_start(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.gen_start = true;
    }
    fn gen_stop(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.gen_stop = true;
    }
    fn crow_navigate(&self, screen: i32) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.crow_screen = m::CrowScreen::from_index(screen);
        g.state.crow_drawer_open = false;
    }
    fn crow_toggle_drawer(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.crow_drawer_open = !g.state.crow_drawer_open;
    }
    fn crow_set_theme(&self, theme: i32) {
        self.tap();
        self.with_state(|s| match theme {
            0 => {
                s.light_theme = true;
                s.eink_theme = false;
            }
            1 => {
                s.light_theme = false;
                s.eink_theme = false;
            }
            2 => s.eink_theme = true,
            _ => {}
        });
    }
    fn crow_battery_page(&self, page: i32) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.crow_battery_page = page.clamp(0, 1) as u8;
    }
    fn crow_set_mode(&self, crow: bool) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.crow_mode = crow;
        g.state.crow_drawer_open = false;
    }
    fn settings_tab_select(&self, tab: i32) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.settings_tab = tab.clamp(0, 3) as u8;
        g.state.mqtt.cancel_edit();
        g.state.ota.cancel_edit();
    }
    fn mqtt_toggle(&self) {
        self.tap();
        self.with_state(|s| {
            s.mqtt.enabled = !s.mqtt.enabled;
            if !s.mqtt.enabled {
                s.mqtt.cancel_edit();
            }
        });
    }
    fn mqtt_select_field(&self, field: i32) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.begin_edit(field.clamp(0, 5) as u8);
    }
    fn mqtt_key(&self, key: slint::SharedString) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.key_press(key.as_str());
    }
    fn mqtt_next_field(&self) {
        self.tap();
        self.with_state(|s| s.mqtt.next_field());
    }
    fn mqtt_done(&self) {
        self.tap();
        self.with_state(|s| {
            s.mqtt.commit_edit();
        });
    }
    fn mqtt_cancel(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.cancel_edit();
    }
    fn mqtt_toggle_show_pass(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.show_password = !g.state.mqtt.show_password;
    }
    fn mqtt_toggle_shift(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.shift = !g.state.mqtt.shift;
        if g.state.mqtt.shift {
            g.state.mqtt.symbols = false;
        }
    }
    fn mqtt_toggle_symbols(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.mqtt.symbols = !g.state.mqtt.symbols;
        if g.state.mqtt.symbols {
            g.state.mqtt.shift = false;
        }
    }
    fn ota_select_host(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.ota.begin_edit();
    }
    fn ota_key(&self, key: slint::SharedString) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.ota.key_press(key.as_str());
    }
    fn ota_done(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        if g.state.ota.commit_edit() {
            g.settings_dirty = true;
            g.ota_host_changed = true;
        }
    }
    fn ota_cancel(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.ota.cancel_edit();
    }
    fn ota_check(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.ota.cancel_edit();
        g.ota_check = true;
    }
    fn ota_install(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.ota_install = true;
    }
    fn crow_open_mqtt(&self) {
        self.tap();
        let mut g = self.shared.lock().unwrap();
        g.state.crow_mode = false;
        g.state.crow_drawer_open = false;
        g.state.screen = m::Screen::Settings;
        g.state.settings_tab = 2;
    }
}

impl Actions {
    /// Parse the active field's edit buffer back into the saved settings.
    /// Invalid input is ignored (the edit buffer keeps showing it).
    fn commit_field(&self) {
        let mut g = self.shared.lock().unwrap();
        let field = g.state.keypad_field as usize;
        let text = g.state.net_edit[field].clone();
        if let Some(ip) = parse_ipv4(&text) {
            match field {
                0 => g.state.net.ip = ip,
                1 => g.state.net.mask = ip,
                2 => g.state.net.gateway = ip,
                _ => g.state.net.dns = ip,
            }
            g.settings_dirty = true;
        }
    }
}

fn parse_ipv4(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 {
            return None;
        }
        out[i] = p.parse().ok()?;
    }
    Some(out)
}

/// Load settings from NVS into a state (defaults when nothing is stored).
fn load_settings(nvs: &EspDefaultNvs, state: &mut m::SystemState) {
    if let Ok(Some(v)) = nvs.get_u8("light") {
        state.light_theme = v != 0;
    }
    if let Ok(Some(v)) = nvs.get_u8("eink") {
        state.eink_theme = v != 0;
    }
    if let Ok(Some(v)) = nvs.get_u8("sound") {
        state.sound_on = v != 0;
    }
    if let Ok(Some(v)) = nvs.get_u8("dhcp") {
        state.net.dhcp = v != 0;
    }
    if let Ok(Some(v)) = nvs.get_u8("start_soc") {
        state.gen.start_soc = v;
    }
    if let Ok(Some(v)) = nvs.get_u8("stop_soc") {
        state.gen.stop_soc = v;
    }
    if let Ok(Some(v)) = nvs.get_u8("min_run") {
        state.gen.min_run_h = v;
    }
    state.gen.clamp();
    let mut brand_buf = [0u8; 32];
    let inv = nvs
        .get_str(selection::NVS_KEY_INVERTER, &mut brand_buf)
        .ok()
        .flatten()
        .map(|v| v.to_string());
    let batt = nvs
        .get_str(selection::NVS_KEY_BATTERY, &mut brand_buf)
        .ok()
        .flatten()
        .map(|v| v.to_string());
    let sel = BrandSelection::from_keys(inv.as_deref(), batt.as_deref());
    state.inverter_brand = sel.inverter.to_string();
    state.battery_brand = sel.battery.to_string();
    let mut buf = [0u8; 32];
    for (key, slot) in [
        ("ip", &mut state.net.ip),
        ("mask", &mut state.net.mask),
        ("gw", &mut state.net.gateway),
        ("dns", &mut state.net.dns),
    ] {
        if let Ok(Some(s)) = nvs.get_str(key, &mut buf) {
            if let Some(ip) = parse_ipv4(s) {
                *slot = ip;
            }
        }
    }
    state.net_edit = [
        m::fmt_ip(state.net.ip),
        m::fmt_ip(state.net.mask),
        m::fmt_ip(state.net.gateway),
        m::fmt_ip(state.net.dns),
    ];
    let mqtt = load_mqtt_settings(nvs);
    state.mqtt.enabled = mqtt.enabled;
    state.mqtt.host = mqtt.broker;
    state.mqtt.port = mqtt.port;
    state.mqtt.username = mqtt.username.unwrap_or_default();
    state.mqtt.password = mqtt.password.unwrap_or_default();
    state.mqtt.panel_id = mqtt.panel_id;
    state.mqtt.prefix = mqtt.topic_prefix;
    state.mqtt.sync_edit();
    // OTA daemon host (Settings -> UPDATE; empty = check unavailable).
    let mut ota_buf = [0u8; 64];
    if let Ok(Some(host)) = nvs.get_str("ota_host", &mut ota_buf) {
        state.ota.host = host.to_string();
        state.ota.edit = state.ota.host.clone();
        if m::ota::valid_daemon_host(&state.ota.host) {
            state.ota.status = m::ota::OtaState::Idle;
        }
    }
}

/// Write the settings that changed back to NVS.
fn save_settings(nvs: &EspDefaultNvs, s: &m::SystemState) {
    let _ = nvs.set_u8("light", s.light_theme as u8);
    let _ = nvs.set_u8("eink", s.eink_theme as u8);
    let _ = nvs.set_u8("sound", s.sound_on as u8);
    let _ = nvs.set_u8("dhcp", s.net.dhcp as u8);
    let _ = nvs.set_u8("start_soc", s.gen.start_soc);
    let _ = nvs.set_u8("stop_soc", s.gen.stop_soc);
    let _ = nvs.set_u8("min_run", s.gen.min_run_h);
    let _ = nvs.set_str("ip", &m::fmt_ip(s.net.ip));
    let _ = nvs.set_str("mask", &m::fmt_ip(s.net.mask));
    let _ = nvs.set_str("gw", &m::fmt_ip(s.net.gateway));
    let _ = nvs.set_str("dns", &m::fmt_ip(s.net.dns));
    let _ = nvs.set_str(selection::NVS_KEY_INVERTER, &s.inverter_brand);
    let _ = nvs.set_str(selection::NVS_KEY_BATTERY, &s.battery_brand);
    let _ = nvs.set_u8("mqtt_en", s.mqtt.enabled as u8);
    let _ = nvs.set_str("mqtt_host", &s.mqtt.host);
    let _ = nvs.set_u16("mqtt_port", s.mqtt.port);
    let _ = nvs.set_str("mqtt_user", &s.mqtt.username);
    let _ = nvs.set_str("mqtt_pass", &s.mqtt.password);
    let _ = nvs.set_str("mqtt_id", &s.mqtt.panel_id);
    let _ = nvs.set_str("mqtt_pfx", &s.mqtt.prefix);
    let _ = nvs.set_str("ota_host", &s.ota.host);
}

/// MQTT broker settings from NVS (edited on the Settings -> MQTT
/// screen; keys `mqtt_en` (u8), `mqtt_host`, `mqtt_port` (u16),
/// `mqtt_user`, `mqtt_pass`, `mqtt_id` (panel id), `mqtt_pfx` (prefix)).
/// Defaults are disabled with no broker, so an unconfigured panel makes
/// no connection attempts.
fn load_mqtt_settings(nvs: &EspDefaultNvs) -> MqttSettings {
    let mut s = MqttSettings::default();
    if let Ok(Some(v)) = nvs.get_u8("mqtt_en") {
        s.enabled = v != 0;
    }
    if let Ok(Some(v)) = nvs.get_u16("mqtt_port") {
        s.port = v;
    }
    let mut buf = [0u8; 64];
    let mut get = |key: &str| {
        nvs.get_str(key, &mut buf)
            .ok()
            .flatten()
            .map(|v| v.to_string())
            .filter(|v| !v.is_empty())
    };
    if let Some(v) = get("mqtt_host") {
        s.broker = v;
    }
    s.username = get("mqtt_user");
    s.password = get("mqtt_pass");
    if let Some(v) = get("mqtt_id") {
        s.panel_id = v;
    }
    if let Some(v) = get("mqtt_pfx") {
        s.topic_prefix = v;
    }
    s
}

/// Saved MQTT settings from the shared state, for the client thread.
fn mqtt_settings_from_state(s: &m::SystemState) -> MqttSettings {
    MqttSettings {
        enabled: s.mqtt.enabled,
        broker: s.mqtt.host.clone(),
        port: s.mqtt.port,
        username: (!s.mqtt.username.is_empty()).then(|| s.mqtt.username.clone()),
        password: (!s.mqtt.password.is_empty()).then(|| s.mqtt.password.clone()),
        panel_id: s.mqtt.panel_id.clone(),
        topic_prefix: s.mqtt.prefix.clone(),
    }
}

fn main() -> anyhow::Result<()> {
    link_patches();
    EspLogger::initialize_default();

    let peripherals = Peripherals::take()?;
    let sysloop = esp_idf_svc::eventloop::EspSystemEventLoop::take()?;

    // --- settings (NVS) ---
    let nvs_partition = EspDefaultNvsPartition::take()?;
    let nvs = EspNvs::new(nvs_partition, NVS_NAMESPACE, true)?;

    // --- state: live mode — empty until the poll thread fills it.
    // --- No demo fallback in firmware: a reading with no verified
    // --- map stays stale ("—") rather than showing a sample number.
    let mut state = m::SystemState::empty();
    load_settings(&nvs, &mut state);
    let shared = Arc::new(Mutex::new(Shared {
        state,
        settings_dirty: false,
        gen_start: false,
        gen_stop: false,
        chirp: false,
        ota_check: false,
        ota_install: false,
        ota_host_changed: false,
        menu_open: false,
        touch_pressed: false,
        boot: Instant::now(),
    }));

    // --- Slint UI ---
    let platform = EspPlatform::new(m::SCREEN_W_LARGE as u32, m::SCREEN_H_LARGE as u32);
    let window = platform.window();
    slint::platform::set_platform(Box::new(platform)).unwrap();
    let ui = MainWindow::new().map_err(|e| anyhow::anyhow!("slint window: {e:?}"))?;
    wire_callbacks(
        &ui,
        Arc::new(Actions {
            shared: shared.clone(),
        }),
    );
    {
        let g = shared.lock().unwrap();
        push_state(&ui, &g.state);
        ui.global::<Model>().set_menu_open(false);
    }

    // --- display (10.1-inch DSI panel, 1280x800) ---
    let display = match Display::new(DsiConfig::p4_1280x800()) {
        Ok(d) => Some(d),
        Err(e) => {
            log::error!("display: init failed ({:?}) — UI runs headless", e);
            None
        }
    };

    // --- touch (disabled until the wiring is confirmed, Q1) ---
    let mut touch = Touch::disabled();

    // --- network (may fail on placeholder pins — UI shows Disconnected) ---
    let network = match network::Network::bring_up(
        peripherals.mac,
        sysloop,
        &shared.lock().unwrap().state.net,
    ) {
        Ok(n) => {
            log::info!("network: up");
            Some(n)
        }
        Err(e) => {
            log::error!(
                "network: bring-up failed ({:?}) — continuing without Ethernet",
                e
            );
            None
        }
    };
    let network = Arc::new(Mutex::new(network));

    // --- OTA rollback confirm + update thread (OTA.md). The UI is up
    // and network bring-up was attempted: this boot demonstrably works,
    // so confirm the running image (cancels bootloader rollback for a
    // freshly OTA-installed image; harmless on a factory/USB image).
    // Before spawning the OTA thread — EspOta is a singleton.
    match ota::mark_running_valid() {
        Ok(()) => log::info!("ota: running image confirmed (rollback cancelled)"),
        Err(e) => log::warn!("{e}"),
    }
    let ota_handle = OtaHandle::new();
    {
        let host = shared.lock().unwrap().state.ota.host.clone();
        ota_handle.reset(&host);
    }
    if ota::spawn(m::ota::VARIANT_MUSE_P4, ota_handle.clone()) {
        log::info!(
            "ota: update thread started (firmware {}, variant {})",
            ota::FIRMWARE_VERSION,
            m::ota::VARIANT_MUSE_P4
        );
    }

    // --- MQTT client (common::mqtt): publishes fresh telemetry to the
    // Pi's Mosquitto under {prefix}/panel/{id}/…, retained status + LWT,
    // subscribes only to the daemon's {prefix}/status. No control path.
    // Settings come from the Settings -> MQTT screen via the shared
    // state; the client re-reads them on reconnect, so edits apply
    // without a reboot. Disabled by default; the thread retries with
    // backoff, so a down broker or a not-yet-up Ethernet link is a
    // wait, not a failure. UNVERIFIED on hardware.
    let mqtt_status = Arc::new(MqttStatus::default());
    {
        let shared_settings = shared.clone();
        let shared_mqtt = shared.clone();
        if mqtt::spawn(
            move || {
                shared_settings
                    .lock()
                    .map(|g| mqtt_settings_from_state(&g.state))
                    .unwrap_or_default()
            },
            mqtt_status.clone(),
            move || {
                shared_mqtt
                    .lock()
                    .map(|g| Telemetry::from_state(&g.state))
                    .unwrap_or_default()
            },
        ) {
            log::info!("mqtt: client thread started");
        }
    }

    // --- Modbus channels + gateway poll thread (Phase 4, live mode).
    // --- UART1 = inverter bus, UART2 = pack bus (PLAN.md §5). Pins
    // --- are the Q1 placeholders in `modbus` — set them from the
    // --- schematic; a wrong pin fails safe (no link, stale readings).
    // --- Shared with housekeeping so it can evaluate the fail-safe
    // --- generator re-lock from live link state (PLAN.md §7).
    // --- Installed brands from settings (NVS, default ruixu/ruixu —
    // --- the reference install). The poll thread watches the state
    // --- keys and reselects live when the picker changes them.
    let sel = {
        let g = shared.lock().unwrap();
        BrandSelection::from_keys(Some(&g.state.inverter_brand), Some(&g.state.battery_brand))
    };
    log::info!(
        "modbus: brands inverter={} battery={}",
        sel.inverter,
        sel.battery
    );
    let plan = PollPlan::for_selection(&sel, ruixu::SLAVE_ID, modbus::SLAVE_PACK_MASTER);
    if plan.shared_bus_conflict {
        log::warn!("modbus: inverter/pack RTU settings conflict — separate UARTs in use");
    }
    let mut baud_inv = plan.inverter_baud();
    let mut baud_packs = plan.packs_baud();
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
    let modbus = Arc::new(Mutex::new(modbus));

    // --- poll thread: one scan at boot, then gateway steps at 10 Hz.
    // --- Owns the `Gateway`; locks the shared `Modbus` per step, then
    // --- applies the view under the shared-state lock. Lock order is
    // --- modbus -> shared, same as housekeeping — never nested the
    // --- other way round. A step that times out (500 ms per dead bus)
    // --- still advances the round-robin cursor, so a dead device
    // --- cannot stall the other bus.
    let shared_poll = shared.clone();
    let modbus_poll = modbus.clone();
    let boot_poll = shared.lock().unwrap().boot;
    std::thread::Builder::new()
        .name("modbus-poll".into())
        .stack_size(8192)
        .spawn(move || {
            let mut gateway = Gateway::new(plan, sel.inverter, sel.battery);
            // One scan at boot (targeted probes, no sweep): logs what
            // is actually wired up, then polling starts. Re-run on
            // every brand change (re-probe the new selection).
            let scan = |mb: &mut modbus::Modbus, gateway: &mut Gateway| {
                let (inv, batt) = gateway.brands();
                let target = ScanTarget {
                    inverter_brand: inv,
                    battery_brand: batt,
                    inverter_slave: ruixu::SLAVE_ID,
                    pack_master_slave: modbus::SLAVE_PACK_MASTER,
                };
                let report = scanner::run(mb, &target, &ScanConfig::default());
                log::info!("modbus scan: {:?}", report);
                if let Some(base) = report.sunspec_802_base {
                    gateway.set_sunspec_802_base(base);
                }
            };
            {
                let mut mb = modbus_poll.lock().unwrap();
                scan(&mut mb, &mut gateway);
            }
            let mut link_was_live = false;
            loop {
                // Brand picker changed the selection: rebuild the
                // plan, clear the view (old-brand readings must not
                // show as live), drop the UI to "—", reconfigure any
                // UART whose baud the new brands change (live, no
                // reboot — this thread owns polling, so no poll is
                // in flight), and re-probe.
                let want = {
                    let g = shared_poll.lock().unwrap();
                    BrandSelection::from_keys(
                        Some(&g.state.inverter_brand),
                        Some(&g.state.battery_brand),
                    )
                };
                if want.inverter != gateway.brands().0 || want.battery != gateway.brands().1 {
                    log::info!(
                        "modbus: brands changed to inverter={} battery={} — re-probing",
                        want.inverter,
                        want.battery
                    );
                    let plan =
                        PollPlan::for_selection(&want, ruixu::SLAVE_ID, modbus::SLAVE_PACK_MASTER);
                    let switch = baud_switch(baud_inv, baud_packs, &plan);
                    gateway.reselect(plan, &want);
                    {
                        let mut g = shared_poll.lock().unwrap();
                        gateway.apply_to_state(&mut g.state);
                    }
                    let mut mb = modbus_poll.lock().unwrap();
                    if let Some(baud) = switch.inverter {
                        match mb.inverter.as_mut().map(|ch| ch.set_baud(baud)) {
                            Some(Ok(())) => {
                                log::info!("modbus: UART1 baud {} -> {} (live)", baud_inv, baud);
                                baud_inv = baud;
                            }
                            Some(Err(e)) => log::error!(
                                "modbus: UART1 baud switch to {} failed ({:?}) — staying at {}",
                                baud,
                                e,
                                baud_inv
                            ),
                            None => baud_inv = baud,
                        }
                    }
                    if let Some(baud) = switch.packs {
                        match mb.packs.as_mut().map(|ch| ch.set_baud(baud)) {
                            Some(Ok(())) => {
                                log::info!("modbus: UART2 baud {} -> {} (live)", baud_packs, baud);
                                baud_packs = baud;
                            }
                            Some(Err(e)) => log::error!(
                                "modbus: UART2 baud switch to {} failed ({:?}) — staying at {}",
                                baud,
                                e,
                                baud_packs
                            ),
                            None => baud_packs = baud,
                        }
                    }
                    scan(&mut mb, &mut gateway);
                }
                let now_ms = boot_poll.elapsed().as_millis() as u64;
                {
                    let mut mb = modbus_poll.lock().unwrap();
                    gateway.step(&mut *mb, now_ms);
                }
                {
                    let mut g = shared_poll.lock().unwrap();
                    gateway.apply_to_state(&mut g.state);
                    if g.state.modbus_link_live != link_was_live {
                        link_was_live = g.state.modbus_link_live;
                        log::info!("modbus: link {}", if link_was_live { "UP" } else { "DOWN" });
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })?;

    // --- speaker: none fitted (SPEAKER_GPIO = -1) ---
    let mut chirp: Chirp<esp_idf_hal::ledc::LowSpeed> = Chirp::new(None);

    // --- housekeeping: CPU meter + clock + staleness + lock, 1 s ---
    let shared_hk = shared.clone();
    let network_hk = network.clone();
    let modbus_hk = modbus.clone();
    let mqtt_status_hk = mqtt_status.clone();
    std::thread::Builder::new()
        .name("housekeeping".into())
        .stack_size(4096)
        .spawn(move || {
            let mut cpu = CpuMeter::new();
            loop {
                let pct = cpu.sample();
                let (uptime, link, ip) = {
                    let g = shared_hk.lock().unwrap();
                    let up = g.boot.elapsed();
                    (up, g.state.link_up, g.state.current_ip)
                };
                let (link_now, ip_now) = {
                    let n = network_hk.lock().unwrap();
                    match n.as_ref() {
                        Some(net) => (net.is_connected(), net.ip()),
                        None => (false, None),
                    }
                };
                // Live Modbus link state, from the poll thread's
                // channel activity (false while no bus answers — the
                // safe answer until then).
                let modbus_live = modbus_hk.lock().unwrap().link_live();
                {
                    let mut g = shared_hk.lock().unwrap();
                    g.state.cpu_pct = pct;
                    // Clock is uptime until SNTP lands (Phase 4). Honest,
                    // not a real wall clock yet.
                    let secs = uptime.as_secs();
                    g.state.clock_hhmm =
                        format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);
                    // Staleness clock (PLAN.md §4).
                    g.state.now_ms = uptime.as_millis() as u64;
                    if g.state.demo_mode {
                        // Sample data on screen: keep it fresh on purpose
                        // so the demo never goes stale.
                        g.state.mark_all_live();
                    }
                    g.state.modbus_link_live = modbus_live;
                    // Fail-safe generator re-lock, re-evaluated every
                    // second (PLAN.md §7): a dropped link or stale
                    // inverter readings re-lock Start/Stop at once.
                    let inv_stale = g.state.inverter_is_stale();
                    g.state.gen_locked =
                        !m::safety::evaluate_gen_lock(modbus_live, inv_stale).controls_unlocked();
                    if link_now != link || ip_now != ip {
                        g.state.link_up = link_now;
                        g.state.current_ip = ip_now;
                    }
                    // MQTT status pill (client thread atomics).
                    g.state.mqtt.status = mqtt_status_hk
                        .state
                        .load(core::sync::atomic::Ordering::Relaxed);
                    g.state.mqtt.daemon = mqtt_status_hk
                        .daemon
                        .load(core::sync::atomic::Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;

    // --- framebuffer: one full 1280x800 RGB565 frame in PSRAM (~2 MB) ---
    let mut fb = vec![Rgb565Pixel(0); m::SCREEN_W_LARGE as usize * m::SCREEN_H_LARGE as usize];
    log::info!(
        "ui: framebuffer {} KB in {}",
        fb.len() * 2 / 1024,
        if fb.as_ptr() as usize >= 0x3C00_0000 {
            "PSRAM"
        } else {
            "internal RAM"
        }
    );

    // --- main event loop ---
    let mut last_tick = Instant::now();
    let mut last_push = Instant::now();
    // Last state pushed to the UI, for the change-driven push below.
    // (The initial push above already pushed this exact state.)
    let mut last_pushed = shared.lock().unwrap().state.clone();
    let mut last_menu_open = false;
    // Idle passes in a row (no touch, tick, push or draw): the loop then
    // sleeps longer so the FreeRTOS idle task can run. The old loop
    // rendered a full frame every 5 ms and starved IDLE0, which tripped
    // the task watchdog even with a display attached.
    let mut idle_passes = 0u32;
    loop {
        slint::platform::update_timers_and_animations();
        let mut activity = false;

        // Touch -> Slint pointer events.
        //
        // LOCK DISCIPLINE (Dec 8, 2026 — tap deadlock): the press state is
        // snapshotted under the guard, the guard is DROPPED, the event is
        // dispatched, and the guard is taken again to store the new state.
        // Dispatch runs the tapped callback synchronously, and the
        // callback locks `shared` (Actions::tap and friends). Holding the
        // guard across the dispatch deadlocks the same thread — std Mutex
        // is not re-entrant. The Dec 8 tap test proved it: a tap on the
        // SOUND pill froze I2C polling and frame delivery and tripped the
        // task watchdog. See `m::touch_transition` and the simulator
        // regression test `tap_dispatch_does_not_deadlock`.
        if let Some((x, y, pressed)) = touch.poll() {
            let (event, now_pressed) = {
                let g = shared.lock().unwrap();
                m::touch_transition(g.touch_pressed, Some((x, y, pressed)))
            };
            if let Some(ev) = event {
                activity = true;
                use slint::platform::{PointerEventButton, WindowEvent};
                let pos = slint::LogicalPosition::new(x, y);
                let we = match ev {
                    m::TouchEvent::Pressed { .. } => WindowEvent::PointerPressed {
                        position: pos,
                        button: PointerEventButton::Left,
                    },
                    m::TouchEvent::Moved { .. } => WindowEvent::PointerMoved { position: pos },
                    m::TouchEvent::Released { .. } => WindowEvent::PointerReleased {
                        position: pos,
                        button: PointerEventButton::Left,
                    },
                };
                let _ = window.dispatch_event_with_result(we);
                let mut g = shared.lock().unwrap();
                g.touch_pressed = now_pressed;
                if matches!(ev, m::TouchEvent::Pressed { .. }) {
                    g.chirp = true;
                }
            }
        }

        // 100 ms UI tick: clock, CPU.
        if last_tick.elapsed() >= Duration::from_millis(100) {
            last_tick = Instant::now();
            activity = true;
            let g = shared.lock().unwrap();
            tick_ui(&ui, &g.state);
        }

        // Push state at most 4x/s, and only when something visible
        // changed. In steady demo state the only changes are the clock
        // and CPU meter (1x/s from housekeeping), so this drops from 4
        // pushes/s — each rebuilding every model and re-formatting every
        // string — to ~1. The lock is held only for the snapshot; the
        // push itself and NVS + logging happen outside it.
        if last_push.elapsed() >= Duration::from_millis(250) {
            last_push = Instant::now();
            // OTA: hand explicit taps to the update thread and mirror
            // its state into the settings screen (progress percent
            // included). Lock order shared -> ota handle; the OTA
            // thread never locks shared.
            {
                let mut g = shared.lock().unwrap();
                if g.ota_host_changed {
                    g.ota_host_changed = false;
                    let host = g.state.ota.host.clone();
                    ota_handle.reset(&host);
                }
                if g.ota_check {
                    g.ota_check = false;
                    let host = g.state.ota.host.clone();
                    ota_handle.request_check(&host);
                }
                if g.ota_install {
                    g.ota_install = false;
                    let host = g.state.ota.host.clone();
                    ota_handle.request_install(&host);
                }
                let (status, offered) = ota_handle.snapshot();
                g.state.ota.status = status;
                g.state.ota.available_version = offered;
            }
            let (state, menu_open, save, gen_req, do_chirp) = {
                let mut g = shared.lock().unwrap();
                let state = g.state.clone();
                let menu_open = g.menu_open;
                let save = if g.settings_dirty {
                    g.settings_dirty = false;
                    Some(state.clone())
                } else {
                    None
                };
                let gen_req = if g.gen_start || g.gen_stop {
                    let r = g.gen_start;
                    g.gen_start = false;
                    g.gen_stop = false;
                    Some(r)
                } else {
                    None
                };
                let do_chirp = g.chirp && state.sound_on;
                g.chirp = false;
                (state, menu_open, save, gen_req, do_chirp)
            };
            if state != last_pushed || menu_open != last_menu_open {
                push_state(&ui, &state);
                ui.global::<Model>().set_menu_open(menu_open);
                last_pushed = state;
                last_menu_open = menu_open;
                activity = true;
            }
            if save.is_some() || gen_req.is_some() || do_chirp {
                activity = true;
            }

            if let Some(s) = save {
                save_settings(&nvs, &s);
                // Static IP changes need a network restart (Phase 4:
                // re-run bring_up). For now, log it.
                log::info!("settings: saved to NVS");
            }

            // Generator requests go through the safety gate (PLAN.md §7):
            // compile-time lock + live link + fresh readings, or refused.
            if let Some(want_start) = gen_req {
                let cmd = if want_start {
                    m::safety::GenCommand::Start
                } else {
                    m::safety::GenCommand::Stop
                };
                let (link_live, inv_stale) = {
                    let g = shared.lock().unwrap();
                    (g.state.modbus_link_live, g.state.inverter_is_stale())
                };
                match m::safety::authorize_gen_command(cmd, link_live, inv_stale) {
                    Ok(_) => {
                        log::info!(
                            "generator: {} requested (mapping verified)",
                            if want_start { "start" } else { "stop" }
                        );
                        // Phase 5: write the start/stop register via Modbus.
                    }
                    Err(reason) => {
                        log::warn!(
                            "generator: {} refused — {}",
                            if want_start { "start" } else { "stop" },
                            reason.banner()
                        );
                    }
                }
            }

            if do_chirp {
                chirp.chirp();
            }
        }

        // Draw if Slint needs it, then push only the dirty band to the
        // panel. With ReusedBuffer the framebuffer already holds the
        // previous frame, so Slint repaints just the changed region and
        // `render` returns it; a clock tick is a ~60 px band, not a
        // 2 MB full frame.
        if let Some(display) = display.as_ref() {
            let mut region = slint::platform::software_renderer::PhysicalRegion::default();
            let drew = window.draw_if_needed(|renderer| {
                region = renderer.render(&mut fb, m::SCREEN_W_LARGE as usize);
            });
            if drew {
                activity = true;
                let origin = region.bounding_box_origin();
                let size = region.bounding_box_size();
                if size.width > 0 && size.height > 0 {
                    let y0 = origin.y as usize;
                    let y1 = (y0 + size.height as usize).min(m::SCREEN_H_LARGE as usize);
                    if let Err(e) = display.push_band(&fb, y0, y1) {
                        // A band was lost: panel and framebuffer diverged.
                        // Force a full repaint to resync.
                        log::error!("display: push failed ({:?}) — requesting full redraw", e);
                        window.request_redraw();
                    }
                }
            }
        } else {
            // Headless (no display): still render so Slint stays alive.
            window.draw_if_needed(|renderer| {
                renderer.render(&mut fb, m::SCREEN_W_LARGE as usize);
            });
        }

        if activity {
            idle_passes = 0;
            std::thread::sleep(Duration::from_millis(5));
        } else if idle_passes < 4 {
            idle_passes += 1;
            std::thread::sleep(Duration::from_millis(5));
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
