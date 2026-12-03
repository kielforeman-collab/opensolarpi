import type { ThemePlugin } from './types';

/**
 * Mockup theme (Dark) — the Dark half of the GUI mockup's theme
 * (space `opensolarpi-gui-mockup`, single-file index.html).
 *
 * Near-black green-tinted background (#0d100d), dark-green panels
 * (#151915), off-white ink, brighter amber (#f2b01e), green battery,
 * blue grid. Same IBM Plex Sans / IBM Plex Mono, 14px radii, pill
 * chips, uppercase micro-labels (see the app.css block).
 *
 * Load has NO dedicated accent in the mockup — the Power chart load line
 * uses muted ink-3 grey-green (#8a9284), so that is what --load is here.
 *
 * Dark values are from the mockup's CSS only (no Dark-mode screenshot
 * was captured for the mockup). Contrast here is good: solar 10.03:1,
 * load 5.95:1, green 8.96:1, blue 7.08:1 against the dark background.
 */
export const mockupDarkTheme: ThemePlugin = {
  id: 'mockup-dark',
  name: 'Mockup Dark',
  description: 'The GUI mockup, layout and all — warm sage and amber, dark.',
  isDark: true,
  vars: {
    '--bg': '#0d100d',
    '--surface': '#151915',
    '--surface-elevated': '#1a1f1a',
    '--border': '#262c25',
    '--border-strong': '#333b31',
    '--text': '#eef1ea',
    '--text-muted': '#a9b2a4',
    '--text-faint': '#8a9284',
    '--solar': '#f2b01e',
    '--solar-soft': '#2c230c',
    '--battery': '#35c983',
    '--battery-soft': '#123324',
    '--load': '#8a9284',
    '--load-soft': 'rgba(138, 146, 132, 0.14)',
    '--grid': '#5aa2e8',
    '--grid-soft': '#16283d',
    '--danger': '#f0705f',
    '--danger-soft': '#381a15',
    '--radius': '14px',
    '--radius-sm': '9px',
    '--font-sans': "'IBM Plex Sans', system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'IBM Plex Mono', ui-monospace, SFMono-Regular, Menlo, monospace"
  }
};
