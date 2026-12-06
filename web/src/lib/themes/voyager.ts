import type { ThemePlugin } from './types';

/**
 * LCARS Voyager — thelcars.com Voyager theme.
 *
 * Palette from LCARS-26 `voyager.css` (`:root`):
 * command-gold #ffbb33, sky #70b5ff, science-blue #2288ff,
 * autumn-leaves #fb9004, frost #99ccff, red-alert #ff3300,
 * luna #bec2cf, pewter #74788b. Body background is black;
 * --font-color resolves to sky.
 * Grid takes the theme's blue (science-blue), exactly as lcars.ts takes
 * LCARS blue.
 */
export const voyagerTheme: ThemePlugin = {
  id: 'voyager',
  name: 'Voyager',
  description: 'thelcars.com Voyager — command gold and science blue on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(255, 187, 51, 0.45)',
    '--border-strong': '#ffbb33',
    '--text': '#70b5ff',
    '--text-muted': '#bec2cf',
    '--text-faint': '#74788b',
    '--solar': '#ffbb33',
    '--solar-soft': 'rgba(255, 187, 51, 0.18)',
    '--battery': '#99ccff',
    '--battery-soft': 'rgba(153, 204, 255, 0.18)',
    '--load': '#fb9004',
    '--load-soft': 'rgba(251, 144, 4, 0.18)',
    '--grid': '#2288ff',
    '--grid-soft': 'rgba(34, 136, 255, 0.20)',
    '--danger': '#ff3300',
    '--danger-soft': 'rgba(255, 51, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
