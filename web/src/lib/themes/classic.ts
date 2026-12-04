import type { ThemePlugin } from './types';

/**
 * LCARS Classic — thelcars.com Classic theme.
 *
 * Palette from LCARS-26 `classic.css` (`:root`):
 * orange #eb943a, african-violet #baa4e5, almond-creme #fcc19f,
 * bluey #8899ff, true-mauve #c082a9, lilac #8a72a7, mars #ff2200.
 * Body background is black; --font-color resolves to african-violet.
 * Grid takes the theme's blue (bluey), exactly as lcars.ts takes LCARS blue.
 */
export const classicTheme: ThemePlugin = {
  id: 'classic',
  name: 'Classic',
  description: 'thelcars.com Classic — orange, violet and bluey on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(235, 148, 58, 0.45)',
    '--border-strong': '#eb943a',
    '--text': '#baa4e5',
    '--text-muted': '#c082a9',
    '--text-faint': '#8a72a7',
    '--solar': '#eb943a',
    '--solar-soft': 'rgba(235, 148, 58, 0.18)',
    '--battery': '#baa4e5',
    '--battery-soft': 'rgba(186, 164, 229, 0.18)',
    '--load': '#fcc19f',
    '--load-soft': 'rgba(252, 193, 159, 0.18)',
    '--grid': '#8899ff',
    '--grid-soft': 'rgba(136, 153, 255, 0.20)',
    '--danger': '#ff2200',
    '--danger-soft': 'rgba(255, 34, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
