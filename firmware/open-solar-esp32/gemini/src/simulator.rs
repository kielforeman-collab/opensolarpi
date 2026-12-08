//! Phase 1 Desktop Simulator & Headless RGB565 Software-Renderer Verification Engine.
//!
//! Uses Slint's exact embedded `MinimalSoftwareWindow` + `Rgb565Pixel` framebuffer
//! (1280×800 × 2 bytes = 2,048,000 bytes — identical to the ESP32-P4 MIPI-DSI PSRAM layout
//! specified in PLAN.md §5). Supports:
//! - Headless rendering of all 6 screens (1280×800 dark/light/static-keypad/stale + 640×480
//!   essentials fallback) to PNG files with zero external image crates.
//! - Accurate memory-footprint & frame-time measurements against PLAN.md §5.
//! - Interactive desktop window mode (`--features desktop-window`).

use crate::model::{LoadHistory24h, MonitorState, PackReading, PvString};
use crate::settings::{IpDraftEditor, PersistentSettings};
use crate::ui_bridge::{sync_settings_to_ui, sync_telemetry_to_ui};
use crate::{AppWindow, Theme};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::{ComponentHandle, PhysicalSize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::mem::size_of;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

struct SoftwarePlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl slint::platform::Platform for SoftwarePlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> core::time::Duration {
        self.start.elapsed()
    }
}

/// Measured footprint & software-renderer benchmark report (PLAN.md §5, §8 Phase 1).
#[derive(Debug, Clone)]
pub struct SimulatorReport {
    pub monitor_state_bytes: usize,
    pub load_history_bytes: usize,
    pub pack_array_bytes: usize,
    pub string_array_bytes: usize,
    pub settings_blob_bytes: usize,
    pub framebuffer_1280x800_bytes: usize,
    pub framebuffer_640x480_bytes: usize,
    pub full_render_ms: f64,
    pub partial_cylon_render_ms: f64,
}

impl SimulatorReport {
    pub fn print(&self) {
        println!("=== OpenSolarPi ESP32 (Gemini) — Phase 1 Measured Footprint ===");
        println!("MonitorState struct (SRAM)     : {} B", self.monitor_state_bytes);
        println!("  ├─ LoadHistory24h [288×u16]  : {} B", self.load_history_bytes);
        println!("  ├─ PackReading [10]          : {} B", self.pack_array_bytes);
        println!("  └─ PvString [4]              : {} B", self.string_array_bytes);
        println!("PersistentSettings NVS blob    : {} B", self.settings_blob_bytes);
        println!(
            "Framebuffer 1280×800 RGB565    : {} B ({:.2} MB, PSRAM)",
            self.framebuffer_1280x800_bytes,
            self.framebuffer_1280x800_bytes as f64 / (1024.0 * 1024.0)
        );
        println!(
            "Framebuffer  640×480 RGB565    : {} B ({:.2} MB)",
            self.framebuffer_640x480_bytes,
            self.framebuffer_640x480_bytes as f64 / (1024.0 * 1024.0)
        );
        println!("Software full-frame render     : {:.2} ms (host CPU)", self.full_render_ms);
        println!(
            "Software partial Cylon redraw  : {:.2} ms (host CPU)",
            self.partial_cylon_render_ms
        );
    }
}

