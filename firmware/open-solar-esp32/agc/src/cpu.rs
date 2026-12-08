//! CPU load meter (FreeRTOS run-time stats) + die temperature.
//!
//! The load meter is adapted from `muse/src/cpu.rs` (same
//! `uxTaskGetSystemState` approach). The temperature sensor is new: the
//! ESP32-P4 has an internal temperature sensor, read through the IDF
//! `temp_sensor_*` driver. On the host build both return fixed sample
//! values so the renderer can be exercised without hardware.

/// FreeRTOS run-time-stats CPU meter (see muse/src/cpu.rs).
pub struct CpuMeter {
    prev_total: u32,
    prev_idle: u32,
    last_pct: u8,
    first: bool,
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

/// ESP32-P4 internal temperature sensor (°C).
pub struct CpuTemp {
    #[cfg(target_os = "espidf")]
    ready: bool,
    last: f32,
}

impl CpuTemp {
    #[cfg(target_os = "espidf")]
    pub fn new() -> Self {
        // IDF temperature sensor driver: install with defaults, start it.
        // A failure here is not fatal — the readout just stays unset.
        let mut ready = false;
        unsafe {
            let cfg = esp_idf_svc::sys::temp_sensor_config_t {
                dac_offset: esp_idf_svc::sys::temp_sensor_dac_offset_t_TEMP_SENSOR_DAC_OFFSET_MAX,
                clk_div: 6,
            };
            if esp_idf_svc::sys::temp_sensor_install(&cfg) == esp_idf_svc::sys::ESP_OK
                && esp_idf_svc::sys::temp_sensor_start() == esp_idf_svc::sys::ESP_OK
            {
                ready = true;
            }
        }
        if !ready {
            log::warn!("cpu_temp: internal temp sensor unavailable");
        }
        Self { ready, last: 0.0 }
    }

    #[cfg(not(target_os = "espidf"))]
    pub fn new() -> Self {
        Self { last: 42.0 }
    }

    /// Read once. Returns `None` until the first good reading.
    #[cfg(target_os = "espidf")]
    pub fn sample(&mut self) -> Option<f32> {
        if !self.ready {
            return None;
        }
        let mut c: f32 = 0.0;
        let r = unsafe { esp_idf_svc::sys::temp_sensor_read_celsius(&mut c) };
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
