//! Shared direct-draw UI pieces for the ESP32 panels.
//!
//! Extracted in Phase 2.3 (audit §3.2.4): the Crow UI runs in two
//! crates — `esp32-s3/crowpanel` (800x480 + 480x320) and the Crow mode
//! of `esp32-p4/agc` (1280x800 + 800x480) — and the pieces that are
//! genuinely identical live here, one copy:
//!
//! - [`theme`]: the Light/Dark/E-ink palettes (was byte-identical
//!   `theme.rs` / `crow_theme.rs` in both crates; those files are now
//!   re-export shims so no call site changed).
//! - [`geometry`]: panel/touch coordinate geometry, including the
//!   GT911 scaling the AGC variant used to hardcode at 1280x800 even
//!   for its 800x480 panel build (audit §2.7).
//!
//! What stays out, on purpose: the screens themselves. The two Crow
//! UIs have diverged by panel size (hi-res native layout + scaled
//! backport on the P4, essentials layout on the small S3), the atlas
//! font is baked per crate by its own build.rs, and the Slint variant
//! is a different UI entirely. Forcing those into one crate would be
//! a rewrite, not an extraction — see PLAN.md.

pub mod geometry;
pub mod theme;