/// Render all 6 screens (1280×800 dark, light, static-keypad, stale-mode, menu-open + 640×480
/// essentials-only) via Slint's RGB565 `MinimalSoftwareWindow` and optionally save PNGs.
pub fn run_headless_verification(out_dir: Option<&Path>) -> Result<SimulatorReport, String> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    let _ = slint::platform::set_platform(Box::new(SoftwarePlatform {
        window: window.clone(),
        start: Instant::now(),
    }));

    let ui = AppWindow::new().map_err(|e| format!("Failed creating AppWindow: {e}"))?;
    let mut settings = PersistentSettings::default();
    let draft = IpDraftEditor::from_settings(&settings);
    let sample_now_ms = 10_000;
    let state = MonitorState::preview_sample(sample_now_ms);

    sync_settings_to_ui(&ui, &settings, &draft, state.network.active_ip, None);
    sync_telemetry_to_ui(&ui, &state, sample_now_ms);

    if let Some(dir) = out_dir {
        std::fs::create_dir_all(dir).map_err(|e| format!("mkdir failed: {e}"))?;
    }

    // 1. Render at 1280×800 landscape (PSRAM RGB565 framebuffer: 2,048,000 bytes)
    const W: usize = 1280;
    const H: usize = 800;
    window.set_size(PhysicalSize::new(W as u32, H as u32));
    ui.set_compact_mode(false);
    ui.global::<Theme>().set_compact(false);
    let mut fb = vec![Rgb565Pixel(0); W * H];

    let render_save = |fb: &mut [Rgb565Pixel], w: usize, h: usize, name: &str| -> Result<f64, String> {
        let t0 = Instant::now();
        window.draw_if_needed(|renderer| {
            renderer.render(fb, w);
        });
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(dir) = out_dir {
            let path = dir.join(name);
            write_rgb565_png(&path, fb, w as u32, h as u32)
                .map_err(|e| format!("PNG write {}: {e}", path.display()))?;
        }
        Ok(ms)
    };

    // Screen 0: Power Flow (Dark, 1280×800)
    ui.set_active_screen(0);
    ui.set_menu_open(false);
    ui.set_cylon_pos(0.28);
    let full_render_ms = render_save(&mut fb, W, H, "01_power_flow_1280x800_dark.png")?;

    // Measure partial redraw when only the 10px Cylon slider moves
    ui.set_cylon_pos(0.55);
    let t_part = Instant::now();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut fb, W);
    });
    let partial_cylon_render_ms = t_part.elapsed().as_secs_f64() * 1000.0;

    // Power Flow with Hamburger Menu open
    ui.set_menu_open(true);
    render_save(&mut fb, W, H, "01b_power_flow_menu_1280x800.png")?;
    ui.set_menu_open(false);

    // Power Flow (Light theme, 1280×800)
    settings.light_theme = true;
    sync_settings_to_ui(&ui, &settings, &draft, state.network.active_ip, None);
    render_save(&mut fb, W, H, "01c_power_flow_1280x800_light.png")?;
    settings.light_theme = false;
    sync_settings_to_ui(&ui, &settings, &draft, state.network.active_ip, None);

    // Power Flow (Stale data watchdog demonstration — must show "—", never frozen live numbers)
    sync_telemetry_to_ui(&ui, &state, sample_now_ms + 20_000);
    render_save(&mut fb, W, H, "01d_power_flow_stale_1280x800.png")?;
    sync_telemetry_to_ui(&ui, &state, sample_now_ms);

    // Screen 1: Battery Detail (10 packs in 5×2)
    ui.set_active_screen(1);
    render_save(&mut fb, W, H, "02_battery_1280x800.png")?;

    // Screen 2: Solar Detail (4 strings in 2×2)
    ui.set_active_screen(2);
    render_save(&mut fb, W, H, "03_solar_1280x800.png")?;

    // Screen 3: Generator Detail (sliders + locked controls)
    ui.set_active_screen(3);
    render_save(&mut fb, W, H, "04_generator_1280x800.png")?;

    // Screen 4: Home Load Detail (24h graph, 24h clock axis, no red peak dot)
    ui.set_active_screen(4);
    render_save(&mut fb, W, H, "05_home_load_1280x800.png")?;

    // Screen 5: Settings (DHCP ON)
    ui.set_active_screen(5);
    settings.dhcp_enabled = true;
    sync_settings_to_ui(&ui, &settings, &draft, state.network.active_ip, None);
    render_save(&mut fb, W, H, "06a_settings_dhcp_1280x800.png")?;

    // Screen 5: Settings (DHCP OFF — static IP fields + inline numeric keypad)
    settings.dhcp_enabled = false;
    sync_settings_to_ui(&ui, &settings, &draft, state.network.active_ip, None);
    render_save(&mut fb, W, H, "06b_settings_static_keypad_1280x800.png")?;

    // 2. Render 640×480 Essentials-Only Fallback (PLAN.md §1, §6)
    const CW: usize = 640;
    const CH: usize = 480;
    window.set_size(PhysicalSize::new(CW as u32, CH as u32));
    ui.set_compact_mode(true);
    ui.global::<Theme>().set_compact(true);
    let mut fb_compact = vec![Rgb565Pixel(0); CW * CH];

    ui.set_active_screen(0);
    render_save(&mut fb_compact, CW, CH, "07_power_flow_640x480_compact.png")?;

    ui.set_active_screen(3);
    render_save(&mut fb_compact, CW, CH, "08_generator_640x480_compact.png")?;

    ui.set_active_screen(1);
    render_save(&mut fb_compact, CW, CH, "09_battery_640x480_compact.png")?;

    ui.set_active_screen(5);
    render_save(&mut fb_compact, CW, CH, "10_settings_static_640x480_compact.png")?;

    Ok(SimulatorReport {
        monitor_state_bytes: size_of::<MonitorState>(),
        load_history_bytes: size_of::<LoadHistory24h>(),
        pack_array_bytes: size_of::<[PackReading; 10]>(),
        string_array_bytes: size_of::<[PvString; 4]>(),
        settings_blob_bytes: crate::settings::SETTINGS_BLOB_LEN,
        framebuffer_1280x800_bytes: W * H * size_of::<Rgb565Pixel>(),
        framebuffer_640x480_bytes: CW * CH * size_of::<Rgb565Pixel>(),
        full_render_ms,
        partial_cylon_render_ms,
    })
}

