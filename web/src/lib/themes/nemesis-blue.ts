import type { ThemePlugin } from './types';

/**
 * LCARS Nemesis Blue — thelcars.com Nemesis Blue theme.
 *
 * Palette from LCARS-26 `nemesis-blue.css` (`:root`):
 * cool #6699ff, ghost #88bbff, evening #2266ff, tangerine #ff8833,
 * honey #ffcc99, washed-pumpkin #ff7744, pumpkin #e63d00,
 * galaxy-gray #52526a. Body background is black;
 * --font-color resolves to cool.
 * Grid takes the theme's blue (evening), exactly as lcars.ts takes LCARS blue.
 */
export const nemesisBlueTheme: ThemePlugin = {
  id: 'nemesis-blue',
  name: 'Nemesis Blue',
  description: 'thelcars.com Nemesis Blue — cool blues with warm orange accents on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(255, 136, 51, 0.45)',
    '--border-strong': '#ff8833',
    '--text': '#6699ff',
    '--text-muted': '#88bbff',
    '--text-faint': '#52526a',
    '--solar': '#ff8833',
    '--solar-soft': 'rgba(255, 136, 51, 0.18)',
    '--battery': '#ffcc99',
    '--battery-soft': 'rgba(255, 204, 153, 0.18)',
    '--load': '#ff7744',
    '--load-soft': 'rgba(255, 119, 68, 0.18)',
    '--grid': '#2266ff',
    '--grid-soft': 'rgba(34, 102, 255, 0.20)',
    '--danger': '#e63d00',
    '--danger-soft': 'rgba(230, 61, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
