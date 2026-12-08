//! OpenSolarPi ESP32-P4 Touchscreen Monitor (Gemini implementation).
//!
//! Shared library root exporting the compact data model, generator safety gate, NVS/binary
//! settings store, read-only Modbus RTU codec, TNG chirp synthesizer, RSA-3072 OTA policy,
//! Slint UI bridge, and desktop/ESP-IDF runtimes.

slint::include_modules!();

pub mod audio;
pub mod modbus;
pub mod model;
pub mod ota;
pub mod safety;
pub mod settings;
pub mod ui_bridge;

#[cfg(not(target_os = "espidf"))]
pub mod simulator;

#[cfg(target_os = "espidf")]
pub mod espidf_app;
