//! CPU load meter (FreeRTOS run-time stats) + die temperature.
//!
//! The load meter samples `uxTaskGetSystemState` (FreeRTOS run-time
//! stats). The temperature sensor is the ESP32's internal sensor, read
//! through the IDF `temperature_sensor_*` driver. On the host build both
//! return fixed sample values so the renderer can be exercised without
//! hardware.

/// FreeRTOS run-time-stats CPU meter.
///
/// The fields hold the previous FreeRTOS sample; the host build returns
/// a fixed value and never reads them, so they are dead code there by
/// design (the ESP `sample()` below is the only reader).
#[allow(dead_code)]
pub struct CpuMeter {
    prev_total: u32,
    prev_idle: u32,
    last_pct: u8,
    first: bool,
}

impl Default for CpuMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuMeter {
    pub fn new() -> Self {
        Self {
            prev_total: 0,
            prev_idle: 0,
            last_pct: 0,
            first: true,
        }
    }

    /// Sample once. Returns the CPU load percent (0..=100).
    #[cfg(target_os = "espidf")]
    pub fn sample(&mut self) -> u8 {
        use std::ffi::CStr;
        let mut tasks: [esp_idf_svc::sys::TaskStatus_t; 32] = unsafe { core::mem::zeroed() };
        let mut total: u32 = 0;
        let n = unsafe {
            esp_idf_svc::sys::uxTaskGetSystemState(
                tasks.as_mut_ptr(),
                tasks.len() as u32,
                &mut total,
            )
        };
        if n == 0 {
            return self.last_pct;
        }
        let mut idle: u32 = 0;
        for t in tasks.iter().take(n as usize) {
            let name = unsafe { CStr::from_ptr(t.pcTaskName) };
            if name.to_bytes().starts_with(b"IDLE") {
                idle = idle.wrapping_add(t.ulRunTimeCounter);
            }
        }
        if self.first {
            self.first = false;
            self.prev_total = total;
            self.prev_idle = idle;
            return 0;
        }
        let total_d = total.wrapping_sub(self.prev_total);
        let idle_d = idle.wrapping_sub(self.prev_idle);
        self.prev_total = total;
        self.prev_idle = idle;
        if total_d == 0 {
            return self.last_pct;
        }
        let busy = total_d.saturating_sub(idle_d);
        let pct = (busy as u64 * 100 / total_d as u64).min(100) as u8;
        self.last_pct = pct;
        pct
    }

    #[cfg(not(target_os = "espidf"))]
    pub fn sample(&mut self) -> u8 {
        24
    }
}

/// ESP32 internal temperature sensor (°C).
///
/// Uses the IDF `temperature_sensor_*` driver (the old `temp_sensor_*`
/// API is deprecated and its symbols are not in the esp-idf-svc 0.54
/// bindings). On the host build this returns a fixed sample value so
/// the renderer can be exercised without hardware.
#[allow(dead_code)] // `last` is only read by the ESP `sample()` below.
pub struct CpuTemp {
    #[cfg(target_os = "espidf")]
    handle: Option<esp_idf_svc::sys::temperature_sensor_handle_t>,
    last: f32,
}

impl Default for CpuTemp {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuTemp {
    #[cfg(target_os = "espidf")]
    pub fn new() -> Self {
        // Install with a -10..80 °C range (covers the operating range with
        // margin) and the default clock source, then enable.
        // A failure here is not fatal — the readout just stays unset.
        let mut handle: esp_idf_svc::sys::temperature_sensor_handle_t = std::ptr::null_mut();
        let mut ready = false;
        unsafe {
            let cfg = esp_idf_svc::sys::temperature_sensor_config_t {
                range_min: -10,
                range_max: 80,
                clk_src: esp_idf_svc::sys::soc_periph_temperature_sensor_clk_src_t_TEMPERATURE_SENSOR_CLK_SRC_DEFAULT,
                flags: Default::default(),
            };
            if esp_idf_svc::sys::temperature_sensor_install(&cfg, &mut handle)
                == esp_idf_svc::sys::ESP_OK
                && esp_idf_svc::sys::temperature_sensor_enable(handle) == esp_idf_svc::sys::ESP_OK
            {
                ready = true;
            }
        }
        if !ready {
            log::warn!("cpu_temp: internal temp sensor unavailable");
        }
        Self {
            handle: if ready { Some(handle) } else { None },
            last: 0.0,
        }
    }

    #[cfg(not(target_os = "espidf"))]
    pub fn new() -> Self {
        Self { last: 42.0 }
    }

    /// Read once. Returns `None` until the first good reading.
    #[cfg(target_os = "espidf")]
    pub fn sample(&mut self) -> Option<f32> {
        let handle = self.handle?;
        let mut c: f32 = 0.0;
        let r = unsafe { esp_idf_svc::sys::temperature_sensor_get_celsius(handle, &mut c) };
        if r == esp_idf_svc::sys::ESP_OK {
            self.last = c;
            Some(c)
        } else {
            None
        }
    }

    #[cfg(not(target_os = "espidf"))]
    pub fn sample(&mut self) -> Option<f32> {
        Some(self.last)
    }
}
