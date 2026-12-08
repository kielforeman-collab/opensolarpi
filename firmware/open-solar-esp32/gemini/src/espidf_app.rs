//! ESP32-P4 ESP-IDF v5.5.x Firmware Runtime (compiled only for `target_os = "espidf"`).
//!
//! Implements the PLAN.md §4 FreeRTOS task architecture:
//!   1. UI task — Slint `MinimalSoftwareWindow` + PSRAM RGB565 framebuffer (1280×800×2 = 2 MB)
//!      with partial redraw flush to `esp_lcd` MIPI-DSI 2-lane panel.
//!   2. Modbus poll task #1 — isolated RS485 #1 (RUiXU RX-12K, 1 s interval, read-only).
//!   3. Modbus poll task #2 — isolated RS485 #2 (10-pack RX-LFP48100 bus, 1 s interval, read-only).
//!   4. Network task — 100 Mbps RMII PoE Ethernet (DHCP default, static IP from NVS; NO Wi-Fi/BT).
//!   5. Input task — I2C capacitive touch -> Slint pointer events.
//!   6. Housekeeping — FreeRTOS run-time CPU %, clock, staleness watchdog.
//!
//! Hardware verification TODOs (PLAN.md §2, §10 Q1–Q7):
//!   - Pin numbers are intentionally `Option<i32> = None` until the exact Waveshare board SKU
//!     (Q1), MIPI-DSI panel/touch controller (Q2), chip revision (Q3), isolated RS485 wiring
//!     (Q6), and speaker presence (Q7) are confirmed on physical hardware.

#![cfg(target_os = "espidf")]

use crate::modbus::RegisterMap;
use crate::model::MonitorState;
use crate::settings::{PersistentSettings, SETTINGS_BLOB_LEN};
use crate::ui_bridge::{sync_settings_to_ui, sync_telemetry_to_ui, wire_callbacks, UiController};
use crate::AppWindow;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::{ComponentHandle, PhysicalSize};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NVS_NAMESPACE: &str = "opensolar";
const NVS_KEY_SETTINGS: &str = "cfg_v1";

pub const DISPLAY_WIDTH: usize = 1280;
pub const DISPLAY_HEIGHT: usize = 800;

/// Hardware pin configuration — populated ONLY after Q1, Q2, Q6, Q7 hardware verification.
#[derive(Debug, Clone, Copy)]
pub struct BoardPins {
    /// TODO(Q1): Ethernet RMII MDC / MDIO / PHY reset GPIOs for exact Waveshare SKU.
    pub eth_mdc_gpio: Option<i32>,
    pub eth_mdio_gpio: Option<i32>,
    pub eth_phy_rst_gpio: Option<i32>,
    /// TODO(Q2): MIPI-DSI backlight PWM GPIO & I2C touch SDA/SCL/INT/RST GPIOs.
    pub lcd_backlight_gpio: Option<i32>,
    pub touch_i2c_sda_gpio: Option<i32>,
    pub touch_i2c_scl_gpio: Option<i32>,
    /// TODO(Q6): Isolated RS485 #1 (RX-12K) UART TX/RX/DE GPIOs.
    pub rs485_inv_tx_gpio: Option<i32>,
    pub rs485_inv_rx_gpio: Option<i32>,
    pub rs485_inv_de_gpio: Option<i32>,
    /// TODO(Q6): Isolated RS485 #2 (RX-LFP48100 pack bus) UART TX/RX/DE GPIOs.
    pub rs485_pack_tx_gpio: Option<i32>,
    pub rs485_pack_rx_gpio: Option<i32>,
    pub rs485_pack_de_gpio: Option<i32>,
}

impl BoardPins {
    pub const fn unverified() -> Self {
        Self {
            eth_mdc_gpio: None,
            eth_mdio_gpio: None,
            eth_phy_rst_gpio: None,
            lcd_backlight_gpio: None,
            touch_i2c_sda_gpio: None,
            touch_i2c_scl_gpio: None,
            rs485_inv_tx_gpio: None,
            rs485_inv_rx_gpio: None,
            rs485_inv_de_gpio: None,
            rs485_pack_tx_gpio: None,
            rs485_pack_rx_gpio: None,
            rs485_pack_de_gpio: None,
        }
    }
}

struct EspSlintPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl slint::platform::Platform for EspSlintPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

fn load_nvs_settings(nvs: &EspNvs<NvsDefault>) -> PersistentSettings {
    let mut buf = [0u8; SETTINGS_BLOB_LEN];
    match nvs.get_blob(NVS_KEY_SETTINGS, &mut buf) {
        Ok(Some(slice)) => PersistentSettings::from_bytes(slice).unwrap_or_default(),
        _ => PersistentSettings::default(),
    }
}

fn save_nvs_settings(nvs: &mut EspNvs<NvsDefault>, settings: &PersistentSettings) {
    let blob = settings.to_bytes();
    let _ = nvs.set_blob(NVS_KEY_SETTINGS, &blob);
}

