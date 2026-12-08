//! Slint platform for the ESP32-P4 (from the Slint MCU docs, v1.19.1).
//! A `MinimalSoftwareWindow` with a single full-frame RGB565 buffer in
//! PSRAM (`RepaintBufferType::NewBuffer` — one 2 MB framebuffer; the
//! swapped-buffers variant would need a second one). The application drives
//! the loop itself from `main.rs`; `run_event_loop` is never called.

use std::rc::Rc;
use std::time::Instant;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};

pub struct EspPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl EspPlatform {
    pub fn new(width: u32, height: u32) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        window.set_size(slint::PhysicalSize::new(width, height));
        Self {
            window,
            start: Instant::now(),
        }
    }

    pub fn window(&self) -> Rc<MinimalSoftwareWindow> {
        self.window.clone()
    }
}

impl Platform for EspPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> core::time::Duration {
        self.start.elapsed()
    }

    fn run_event_loop(&self) -> Result<(), slint::PlatformError> {
        // The application drives the loop itself (main.rs). This is only
        // here to satisfy the trait; it must never be called.
        loop {
            std::thread::sleep(core::time::Duration::from_secs(3600));
        }
    }
}
