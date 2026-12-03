# Theme plugins

Themes are plugins. One file per theme in this directory, one line in
`index.ts`. No other file changes.

## Adding a theme

1. Copy `dark.ts` to `<id>.ts`, change `id`, `name`, `description`, and
   every variable in `vars` (all are required — see `types.ts`).
2. Register it in `index.ts`:
   `import { myTheme } from './my';` and add it to `THEMES`.

The active theme is applied by `applyTheme()` (sets `data-theme` on
`<html>` and writes the variables onto `documentElement.style`) and
persisted in localStorage under `opensolarpi_theme_v1`. Charts read
their series colours from the active theme, so a new theme re-colours
them automatically.

## Shipped themes

| id | Name | Notes |
| --- | --- | --- |
| `lcars` | LCARS | **Flagship / default.** Star Trek TNG: flat orange/peach/purple blocks on black, pill buttons, uppercase labels, elbow panel corners, 6px black gaps. Solar orange, battery lavender, load peach, grid blue — battery green is deliberately not used. |
| `dark` | Dark | Original default dark theme. |
| `light` | Light | Original light theme. |
| `daylight` | Daylight | Maximum-contrast white theme for bright rooms / sunlight. |

## Touch (10-inch display)

Tap targets are 44px minimum everywhere, 48px under coarse pointers
(`app.css`), with 15px base font on touch devices. Nothing in the UI
depends on hover.