/// Main ESP32-P4 firmware entrypoint called from `main()`.
pub fn run_firmware() {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let _pins = BoardPins::unverified();
    let reg_map = RegisterMap::unverified();
    let start = Instant::now();

    // 1. NVS persistence (survives power cycle — PLAN.md §4, §8 Phase 2)
    let nvs_part = EspDefaultNvsPartition::take().expect("NVS partition init failed");
    let nvs = Arc::new(Mutex::new(
        EspNvs::new(nvs_part, NVS_NAMESPACE, true).expect("NVS namespace open failed"),
    ));
    let initial_settings = load_nvs_settings(&nvs.lock().unwrap());

    // 2. Shared telemetry state (starts unpolled/stale unless Phase 2 preview bring-up is active)
    let state = Arc::new(Mutex::new(if reg_map.is_verified() {
        MonitorState::boot_unpolled()
    } else {
        // Phase 2 display bring-up shows sample layout while clearly keeping Modbus lock engaged.
        MonitorState::preview_sample(0)
    }));

    // 3. Spawn background FreeRTOS tasks (Modbus RS485 #1, RS485 #2, Ethernet, Housekeeping)
    spawn_modbus_poll_tasks(Arc::clone(&state), reg_map, start);
    spawn_housekeeping_task(Arc::clone(&state), start);

    // 4. Slint software renderer + PSRAM RGB565 framebuffer (1280×800 × 2 bytes = 2,048,000 B)
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    window.set_size(PhysicalSize::new(DISPLAY_WIDTH as u32, DISPLAY_HEIGHT as u32));
    slint::platform::set_platform(Box::new(EspSlintPlatform {
        window: window.clone(),
        start,
    }))
    .expect("Failed registering Slint ESP platform");

    let ui = AppWindow::new().expect("Failed initializing Slint AppWindow");
    let nvs_save = Arc::clone(&nvs);
    let controller = Rc::new(RefCell::new(UiController::new(
        initial_settings,
        move |cfg| {
            save_nvs_settings(&mut nvs_save.lock().unwrap(), cfg);
        },
    )));
    {
        let c = controller.borrow();
        let st = state.lock().unwrap();
        sync_settings_to_ui(&ui, &c.settings, &c.ip_draft, st.network.active_ip, None);
        sync_telemetry_to_ui(&ui, &st, 0);
    }
    wire_callbacks(&ui, Arc::clone(&state), Rc::clone(&controller));

    // Allocated in 32 MB PSRAM via CONFIG_SPIRAM_USE_MALLOC=y
    let mut framebuffer = vec![Rgb565Pixel(0); DISPLAY_WIDTH * DISPLAY_HEIGHT];

    // 5. Main UI loop (partial redraw, ~20 Hz Cylon / immediate touch response)
    loop {
        slint::platform::update_timers_and_animations();
        let now_ms = start.elapsed().as_millis() as u64;
        {
            let st = state.lock().unwrap();
            sync_telemetry_to_ui(&ui, &st, now_ms);
        }
        if ui.get_active_screen() == 0 {
            let phase = (start.elapsed().as_secs_f32() * 0.625) % 2.0;
            let pos = if phase <= 1.0 { phase } else { 2.0 - phase };
            ui.set_cylon_pos(pos);
        }

        window.draw_if_needed(|renderer| {
            let dirty = renderer.render(&mut framebuffer, DISPLAY_WIDTH);
            // TODO(Q2): Flush `dirty` bounding box from `framebuffer` to `esp_lcd_panel_draw_bitmap`
            // over 2-lane MIPI-DSI (with optional ESP32-P4 PPA acceleration).
            let _ = dirty;
        });

        std::thread::sleep(Duration::from_millis(50));
    }
}

fn spawn_modbus_poll_tasks(state: Arc<Mutex<MonitorState>>, map: RegisterMap, start: Instant) {
    // RS485 #1 (RX-12K) & RS485 #2 (10-pack RX-LFP48100 bus)
    // Stay strictly read-only and do not transmit until Phase 3 populates `RegisterMap` (TODO Q4/Q5/Q6).
    let _ = std::thread::Builder::new()
        .name("modbus-inv".into())
        .stack_size(4096)
        .spawn(move || loop {
            if map.is_verified() {
                // TODO(Q5/Q6): Execute read-only FC03/FC04 polls over isolated UART RS485 #1
                // using `crate::modbus::build_read_request` + `parse_read_response`.
                let _ = start.elapsed();
            } else {
                // Keep modbus_link_live = false so Generator controls stay hard-locked.
                if let Ok(mut s) = state.lock() {
                    s.modbus_link_live = false;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        });
}

fn spawn_housekeeping_task(state: Arc<Mutex<MonitorState>>, start: Instant) {
    let _ = std::thread::Builder::new()
        .name("housekeep".into())
        .stack_size(3072)
        .spawn(move || loop {
            // TODO: Read FreeRTOS `uxTaskGetSystemState` idle-task ratio for real CPU %
            // once CONFIG_FREERTOS_GENERATE_RUN_TIME_STATS is measured on hardware.
            let _ = (&state, start.elapsed());
            std::thread::sleep(Duration::from_secs(2));
        });
}
