//! Theme palettes — moved to `open-solar-esp32-common-ui` in Phase
//! 2.3 (this file and AGC's `crow_theme.rs` were byte-identical).
//! Kept as a re-export shim so every `crate::theme::…` call site in
//! this crate is unchanged.

pub use open_solar_esp32_common_ui::theme::*;
