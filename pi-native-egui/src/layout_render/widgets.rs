//! Split out of `layout_render.rs` — moved verbatim.

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod bars;
mod buttons;
mod readouts;
mod toggles;

pub(crate) use bars::*;
pub(crate) use buttons::*;
pub(crate) use readouts::*;
pub(crate) use toggles::*;
