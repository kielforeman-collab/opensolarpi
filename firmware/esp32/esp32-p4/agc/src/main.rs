//! OpenSolarPi ESP32 light monitor — AGC variant.
//!
//! Static phosphor-green wireframe UI on black. No Slint, no animations:
//! the renderer draws straight into a PSRAM RGB565 framebuffer and pushes
//! it to the DSI panel. Values refresh on a 1 s tick; the screen only
//! re-renders when something changed (or once a second for the clock).
//!
//! Separate binary from the muse build (`open-solar-esp32`): own crate,
//! own `Cargo.toml`, own `.bin`. The only shared code is the model crate
//! (state, sample data, CRC, touch transitions).
//!
//! Live mode (Phase 4): the firmware boots into an empty state
//! (`SystemState::empty`, `demo_mode` false) and the Modbus gateway
//! polls the inverter and pack buses in the main loop — readings the
//! gateway cannot decode yet stay stale ("—"), never sample numbers.
//! The old demo ticker is gone from firmware; the host build still
//! renders the sample day for visual regression checks.
//!
//! Touch is ENABLED (GT911 on I2C0, SDA GPIO7 / SCL GPIO8, 0x5D with
//! 0x14 fallback — Waveshare docs, accepted by Kiel but still
//! hardware-unverified against the real board, PLAN.md Q1). If the probe
//! finds no device at either address, touch falls back to disabled and
//! the UI renders with taps doing nothing. The single-threaded loop owns
//! all state, so there is no shared mutex and the muse tap deadlock
//! cannot occur here by construction.

mod crow_hires;
mod crow_screens;
mod crow_theme;
mod font;
mod modbus;
mod screens;

#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

#[cfg(target_os = "espidf")]
use esp_idf_hal::units::Hertz;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::cpu::{CpuMeter, CpuTemp};
use open_solar_esp32_common::demo;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::dsi::{Display, DsiConfig};
use open_solar_esp32_common::fb::Fb;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::gateway::{baud_switch, Gateway, PollPlan, StepOutcome};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::inverters::ruixu;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::scanner::{self, ScanConfig, ScanTarget};
// Host render main doesn't drive selection; the ESP main does.
#[cfg_attr(not(target_os = "espidf"), allow(unused_imports))]
use open_solar_esp32_common::selection::{self, BrandSelection};
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::touch::{Gt911Config, Touch, TOUCH_ADDR, TOUCH_ADDR_ALT};
use open_solar_esp32_model as m;

#[cfg(target_os = "espidf")]
use crate::screens::{hit_at, Action, Layout};
use crate::screens::{render, AgcScreen};

/// Apply one tap action. Returns true if the visible screen changed.
/// ESP only: the host build renders without input.
#[cfg(target_os = "espidf")]
fn apply_action(
    action: Action,
    state: &mut m::SystemState,
    screen: &mut AgcScreen,
    menu_open: &mut bool,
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
            *screen = sc;
            *menu_open = false;
            true
        }
        Action::Back => {
            *screen = AgcScreen::Flow;
            true
        }
        Action::ToggleSound => {
            state.sound_on = !state.sound_on;
            true
        }
        Action::CycleInverter => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_inverter(1);
            state.inverter_brand = sel.inverter.to_string();
            true
        }
        Action::CycleBattery => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_battery(1);
            state.battery_brand = sel.battery.to_string();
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
            ui.screen = sc;
            ui.drawer_open = false;
            true
        }
        CA::BatteryPagePrev => {
            ui.battery_page = ui.battery_page.saturating_sub(1);
            true
        }
        CA::BatteryPageNext => {
            ui.battery_page = (ui.battery_page + 1).min(1);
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
            true
        }
        CA::CycleBattery => {
            let mut sel =
                BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
            sel.cycle_battery(1);
            state.battery_brand = sel.battery.to_string();
            true
        }
        CA::GenLocked | CA::GenStart | CA::GenStop => false,
        CA::SwitchToAgc => {
            *mode = UiMode::Agc;
            ui.drawer_open = false;
            true
        }
    }
}

