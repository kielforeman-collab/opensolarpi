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

use crate::screens::{render, AgcScreen};
#[cfg(target_os = "espidf")]
use crate::screens::{hit_at, Action, Layout};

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
    let boot = Instant::now();
    let mut last_tick = Instant::now();
    let mut dirty = true;

    loop {
        // Touch -> tap action. No shared mutex anywhere in this loop, so
        // dispatch cannot deadlock (cf. muse's Dec 8 tap deadlock).
        if let Some(poll) = touch.poll() {
            let (ev, now_pressed) = m::touch_transition(touch_pressed, Some(poll));
            touch_pressed = now_pressed;
            if let Some(m::TouchEvent::Released { x, y }) = ev {
                if let Some(a) = hit_at(x as i32, y as i32, &state, screen, menu_open, &lay) {
                    if apply_action(a, &mut state, &mut screen, &mut menu_open) {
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

        if dirty {
            dirty = false;
            render(&mut fb, &state, screen, menu_open);
            if let Some(d) = &display {
                if let Err(e) = d.push(&fb.buf) {
                    log::error!("agc: panel push failed ({:?})", e);
                }
            }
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
    }
    if failed {
        std::process::exit(1);
    }
    println!("ok: 8 screens + menu rendered at 1280x800 and 800x480 with no clipped draws");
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
