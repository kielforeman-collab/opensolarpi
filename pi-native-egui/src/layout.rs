//! LCARdS Studio layout JSON (v2) loader for OpenSolarPi.
//!
//! The contract is the Studio's `layout-schema.md` (Phase 8) and its zod
//! source of truth `src/utils/layoutSchema.ts`: a document is
//! `{ version?: 1|2, target?: "opensolarpi", config, widgets[] }`.
//! Unknown keys are stripped on parse (serde ignores them, like zod),
//! but anything the schema *does* know is validated strictly: a bad
//! version, unknown widget type / colour token / enum value, out-of
//! range number, duplicate widget id, or dangling flow-line / group /
//! edge reference is rejected with named issues — never silently
//! accepted. `parse_layout` returns every issue it found, so a broken
//! file can be fixed in one pass.
//!
//! Live-data bindings (Phase 6) resolve against the daemon's
//! `/api/v1/metrics` snapshot (`SiteSnapshot`): dot-paths with `[n]`
//! indexes, e.g. `totals.pv_power_w`, `inverters[0].mppts[2].power_w`,
//! `battery_bank.soc_pct`, `system.cpu_temp_c`. A binding that cannot
//! resolve — or a snapshot older than 5 s — renders as `—`, never a
//! frozen number (schema §5.1). CPU usage binds as
//! `system.cpu_usage_pct` (Phase 3: /proc/stat delta, `None` on the
//! first sample, so a fresh daemon shows `—` until the second poll).
//!
//! Control wiring (Phase 4 #25, see `layout_controls`): a toggle /
//! slider may carry `configPath` (`offgrid.*` | `app.*` |
//! `plugins.*` → the matching config endpoint, fetch-modify-save)
//! and a button may carry `action` (`ags:start` | `ags:stop` |
//! `ags:exercise` | `save` | `ota:rollback`). Both are validated
//! strictly — an unknown path or action is a parse issue, never a
//! button that looks live and writes nowhere.
//!
//! Theme palettes are the Studio's exact token hexes
//! (`src/data/themes.ts`, extracted from the LCARS-26 SDK CSS), so a
//! layout renders in the Studio's colours, not the egui app's own
//! palette mapping.

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod binding_theme;
mod model;
mod screens;
mod types;
mod validate;

pub use binding_theme::*;
pub use model::*;
pub use screens::*;
pub use types::*;
pub use validate::*;

#[cfg(test)]
mod tests;
