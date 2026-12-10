//! OpenSolarPi ESP32 light monitor — CrowPanel variant.
//!
//! Clean-room best-practices UI for the Elecrow CrowPanel 7.0
//! (ESP32-S3, 800x480 RGB) — direct framebuffer drawing, no Slint, no
//! LVGL, no Python. Separate binary from the muse/agc builds (`crowpanel`):
//! own crate, own `Cargo.toml`, own `.bin`. The only shared code is the
//! model crate (state, sample data, CRC, touch transitions).
//!
//! First flash shows the demo ticker (sample values, gently varied) with
//! the strip reading "DEMO - SAMPLE" — the demo is labelled on screen,
//! unlike AGC. Live Modbus readings replace the ticker in Phase 3; the
//! render path does not care where the numbers came from.
//!
//! Touch is ENABLED (GT911 on I2C0, SDA GPIO19 / SCL GPIO20, 0x5D with
//! 0x14 fallback — Elecrow wiki, accepted by Kiel but still
//! hardware-unverified against the real unit's strapping). If the probe
//! finds no device at either address, touch falls back to disabled and
//! the UI renders with taps doing nothing. The single-threaded loop owns
//! all state, so there is no shared mutex and the muse tap deadlock
//! cannot occur here by construction.
//!
//! Generator Start/Stop lives ONLY on the Generator screen and stays
//! LOCKED (gen_locked) until a live Modbus link is verified — the button
//! renders disabled with a "LOCKED - NO LIVE LINK" note, and taps on it
//! do nothing. There is no write path in this crate at all.

#[cfg(target_os = "espidf")]
mod display;
mod fb;
mod font;
mod modbus;
mod screens;
mod theme;

#[cfg(target_os = "espidf")]
use std::time::{Duration, Instant};

#[cfg(target_os = "espidf")]
use open_solar_esp32_common::cpu::{CpuMeter, CpuTemp};
use open_solar_esp32_common::demo;
use open_solar_esp32_common::inverters::ruixu;
#[cfg(target_os = "espidf")]
use open_solar_esp32_common::touch::{Gt911Config, Touch, TOUCH_ADDR, TOUCH_ADDR_ALT};
use open_solar_esp32_model as m;

#[cfg(target_os = "espidf")]
use crate::display::Display;
use crate::fb::Fb;
#[cfg(target_os = "espidf")]
use crate::screens::{hit_at, Action, Layout};
use crate::screens::{render, CrowScreen, Ui};
use crate::theme::Theme;

/// Apply one tap action. Returns true if the visible screen changed.
/// ESP only (the host build renders, it does not take taps).
#[cfg(target_os = "espidf")]
fn apply_action(action: Action, state: &mut m::SystemState, ui: &mut Ui) -> bool {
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
    let display = match Display::new(peripherals.pins.gpio2.into()) {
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

    // One full RGB565 frame in PSRAM (800x480 = 768 KB).
    let mut fb = Fb::new_sized(crate::display::PANEL_W, crate::display::PANEL_H);
    let lay = Layout::for_800x480();
    log::info!(
        "crowpanel: framebuffer {} KB in {}",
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
            touch_w: 800.0,
            touch_h: 480.0,
            display_w: 800.0,
            display_h: 480.0,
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
    // Modbus shared bus (UART1, TX 43 / RX 44, DE 38 if the module needs
    // one). Read-only probing only; the register map is unverified, so
    // the UI stays on demo data regardless of what answers.
    let mut bus = match modbus::SharedBus::new(
        peripherals.uart1,
        peripherals.pins.gpio43.into(),
        peripherals.pins.gpio44.into(),
        Some(peripherals.pins.gpio38.into()),
    ) {
        Ok(b) => Some(b),
        Err(e) => {
            log::error!("modbus: UART1 init failed ({:?}) — demo data only", e);
            None
        }
    };

    let mut ui = Ui::default();
    let mut touch_pressed = false;
    let boot = Instant::now();
    let mut last_tick = Instant::now();
    let mut last_anim = Instant::now();
    let mut dirty = true;
    let mut probed = false;

    loop {
        // Touch -> tap action. No shared mutex anywhere in this loop, so
        // dispatch cannot deadlock (cf. muse's Dec 8 tap deadlock).
        if let Some(poll) = touch.poll() {
            let (ev, now_pressed) = m::touch_transition(touch_pressed, Some(poll));
            touch_pressed = now_pressed;
            if let Some(m::TouchEvent::Released { x, y }) = ev {
                if let Some(a) = hit_at(x as i32, y as i32, &state, &ui, &lay) {
                    if apply_action(a, &mut state, &mut ui) {
                        dirty = true;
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

        // Flow-dot crawl (colour themes only, Flow screen only). The
        // dots move every 200 ms; E-ink is static by design.
        if ui.screen == CrowScreen::Flow
            && ui.theme != Theme::EInk
            && last_anim.elapsed() >= Duration::from_millis(200)
        {
            last_anim = Instant::now();
            ui.anim_ms = boot.elapsed().as_millis() as u64;
            dirty = true;
        }

        if dirty {
            dirty = false;
            render(&mut fb, &state, &ui);
            if let Some(d) = &display {
                if let Err(e) = d.push(&fb.buf) {
                    log::error!("crowpanel: panel push failed ({:?})", e);
                }
            }
            // One read-only probe after the first frame, so a wired bus
            // is discovered without delaying the first paint. Answering
            // does NOT make the link live for the UI (the register map
            // is still unverified — see modbus.rs).
            if !probed {
                probed = true;
                if let Some(b) = &mut bus {
                    let found = b.probe_slaves(ruixu::SLAVE_ID..=modbus::SLAVE_BMS);
                    log::info!(
                        "crowpanel: modbus probe found slaves {:?} (register map unverified — staying on demo)",
                        found
                    );
                }
            }
        }

        // Idle-friendly sleep: the old muse loop rendered every 5 ms and
        // starved IDLE0, tripping the task watchdog. This loop sleeps
        // 20 ms per pass and only renders on change, the 1 s tick, or
        // the 200 ms flow-dot step.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Host build: render every screen in every theme to PPM files under
/// `out/` and assert none of them clips a draw. This is the visual
/// verification path — run `cargo run --release`, then view the PNGs
/// (convert with `ffmpeg -i out/x.ppm out/x.png`).
#[cfg(not(target_os = "espidf"))]
fn main() {
    let mut state = m::sample_state();
    demo::tick_demo(&mut state, 120.0);
    state.cpu_temp_c = Some(42.0);
    let out = std::path::Path::new("out");
    std::fs::create_dir_all(out).unwrap();
    let mut failed = false;
    let mut n = 0usize;

    // 5 screens x 3 themes.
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
    // Flow with the crawl dots advanced (Light) — proves the dots move.
    let ui = Ui {
        screen: CrowScreen::Flow,
        theme: Theme::Light,
        anim_ms: 1200,
        ..Default::default()
    };
    render_one(
        &out.join("crowpanel-flow-anim-light.ppm"),
        &state,
        &ui,
        &mut failed,
    );
    n += 1;

    if failed {
        std::process::exit(1);
    }
    println!("ok: {} renders at 800x480 with no clipped draws", n);
}

#[cfg(not(target_os = "espidf"))]
fn render_one(path: &std::path::Path, s: &m::SystemState, ui: &Ui, failed: &mut bool) {
    // The common framebuffer defaults to the 1280x800 P4 panel; this
    // panel is 800x480.
    let mut fb = Fb::new_sized(800, 480);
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
