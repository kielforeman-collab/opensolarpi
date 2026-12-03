/**
 * Theme plugins for the OpenSolarPi PWA.
 *
 * A theme is a self-contained plugin: one file per theme exporting a
 * `ThemePlugin` (see `dark.ts` / `lcars.ts` for examples), plus one line in
 * the registry (`index.ts`). Adding a theme never requires edits to
 * `App.svelte` styling logic, `app.css` selectors, or any chart code —
 * everything visual in the app reads CSS custom properties, and the charts
 * read the theme's series colours from the same definition.
 *
 * How to add a theme (a plugin author copies this shape):
 *
 * ```ts
 * // web/src/lib/themes/amber.ts
 * import type { ThemePlugin } from './types';
 *
 * export const amberTheme: ThemePlugin = {
 *   id: 'amber',
 *   name: 'Amber Terminal',
 *   description: 'Warm amber-on-black, high contrast.',
 *   isDark: true,
 *   vars: {
 *     '--bg': '#0a0800',
 *     '--surface': '#14100a',
 *     // ... every variable listed in ThemeVars (see types.ts) ...
 *     '--solar': '#ffb000',
 *     '--battery': '#ffcf5c',
 *     '--load': '#ff8c00',
 *     '--grid': '#ffd166',
 *     '--danger': '#ff3b30'
 *   }
 * };
 * ```
 *
 * Then register it in `index.ts`:
 *
 * ```ts
 * import { amberTheme } from './amber';
 * export const THEMES: ThemePlugin[] = [lcarsTheme, darkTheme, lightTheme, daylightTheme, amberTheme];
 * ```
 *
 * The active theme is applied by setting `data-theme="<id>"` on
 * `<html>` and writing every `--*` variable onto `documentElement.style`
 * (see `applyTheme` in `index.ts`). The choice is persisted in
 * localStorage under `opensolarpi_theme_v1`.
 */
export interface ThemeVars {
  /** Page background. */
  '--bg': string;
  /** Cards / panels / top bar. */
  '--surface': string;
  /** Elevated surfaces: chips, buttons, bars. */
  '--surface-elevated': string;
  /** Hairline borders. */
  '--border': string;
  /** Stronger borders (inputs, active nav). */
  '--border-strong': string;
  /** Primary text. */
  '--text': string;
  /** Secondary text. */
  '--text-muted': string;
  /** Faint text / hints. */
  '--text-faint': string;
  /** Solar PV accent. Must stay distinguishable from --battery/--load/--grid. */
  '--solar': string;
  '--solar-soft': string;
  /** Battery accent. */
  '--battery': string;
  '--battery-soft': string;
  /** Home load accent. */
  '--load': string;
  '--load-soft': string;
  /** Grid accent. */
  '--grid': string;
  '--grid-soft': string;
  /** Danger / error accent. */
  '--danger': string;
  '--danger-soft': string;
  /** Corner radius for panels/cards. Themes may set 0 for flat block looks. */
  '--radius': string;
  /** Corner radius for small controls. LCARS sets this to 999px (pill buttons). */
  '--radius-sm': string;
  /** Body font stack. */
  '--font-sans': string;
  /** Monospace stack for numbers. */
  '--font-mono': string;
}

export interface ThemePlugin {
  /** Stable id, used as the `data-theme` attribute value and the persisted key. */
  id: string;
  /** Human-readable name shown in the theme picker. */
  name: string;
  /** One-line description shown in the theme picker. */
  description: string;
  /** True for dark-background themes (drives chart axis/grid colours). */
  isDark: boolean;
  /** Every CSS custom property the app reads. No variable may be omitted. */
  vars: ThemeVars;
}
