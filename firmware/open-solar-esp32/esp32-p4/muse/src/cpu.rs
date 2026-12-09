//! Title-bar CPU meter: FreeRTOS run-time stats (PLAN.md §6).
//!
//! Enabled by `CONFIG_FREERTOS_GENERATE_RUN_TIME_STATS=y` in
//! `sdkconfig.defaults`. Samples `uxTaskGetSystemState` and reports
//! 100% minus the idle tasks' share of the run-time counter delta.
//! The P4 is dual-core, so there are two idle tasks (IDLE0/IDLE1).

use std::ffi::CStr;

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

    /// Sample once. Returns the CPU load percent (0..=100). Cheap enough
    /// to call every second from the housekeeping task.
    pub fn sample(&mut self) -> u8 {
        // 32 task slots is plenty for this firmware (UI, 2x Modbus,
        // network, housekeeping, IDF system tasks).
        let mut tasks: [esp_idf_svc::sys::TaskStatus_t; 32] =
            unsafe { core::mem::zeroed() };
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
}
