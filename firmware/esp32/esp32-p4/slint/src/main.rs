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
use open_solar_esp32_common::eth::EthNetwork;
use open_solar_esp32_common::gateway::{baud_switch, Gateway, PollPlan};
use open_solar_esp32_common::inverters::ruixu;
use open_solar_esp32_common::mqtt::{self, MqttStatus, Telemetry};
use open_solar_esp32_common::netsettings::{self, NVS_NAMESPACE};
use open_solar_esp32_common::ota::{self, OtaHandle};
use open_solar_esp32_common::scanner::{self, ScanConfig, ScanTarget};
use open_solar_esp32_common::selection::{self, BrandSelection};
use open_solar_esp32_common::touch::Touch;

use crate::chirp::Chirp;
use crate::platform::EspPlatform;
use open_solar_esp32_slint::actions::{self, PanelFlags, StoredSettings};
use open_solar_esp32_slint::ui_glue::{push_state, tick_ui, wire_callbacks, UiActions};
use open_solar_esp32_slint::{MainWindow, Model};

/// Shared app state. The UI thread (this one) owns the Slint window; the
/// Modbus tasks only ever touch `state` through this mutex.
struct Shared {
    state: m::SystemState,
    /// Side-effect requests from UI actions (chirp, NVS save,
    /// generator request, OTA taps, menu overlay) — see
    /// `actions::PanelFlags`.
    flags: PanelFlags,
    touch_pressed: bool,
    boot: Instant,
}

struct Actions {
    shared: Arc<Mutex<Shared>>,
}

impl Actions {
    /// Run one shared action transition under the state lock. The
    /// transitions themselves live in `actions` (host-tested, shared
    /// with the simulator); this wrapper only locks.
    fn act(&self, f: impl FnOnce(&mut m::SystemState, &mut PanelFlags)) {
        let mut g = self.shared.lock().unwrap();
        let Shared { state, flags, .. } = &mut *g;
        f(state, flags);
    }
}

impl UiActions for Actions {
    fn navigate(&self, screen: i32) {
        self.act(|s, f| actions::navigate(s, f, screen));
    }
    fn toggle_theme(&self) {
        self.act(actions::toggle_theme);
    }
    fn toggle_sound(&self) {
        self.act(actions::toggle_sound);
    }
    fn toggle_menu(&self) {
        self.act(actions::toggle_menu);
    }
    fn toggle_dhcp(&self) {
        self.act(actions::toggle_dhcp);
    }
    fn cycle_inverter_brand(&self) {
        self.act(actions::cycle_inverter_brand);
    }
    fn cycle_battery_brand(&self) {
        self.act(actions::cycle_battery_brand);
    }
    fn keypad_press(&self, key: slint::SharedString) {
        self.act(|s, f| actions::keypad_press(s, f, key.as_str()));
    }
    fn next_field(&self) {
        self.act(actions::next_field);
    }
    fn select_field(&self, field: i32) {
        self.act(|s, f| actions::select_field(s, f, field));
    }
    fn set_start_soc(&self, v: i32) {
        self.act(|s, f| actions::set_start_soc(s, f, v));
    }
    fn set_stop_soc(&self, v: i32) {
        self.act(|s, f| actions::set_stop_soc(s, f, v));
    }
    fn set_min_run(&self, v: i32) {
        self.act(|s, f| actions::set_min_run(s, f, v));
    }
    fn gen_start(&self) {
        self.act(actions::gen_start);
    }
    fn gen_stop(&self) {
        self.act(actions::gen_stop);
    }
    fn crow_navigate(&self, screen: i32) {
        self.act(|s, f| actions::crow_navigate(s, f, screen));
    }
    fn crow_toggle_drawer(&self) {
        self.act(actions::crow_toggle_drawer);
    }
    fn crow_set_theme(&self, theme: i32) {
        self.act(|s, f| actions::crow_set_theme(s, f, theme));
    }
    fn crow_battery_page(&self, page: i32) {
        self.act(|s, f| actions::crow_battery_page(s, f, page));
    }
    fn crow_detail_page(&self, delta: i32) {
        self.act(|s, f| actions::crow_detail_page(s, f, delta));
    }
    fn crow_set_mode(&self, crow: bool) {
        self.act(|s, f| actions::crow_set_mode(s, f, crow));
    }
    fn settings_tab_select(&self, tab: i32) {
        self.act(|s, f| actions::settings_tab_select(s, f, tab));
    }
    fn mqtt_toggle(&self) {
        self.act(actions::mqtt_toggle);
    }
    fn mqtt_select_field(&self, field: i32) {
        self.act(|s, f| actions::mqtt_select_field(s, f, field));
    }
    fn mqtt_key(&self, key: slint::SharedString) {
        self.act(|s, f| actions::mqtt_key(s, f, key.as_str()));
    }
    fn mqtt_next_field(&self) {
        self.act(actions::mqtt_next_field);
    }
    fn mqtt_done(&self) {
        self.act(actions::mqtt_done);
    }
    fn mqtt_cancel(&self) {
        self.act(actions::mqtt_cancel);
    }
    fn mqtt_toggle_show_pass(&self) {
        self.act(actions::mqtt_toggle_show_pass);
    }
    fn mqtt_toggle_shift(&self) {
        self.act(actions::mqtt_toggle_shift);
    }
    fn mqtt_toggle_symbols(&self) {
        self.act(actions::mqtt_toggle_symbols);
    }
    fn ota_select_host(&self) {
        self.act(actions::ota_select_host);
    }
    fn ota_key(&self, key: slint::SharedString) {
        self.act(|s, f| actions::ota_key(s, f, key.as_str()));
    }
    fn ota_done(&self) {
        self.act(actions::ota_done);
    }
    fn ota_cancel(&self) {
        self.act(actions::ota_cancel);
    }
    fn ota_check(&self) {
        self.act(actions::ota_check);
    }
    fn ota_install(&self) {
        self.act(actions::ota_install);
    }
    fn crow_open_mqtt(&self) {
        self.act(actions::crow_open_mqtt);
    }
}