/// Interactive desktop window simulator (compiled only when `--features desktop-window` is enabled).
#[cfg(feature = "desktop-window")]
pub fn run_interactive_window(compact: bool, settings_path: &Path) -> Result<(), String> {
    use crate::ui_bridge::{wire_callbacks, UiController};
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    let ui = AppWindow::new().map_err(|e| format!("Failed creating AppWindow: {e}"))?;
    let (w, h) = if compact { (640u32, 480u32) } else { (1280u32, 800u32) };
    ui.window().set_size(PhysicalSize::new(w, h));
    ui.set_compact_mode(compact);
    ui.global::<Theme>().set_compact(compact);

    let settings = PersistentSettings::load_from_file(settings_path);
    let save_path = settings_path.to_path_buf();
    let state = Arc::new(Mutex::new(MonitorState::preview_sample(0)));
    let controller = Rc::new(RefCell::new(UiController::new(settings, move |s| {
        let _ = s.save_to_file(&save_path);
    })));

    {
        let c = controller.borrow();
        let st = state.lock().unwrap();
        sync_settings_to_ui(&ui, &c.settings, &c.ip_draft, st.network.active_ip, None);
        sync_telemetry_to_ui(&ui, &st, 0);
    }
    wire_callbacks(&ui, Arc::clone(&state), Rc::clone(&controller));

    // Smooth Cylon oscillation timer (50 ms = 20 Hz, partial redraw only on the 10px bar)
    let cylon_timer = slint::Timer::default();
    let ui_weak = ui.as_weak();
    let start = Instant::now();
    cylon_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(50),
        move || {
            if let Some(ui) = ui_weak.upgrade() {
                if ui.get_active_screen() == 0 {
                    let phase = (start.elapsed().as_secs_f32() * 0.625) % 2.0;
                    let pos = if phase <= 1.0 { phase } else { 2.0 - phase };
                    ui.set_cylon_pos(pos);
                }
            }
        },
    );

    // Gentle 3-second sample telemetry refresh (matches preview feel)
    let sample_timer = slint::Timer::default();
    let ui_weak2 = ui.as_weak();
    let st2 = Arc::clone(&state);
    let start2 = Instant::now();
    let mut tick: u32 = 0;
    sample_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(3),
        move || {
            tick = tick.wrapping_add(1);
            let now_ms = start2.elapsed().as_millis() as u64;
            let mut s = st2.lock().unwrap();
            s.inverter_ts_ms = Some(now_ms);
            s.packs_ts_ms = Some(now_ms);
            // Deterministic lightweight oscillation (no rand crate needed in firmware!)
            let wave = ((tick % 8) as i16) - 4;
            s.cpu_pct = (24i16 + wave * 2).clamp(8, 62) as u8;
            s.inverter.load_w = (3240i32 + (wave as i32) * 45).max(800) as u16;
            s.inverter.ac_out_dv = (1204i16 + wave / 2) as u16;
            for (i, st) in s.inverter.strings.iter_mut().enumerate() {
                let base_w: [u16; 4] = [1720, 1680, 1550, 1470];
                let base_v: [u16; 4] = [342, 338, 345, 336];
                st.power_w = (base_w[i] as i32 + (wave as i32) * 12).max(0) as u16;
                st.voltage_v = (base_v[i] as i32 + (wave as i32)).max(200) as u16;
            }
            if let Some(ui) = ui_weak2.upgrade() {
                sync_telemetry_to_ui(&ui, &s, now_ms);
            }
        },
    );

    ui.run().map_err(|e| format!("Slint event loop error: {e}"))
}

