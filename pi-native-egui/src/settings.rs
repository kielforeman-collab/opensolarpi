//! Settings draft engine for the native app.
//!
//! Mirrors `web/src/lib/components/Settings.svelte`: the same 14 sections,
//! the same field names/ranges, the same save endpoints
//! (PUT /api/v1/config for AppConfig sections, PUT /api/v1/offgrid/config
//! for Off-Grid sections, PUT /api/v1/plugins/config for Plugins), and
//! the same validation (device-id slug rule, required name/endpoint,
//! numeric ranges). The UI is a generic field editor driven by these
//! definitions instead of 14 hand-built forms.

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod fields;
mod validate;

pub use fields::*;
pub use validate::*;
