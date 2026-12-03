import type { ThemePlugin } from './types';

/**
 * Mockup theme (Light) — ported verbatim from the OpenSolarPi GUI mockup
 * (space `opensolarpi-gui-mockup`, single-file index.html).
 *
 * Warm sage-grey + amber: pale sage background (#eef0ea), white panels,
 * near-black ink, amber as the primary/solar accent, green battery, blue
 * grid. IBM Plex Sans / IBM Plex Mono, 14px card radii, 9px buttons,
 * pill chips, uppercase micro-labels (see the app.css block).
 *
 * Load has NO dedicated accent in the mockup — the Power chart load line
 * uses muted ink-3 grey-green (#646b60), so that is what --load is here.
 * Do not invent a load hex and attribute it to the mockup.
 *
 * Contrast note (measured, not guessed): on the light background the
 * mockup's own amber is 2.25:1 and green 3.02:1 as text — the mockup
 * itself uses amber-strong (#b97a06, 3.13:1) for links. The hexes below
 * are the mockup's literal values; if solar/battery text is hard to read
 * in the app, darken --solar/--battery the way the Light theme did
 * (solar #b45309), do not silently swap the palette.
 */
export const mockupTheme: ThemePlugin = {
  id: 'mockup',
  name: 'Mockup',
  description: 'The GUI mockup, layout and all — warm sage and amber, light.',
  isDark: false,
  vars: {
    '--bg': '#eef0ea',
    '--surface': '#ffffff',
    '--surface-elevated': '#f7f8f4',
    '--border': '#dde1d6',
    '--border-strong': '#cdd2c4',
    '--text': '#171a16',
    '--text-muted': '#4a5048',
    '--text-faint': '#646b60',
    '--solar': '#d9930d',
    '--solar-soft': '#fdf0d3',
    '--battery': '#1d9d63',
    '--battery-soft': '#dcf3e7',
    '--load': '#646b60',
    '--load-soft': 'rgba(100, 107, 96, 0.14)',
    '--grid': '#256fbd',
    '--grid-soft': '#ddeaf8',
    '--danger': '#c93a2e',
    '--danger-soft': '#fbe3df',
    '--radius': '14px',
    '--radius-sm': '9px',
    '--font-sans': "'IBM Plex Sans', system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'IBM Plex Mono', ui-monospace, SFMono-Regular, Menlo, monospace"
  }
};
