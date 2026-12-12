# Layouts (LCARdS Studio v2)

The six OpenSolarPi screens + 14 settings subpages, as authored in
LCARdS Studio (desktop `~/workspace/lcars-layouts/`, the source of
truth — re-copy from there when the Studio changes them).

The chrome shared by every screen (grid config, title bar, elbows,
nav, settings sections, SAVE, STATUS strip, footer bar) is generated
from `layouts/shared-chrome.json` at the repo root — edit that, run
`node layouts/generate-chrome.mjs`, never hand-edit a stamped chrome
widget here. The egui and web suites fail on stale copies.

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
- **Layout controls write (Phase 4 #25).** Toggles/sliders carry
  `configPath` (`offgrid.*` → PUT /api/v1/offgrid/config, `app.*` →
  PUT /api/v1/config, `plugins.*` → PUT /api/v1/plugins/config);
  edits stage locally and flush on the page SAVE button. Buttons
  carry `action` (`ags:start` | `ags:stop` | `ags:exercise` |
  `save` | `ota:rollback`); GEN commands and OTA rollback are
  two-tap safety-gated, never a bare tap. A control with no
  `configPath`/`action` stays static and is reported, never
  presented as working. Still unwired on purpose (no path exists
  yet or a dedicated flow is needed): TEST CHANNEL (needs a channel
  pick), ADD CHANNEL / ADD DEVICE / ADD SHED TIER / EDIT DEVICE,
  CLEAR TOKEN / CLEAR PASSWORD, HDMI MODE group (needs live sys
  status for honest active state), ROTATE OTA KEY, REFRESH CUSTOM
  PROFILES, PROFILE STUDIO, VERIFY & ENABLE 2FA, OPEN ECOSYSTEM &
  PI TAB, REFRESH STATUS.
- **Edge Admin sign-in** (and the working settings/controls
  editors) still live in the hand-coded views, which are now the
  fallback when a layout fails to load. How to reach them from a
  layout screen is an open decision for Kiel.