// ---------- Zero-dependency minimal PNG writer (stored zlib blocks + CRC32 + Adler32) ----------

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn write_png_chunk<W: Write>(w: &mut W, kind: &[u8; 4], data: &[u8]) -> std::io::Result<()> {
    w.write_all(&(data.len() as u32).to_be_bytes())?;
    w.write_all(kind)?;
    w.write_all(data)?;
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(kind);
    crc_buf.extend_from_slice(data);
    w.write_all(&crc32(&crc_buf).to_be_bytes())
}

fn write_rgb565_png(
    path: &Path,
    fb: &[Rgb565Pixel],
    width: u32,
    height: u32,
) -> std::io::Result<()> {
    let file = File::create(path)?;
    let mut out = BufWriter::new(file);
    out.write_all(&[137, 80, 78, 71, 13, 10, 26, 10])?;

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // 8-bit depth
    ihdr[9] = 2; // RGB color
    write_png_chunk(&mut out, b"IHDR", &ihdr)?;

    // Build unfiltered scanlines: [0, R, G, B, ...]
    let stride = 1 + (width as usize) * 3;
    let mut raw = Vec::with_capacity(stride * (height as usize));
    for y in 0..(height as usize) {
        raw.push(0u8);
        let row = &fb[y * (width as usize)..(y + 1) * (width as usize)];
        for &px in row {
            let v = px.0;
            let r5 = ((v >> 11) & 0x1F) as u8;
            let g6 = ((v >> 5) & 0x3F) as u8;
            let b5 = (v & 0x1F) as u8;
            raw.push((r5 << 3) | (r5 >> 2));
            raw.push((g6 << 2) | (g6 >> 4));
            raw.push((b5 << 3) | (b5 >> 2));
        }
    }

    // Wrap raw scanlines in valid stored-block zlib stream (RFC 1950 + RFC 1951)
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut adler_a: u32 = 1;
    let mut adler_b: u32 = 0;
    for &byte in &raw {
        adler_a = (adler_a + byte as u32) % 65521;
        adler_b = (adler_b + adler_a) % 65521;
    }

    let chunks = raw.chunks(65535);
    let total_chunks = chunks.len();
    for (idx, chunk) in chunks.enumerate() {
        let is_final = if idx + 1 == total_chunks { 1u8 } else { 0u8 };
        let len = chunk.len() as u16;
        zlib.push(is_final);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let adler = (adler_b << 16) | adler_a;
    zlib.extend_from_slice(&adler.to_be_bytes());

    write_png_chunk(&mut out, b"IDAT", &zlib)?;
    write_png_chunk(&mut out, b"IEND", &[])?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_rgb565_renders_all_six_screens_at_1280x800_and_640x480() {
        let rep = run_headless_verification(None).expect("headless render failed");
        assert_eq!(rep.framebuffer_1280x800_bytes, 1280 * 800 * 2);
        assert_eq!(rep.framebuffer_640x480_bytes, 640 * 480 * 2);
        assert!(rep.monitor_state_bytes <= 1024);
        assert_eq!(rep.settings_blob_bytes, 26);
    }
}
