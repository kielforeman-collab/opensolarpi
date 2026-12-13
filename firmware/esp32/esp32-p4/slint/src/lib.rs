//! OpenSolarPi ESP32 light monitor — library half: the shared Slint UI.
//!
//! The firmware is split lib+bin so the headless simulator uses the
//! exact same UI glue (`ui_glue`) as the firmware, instead of a second
//! copy that drifts: `push_state` / `tick_ui` / `wire_callbacks` and
//! the generated `MainWindow` / `Model` types live here, and both the
//! firmware bin (`src/main.rs`, ESP target) and the simulator
//! (`simulator/`, host target) depend on this lib.
//!
//! The lib needs no ESP-IDF: its only dependencies are Slint (MCU
//! feature set — no `std`) and the system model, so it builds on host
//! for the simulator and on ESP for the firmware. The ESP-only crates
//! (esp-idf-svc/hal, embassy-time) are gated to
//! `cfg(target_os = "espidf")` in Cargo.toml for exactly this reason.

slint::include_modules!();

pub mod actions;
pub mod ui_glue;
