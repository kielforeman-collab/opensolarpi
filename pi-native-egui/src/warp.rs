//! LCARS power-flow main screen, in the Picard theme (LCARS-26 SDK
//! `picard.css`): facing-sweeps header, left column of flatside
//! buttons, black content panels — and the warp-core display photo
//! (USS SEKVAL) for the shape language.
//!
//! Layout — the LCARdS Picard Split Screen (live demo), in the
//! 1024x600 design space, scaled to the window: four stat pills, then
//! a status table beside a gauge bank; then the power-flow schematic
//! in the display sweep — solar array left, RX-12K inverter centre,
//! battery bank lower right, generator lower left as an input,
//! subsystems on the left. Power flows left to right: solar and the
//! generator feed the inverter, the inverter feeds the battery and
//! the home load. Stand-alone system: the generator replaces
//! every grid element — no grid anywhere.
//!
//! Labels use the manufacturers' own terms (RUiXU RX series User Manual
//! and RX-LFP48100 Operation and Maintenance Manual), not invented ones:
//! battery pack / battery module, battery system / cluster, BMS, SOC,
//! SOH, Positive / Negative terminal, RUN, ALM, PV string input, MPPT,
//! battery port, AC output, backup mode, GEN input, load monitor. The
//! LCARS look is the theme; the hardware words are real.
//!
//! The geometry is drawn with egui paths (arcs sampled explicitly):
//! the panels' corners are true LCARS elbows — a vertical strip
//! sweeping 90 deg into a horizontal bar, one path with a convex outer
//! arc and a concave inner arc — and the buttons are bar-end pills
//! (rectangle + semicircle) or capped slabs (round left, flat right).
//! Colours alone are not the theme here; the shapes are the theme.
//! (lcarsde is GPL-2.0, so none of its code is copied — only the
//! geometry and constants, re-derived here in Rust/egui.)
//!
//! Theme layer (LCARdS alignment, 2026-12-04): every colour, font and
//! gap comes from `crate::lcars` — no literals here. The shell (top bar
//! elbow + arm, left nav slabs, bottom bar) is drawn by the `draw_shell_*`
//! helpers so the sub-views in `main.rs` share exactly the same frame.

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod core;
mod rows;
mod shapes;
mod shell;

pub use core::*;
pub(crate) use rows::*;
pub use shapes::*;
pub use shell::*;
