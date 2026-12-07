# Layouts (LCARdS Studio v2)

The six OpenSolarPi screens + 14 settings subpages, as authored in
LCARdS Studio (desktop `~/workspace/lcars-layouts/`, the source of
truth — re-copy from there when the Studio changes them).

These copies are **embedded** in the egui binary at build time
(`layout.rs` `SCREENS` / `SETTING_SUBPAGES`). A `layouts/` folder
next to the running binary overrides them file by file — drop a new
`.lcars.json` there to try a screen without rebuilding. A disk file
that fails validation is an error, never a silent fallback to the
embedded copy.

Contract: `layout-schema.md` in the Studio repo (and the zod source
`src/utils/layoutSchema.ts`). The loader (`src/layout.rs`) validates
strictly and rejects bad documents with named issues.

## Known gaps (not bugs in the loader)

- **Title-bar headline values are static demo numbers.** The bar
  labels bake in e.g. "10.40 kW PV · 3.2 kW HOME · 75% BATTERY · GEN
  STANDBY" with no binding, so the renderer draws them as authored.
  The Studio needs to bind the title bar (or drop the numbers) for
  the live values to show there.
- **CPU usage** binds as `system.cpu_usage_pct` (Phase 3: /proc/stat
  delta; `None` on the first sample, so a fresh daemon shows `—`
  until the second poll). The settings "CPU Temp / Load" row is static
  demo text.
- **Layout controls do not write (yet).** Buttons, toggles and
  sliders in the layouts carry no config-path binding (the settings
  layouts say DESIGN ONLY / STATIC), so they render at their
  authored values. Nav button-groups navigate; settings section
  lists open their subpage. Wiring controls to real API calls is a
  separate, safety-gated milestone.
- **Edge Admin sign-in** (and the working settings/controls
  editors) still live in the hand-coded views, which are now the
  fallback when a layout fails to load. How to reach them from a
  layout screen is an open decision for Kiel.
