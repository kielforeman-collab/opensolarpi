//! Framebuffer for the CrowPanel UI: the shared RGB565 framebuffer
//! from the common crate, instantiated with this variant's font —
//! the pre-rasterized Inter atlas (`AtlasFont` in `font.rs`).
//!
//! The panel is 800x480, so every call site uses
//! `Fb::new_sized(800, 480)` (the common default is the 1280x800 P4
//! panel). All drawing primitives live in common; this file exists
//! only so `crate::fb::Fb` keeps meaning "the CrowPanel framebuffer"
//! everywhere in this crate.

use open_solar_esp32_common::fb::Fb as CommonFb;

use crate::font::AtlasFont;

/// The CrowPanel framebuffer: 800x480 RGB565, Inter atlas text.
pub type Fb = CommonFb<AtlasFont>;