/// Load the persisted brand selection (NVS namespace "osp32", the
/// same one muse uses; default ruixu/ruixu). Returns the selection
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
    // OTA-installed image (harmless on a factory/USB image). The OTA
    // transport itself is staged for this variant (no network stack
    // yet); partitions + rollback land now so a later transport does
    // not need another partition change.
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
        // Coordinate range and display size are both 1280x800 exactly
        // as before — the 800x480 panel keeps the old 1280-wide touch
        // mapping (preserved, not fixed here).
        Gt911Config {
            addr: TOUCH_ADDR,
            addr_alt: TOUCH_ADDR_ALT,
            touch_w: 1280.0,
            touch_h: 800.0,
            display_w: 1280.0,
            display_h: 800.0,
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
    // --- Same UARTs as the muse variant — the two binaries never
    // --- run at once.
    let (sel, nvs) = load_selection();
    state.inverter_brand = sel.inverter.to_string();
    state.battery_brand = sel.battery.to_string();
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
    let mut gateway = Gateway::new(plan, sel.inverter, sel.battery);
    let mut scanned = false;
    let mut last_poll = Instant::now();
    let mut touch_pressed = false;
    let mut screen = AgcScreen::Flow;
    let mut menu_open = false;
    let mut mode = UiMode::Agc;
    let mut crow_ui = crow_screens::Ui::default();
    let boot = Instant::now();
    let mut last_tick = Instant::now();
    let mut last_crow_anim = Instant::now();
    let mut dirty = true;

    loop {
        // Touch -> tap action. No shared mutex anywhere in this loop, so
        // dispatch cannot deadlock (cf. muse's Dec 8 tap deadlock).
        if let Some(poll) = touch.poll() {
            let (ev, now_pressed) = m::touch_transition(touch_pressed, Some(poll));
            touch_pressed = now_pressed;
            if let Some(m::TouchEvent::Released { x, y }) = ev {
                match mode {
                    UiMode::Agc => {
                        if let Some(a) = hit_at(x as i32, y as i32, &state, screen, menu_open, &lay)
                        {
                            if a == Action::SwitchToCrow {
                                mode = UiMode::Crow;
                                menu_open = false;
                                dirty = true;
                            } else if apply_action(a, &mut state, &mut screen, &mut menu_open) {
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
                            if apply_crow_action(a, &mut state, &mut crow_ui, &mut mode) {
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }

        // Brand picker changed the selection: persist, rebuild the
        // plan, clear readings (old-brand values must not show as
        // live), reconfigure any UART whose baud the new brands
        // change (live, no reboot — this loop owns polling, so no
        // poll is in flight), and re-probe.
        let want =
            BrandSelection::from_keys(Some(&state.inverter_brand), Some(&state.battery_brand));
        if want.inverter != gateway.brands().0 || want.battery != gateway.brands().1 {
            log::info!(
                "modbus: brands changed to inverter={} battery={} — re-probing",
                want.inverter,
                want.battery
            );
            save_selection(&nvs, &want);
            let plan = PollPlan::for_selection(&want, ruixu::SLAVE_ID, modbus::SLAVE_PACK_MASTER);
            let switch = baud_switch(baud_inv, baud_packs, &plan);
            if let Some(baud) = switch.inverter {
                match modbus.inverter.as_mut().map(|ch| ch.set_baud(baud)) {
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
                match modbus.packs.as_mut().map(|ch| ch.set_baud(baud)) {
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
            gateway.reselect(plan, &want);
            gateway.apply_to_state(&mut state);
            scanned = false;
            dirty = true;
        }

        // Gateway poll, at most once per 100 ms: one slot per step,
        // round-robin. A step that times out (500 ms per dead bus)
        // still advances the cursor, so a dead device cannot stall
        // the other bus. A successful poll marks the screen dirty.
        if last_poll.elapsed() >= Duration::from_millis(100) {
            last_poll = Instant::now();
            let now_ms = boot.elapsed().as_millis() as u64;
            let outcome = gateway.step(&mut modbus, now_ms);
            gateway.apply_to_state(&mut state);
            if matches!(outcome, StepOutcome::Polled { ok: true, .. }) {
                dirty = true;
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
            dirty = true;
        }

        if dirty {
            dirty = false;
            crow_ui.anim_ms = boot.elapsed().as_millis() as u64;
            match mode {
                UiMode::Agc => render(&mut fb, &state, screen, menu_open),
                UiMode::Crow => crow_screens::render(&mut fb, &state, &crow_ui),
            }
            if let Some(d) = &display {
                if let Err(e) = d.push(&fb.buf) {
                    log::error!("agc: panel push failed ({:?})", e);
                }
            }
            // One scan at boot, after the first frame is up (targeted
            // probes, no sweep): logs what is actually wired up.
            // Re-run after a brand change (scanned reset below).
            if !scanned {
                scanned = true;
                let (inv, batt) = gateway.brands();
                let target = ScanTarget {
                    inverter_brand: inv,
                    battery_brand: batt,
                    inverter_slave: ruixu::SLAVE_ID,
                    pack_master_slave: modbus::SLAVE_PACK_MASTER,
                };
                let report = scanner::run(&mut modbus, &target, &ScanConfig::default());
                log::info!("modbus scan: {:?}", report);
                if let Some(base) = report.sunspec_802_base {
                    gateway.set_sunspec_802_base(base);
                }
            }
        }

        // In the clean-room UI the flow dots crawl on anim_ms; re-render
        // at 5 Hz so the crawl is visible (the 1 s tick above is the
        // only other render trigger). E-ink has no animation.
        if mode == UiMode::Crow
            && crow_ui.theme != crow_theme::Theme::EInk
            && last_crow_anim.elapsed() >= Duration::from_millis(200)
        {
            last_crow_anim = Instant::now();
            dirty = true;
        }

        // Idle-friendly sleep: the old muse loop rendered every 5 ms and
        // starved IDLE0, tripping the task watchdog. This loop sleeps
        // 20 ms per pass and only renders on change or the 1 s tick.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Host build: render every screen (plus the menu) to PPM files under
/// `out/` and assert none of them clips a draw. This is the visual
/// verification path — run `cargo run --release`, then view the PNGs.
/// Covers both UIs: the AGC wireframe (8 screens + menu) and the
/// clean-room Crow UI (5 screens x 3 themes, drawer open, battery
/// page 2, generator running).
#[cfg(not(target_os = "espidf"))]
fn main() {
    let mut state = m::sample_state();
    demo::tick_demo(&mut state, 120.0);
    state.cpu_temp_c = Some(42.0);
    let out = std::path::Path::new("out");
    std::fs::create_dir_all(out).unwrap();
    let mut failed = false;
    for (w, h) in [(1280, 800), (800, 480)] {
        for sc in AgcScreen::ALL {
            let mut fb = Fb::new_sized(w, h);
            render(&mut fb, &state, sc, false);
            let name = format!("agc-{:?}-{}x{}.ppm", sc, w, h).to_lowercase();
            write_ppm(&out.join(name), &fb);
            if fb.clipped {
                eprintln!("FAIL: screen {:?} clipped a draw at {}x{}", sc, w, h);
                failed = true;
            }
        }
        let mut fb = Fb::new_sized(w, h);
        render(&mut fb, &state, AgcScreen::Flow, true);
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
                render(&mut fb, &fixture, sc, false);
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
    println!("ok: AGC 8 screens + menu and Crow 5 screens x 3 themes + drawer + battery p2 + generator running rendered at 1280x800 and 800x480 with no clipped draws");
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
