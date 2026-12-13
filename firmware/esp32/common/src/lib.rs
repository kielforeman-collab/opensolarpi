//! Shared code for the OpenSolarPi ESP32 light-monitor variants.
//!
//! One crate, one copy of each piece of genuinely shared logic — a fix
//! here lands in every variant (P4 slint/agc, S3 crowpanel). What stays
//! out, on purpose:
//!
//! - Panel timings, touch/UART pins, display drivers that differ by
//!   hardware (the RGB driver lives in `esp32-s3/crowpanel`, the DSI
//!   driver here is P4-only and takes its panel size as a parameter).
//! - The UIs themselves: slint's Slint screens, agc's wireframe screens
//!   and crowpanel's clean-room screens are different products.
//! - Fonts: the 5x7 bitmap font lives here (`font::BitmapFont`); the
//!   pre-rasterized Inter atlas stays in crowpanel with its build.rs
//!   and assets, implementing the same `font::Font` trait.
//! - Inverters: one module per brand (`inverters::ruixu`,
//!   `inverters::victron`, ...) — display strings, slave ids, quirks.
//!   The Modbus transport stays in `modbus`.
//! - Batteries: one module per brand (`batteries::ruixu`,
//!   `batteries::sigenergy`, ...) — models, capacities, quirks. Only
//!   open brands get a module.
//! - Register tables, profiles, support levels and charge tables are
//!   GENERATED from `edge/profiles/*.yaml` by the
//!   `open-solar-esp32-profiles` crate and re-exported through the
//!   brand modules — pub const tables in flash, honest support
//!   levels, no invented register addresses. Edit the YAML.
//! - Scanner (`scanner`): read-only probing of both buses — the
//!   inverter bus and the pack bus via the Pack 1 BMS master.
//! - Gateway (`gateway`): the layer between the two buses and the UI
//!   — routes and schedules polls, one device at a time, and presents
//!   a single read-only view. No write path anywhere.
//! - Brand selection (`selection`): the installed inverter/battery
//!   registry keys the settings picker cycles through, persisted by
//!   the variants in NVS; default ruixu/ruixu (the reference install).
//! - OTA client (`ota`): panel-side firmware update from the Pi daemon —
//!   signed manifest (RSA-3072, never ECDSA per AR2026-006), explicit
//!   CHECK/INSTALL taps only, streaming download into the inactive slot
//!   with SHA-256 verification and bootloader rollback. See OTA.md.
//! - MQTT client (`mqtt`): client only, broker is Mosquitto on the Pi.
//!   Publishes fresh telemetry under `{prefix}/panel/{id}/…`, retained
//!   status with LWT, subscribes only to the daemon's `{prefix}/status`.
//!   No control path — nothing here can start the generator.
//! - Networking (`eth`, `wifi`, `netsettings`): the P4 variants are
//!   Ethernet-only (internal EMAC + RMII, `eth`, RISC-V only); the S3
//!   CrowPanel is Wi-Fi station only (`wifi`, Xtensa only — no AP
//!   mode ever). `netsettings` is the shared NVS persistence for
//!   Ethernet/Wi-Fi/MQTT/OTA-host settings (namespace `osp32`), so
//!   every variant reads and writes the same keys.
//!
//! ESP-only modules (`dsi`, `eth`, `touch`, the UART half of
//! `modbus`, the transport halves of `wifi`/`netsettings`) are
//! `cfg(target_os = "espidf")`-gated so the host test builds — which
//! render every screen and run the unit tests — never see ESP-IDF.
//! The batteries, scanner and gateway modules are pure logic over the
//! `ScanTransport` trait, so they are host-tested too.

pub mod batteries;
pub mod cpu;
pub mod demo;
// DSI exists only on the P4 (RISC-V); the S3 has no DSI peripheral and its IDF bindings omit every DSI symbol.
#[cfg(all(target_os = "espidf", target_arch = "riscv32"))]
pub mod dsi;
// Ethernet exists only on the P4 (RISC-V internal EMAC); the S3 has
// no EMAC and is Wi-Fi-only.
#[cfg(all(target_os = "espidf", target_arch = "riscv32"))]
pub mod eth;
pub mod fb;
pub mod font;
pub mod gateway;
pub mod inverters;
pub mod modbus;
pub mod mqtt;
pub mod netsettings;
pub mod ota;
pub mod scanner;
pub mod selection;
#[cfg(target_os = "espidf")]
pub mod touch;
// Wi-Fi station (pure half host-tested; the transport thread inside
// is cfg(all(espidf, xtensa)) — the S3 has the radio, the P4 does not).
pub mod wifi;