/// Load settings from NVS into a state (defaults when nothing is stored).
/// Network groups (Ethernet/MQTT/OTA host) load through the shared
/// `netsettings` module — same namespace, keys and defaults as every
/// variant. No Wi-Fi here: the P4 is Ethernet-only. Applying the
/// panel-local keys (with corrupt-value clamping) is the host-tested
/// `actions::apply_stored_settings`.
fn load_settings(nvs: &EspDefaultNvs, state: &mut m::SystemState) {
    let mut brand_buf = [0u8; 32];
    let stored = StoredSettings {
        light: nvs.get_u8("light").ok().flatten(),
        eink: nvs.get_u8("eink").ok().flatten(),
        sound: nvs.get_u8("sound").ok().flatten(),
        start_soc: nvs.get_u8("start_soc").ok().flatten(),
        stop_soc: nvs.get_u8("stop_soc").ok().flatten(),
        min_run: nvs.get_u8("min_run").ok().flatten(),
        inverter_brand: nvs
            .get_str(selection::NVS_KEY_INVERTER, &mut brand_buf)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
        battery_brand: nvs
            .get_str(selection::NVS_KEY_BATTERY, &mut brand_buf)
            .ok()
            .flatten()
            .map(|v| v.to_string()),
    };
    actions::apply_stored_settings(state, &stored);
    netsettings::apply_eth_to_state(&netsettings::load_eth(nvs), state);
    netsettings::apply_mqtt_to_state(&netsettings::load_mqtt(nvs), state);
    // OTA daemon host (Settings -> UPDATE; empty = check unavailable).
    netsettings::apply_ota_host_to_state(&netsettings::load_ota_host(nvs), state);
}

/// Write the settings that changed back to NVS.
fn save_settings(nvs: &EspDefaultNvs, s: &m::SystemState) {
    let _ = nvs.set_u8("light", s.light_theme as u8);
    let _ = nvs.set_u8("eink", s.eink_theme as u8);
    let _ = nvs.set_u8("sound", s.sound_on as u8);
    let _ = nvs.set_u8("start_soc", s.gen.start_soc);
    let _ = nvs.set_u8("stop_soc", s.gen.stop_soc);
    let _ = nvs.set_u8("min_run", s.gen.min_run_h);
    let _ = nvs.set_str(selection::NVS_KEY_INVERTER, &s.inverter_brand);
    let _ = nvs.set_str(selection::NVS_KEY_BATTERY, &s.battery_brand);
    netsettings::save_eth(nvs, &s.net);
    netsettings::save_mqtt(nvs, &netsettings::mqtt_settings_from_state(s));
    netsettings::save_ota_host(nvs, &s.ota.host);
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
        flags: PanelFlags::default(),
        touch_pressed: false,
        boot: Instant::now(),
    }));

    // --- Slint UI ---
    let platform = EspPlatform::new(m::SCREEN_W_LARGE as u32, m::SCREEN_H_LARGE as u32);
    let window = platform.window();
    slint::platform::set_platform(Box::new(platform)).unwrap();
    let ui = MainWindow::new().map_err(|e| anyhow::anyhow!("slint window: {e:?}"))?;
    // Stack high-water mark (Phase 2.3, audit §2.7): the 192 KB main
    // stack exists because MainWindow construction peaks at ~109 KB
    // (see sdkconfig.defaults) — the audit's 32-48 KB trim target is
    // below that measured peak and would fault. Log the real
    // headroom after the peak so a future trim is sized from data:
    // trim only to (192 KB - headroom + margin), never blind.
    // uxTaskGetStackHighWaterMark returns free stack in BYTES on
    // ESP-IDF (StackType_t is uint8_t there, unlike vanilla FreeRTOS
    // words). UNVERIFIED on hardware (no P4 in hand).
    log::info!(
        "stack: main task high-water headroom {} bytes of 196608 after MainWindow::new",
        unsafe { esp_idf_svc::sys::uxTaskGetStackHighWaterMark(core::ptr::null_mut()) }
    );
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
    let network =
        match EthNetwork::bring_up(peripherals.mac, sysloop, &shared.lock().unwrap().state.net) {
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
    if ota::spawn(m::ota::VARIANT_SLINT_P4, ota_handle.clone()) {
        log::info!(
            "ota: update client registered, thread spawns on first tap (firmware {}, variant {})",
            ota::FIRMWARE_VERSION,
            m::ota::VARIANT_SLINT_P4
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
                    .map(|g| netsettings::mqtt_settings_from_state(&g.state))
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
                    g.flags.chirp = true;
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
                if g.flags.ota_host_changed {
                    g.flags.ota_host_changed = false;
                    let host = g.state.ota.host.clone();
                    ota_handle.reset(&host);
                }
                if g.flags.ota_check {
                    g.flags.ota_check = false;
                    let host = g.state.ota.host.clone();
                    ota_handle.request_check(&host);
                }
                if g.flags.ota_install {
                    g.flags.ota_install = false;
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
                let menu_open = g.flags.menu_open;
                let save = if g.flags.settings_dirty {
                    g.flags.settings_dirty = false;
                    Some(state.clone())
                } else {
                    None
                };
                let gen_req = if g.flags.gen_start || g.flags.gen_stop {
                    let r = g.flags.gen_start;
                    g.flags.gen_start = false;
                    g.flags.gen_stop = false;
                    Some(r)
                } else {
                    None
                };
                let do_chirp = g.flags.chirp && state.sound_on;
                g.flags.chirp = false;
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
