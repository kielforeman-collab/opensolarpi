//! Split out of `layout_render.rs` — moved verbatim.

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod draw;
mod helpers;
mod node;

pub(crate) use draw::*;
pub(crate) use helpers::*;
pub(crate) use node::*;
