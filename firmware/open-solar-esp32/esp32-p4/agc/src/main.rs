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
//! First flash shows the demo ticker (sample values, gently varied) with
//! NO sample-data badge — the AGC never labels its data. Live Modbus
//! readings replace the ticker in Phase 3; the render path does not care
//! where the numbers came from.
//!
//! Touch is ENABLED (GT911 on I2C0, SDA GPIO7 / SCL GPIO8, 0x5D with
//! 0x14 fallback — Waveshare docs, accepted by Kiel but still
//! hardware-unverified against the real board, PLAN.md Q1). If the probe
//! finds no device at either address, touch falls back to disabled and
//! the UI renders with taps doing nothing. The single-threaded loop owns
//! all state, so there is no shared mutex and the muse tap deadlock
//! cannot occur here by construction.

mod crow_screens;
mod crow_theme;
mod font;
mod screens;

#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

#[cfg(target_os = "espidf")]
use open_solar_esp32_common::cpu::{CpuMeter, CpuTemp};
use open_solar_esp32_common::demo;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::dsi::{Display, DsiConfig};
use open_solar_esp32_common::fb::Fb;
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
        CA::GenLocked | CA::GenStart | CA::GenStop => false,
        CA::SwitchToAgc => {
            *mode = UiMode::Agc;
            ui.drawer_open = false;
            true
        }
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

    let mut state = m::sample_state();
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
                            if apply_crow_action(a, &mut crow_ui, &mut mode) {
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }

        // 1 s tick: demo values, clock, CPU load + temp.
        if last_tick.elapsed() >= Duration::from_secs(1) {
            last_tick = Instant::now();
            demo::tick_demo(&mut state, boot.elapsed().as_secs_f64());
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
