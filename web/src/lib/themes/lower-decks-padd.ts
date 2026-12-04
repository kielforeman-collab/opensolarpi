import type { ThemePlugin } from './types';

/**
 * LCARS Lower Decks PADD — thelcars.com Lower Decks PADD theme.
 *
 * Palette from LCARS-26 `lower-decks-padd.css` (`:root`):
 * radioactive #88eeff, arctic-ice #66ccff, beta-blue #7799dd,
 * alpha-blue #5588ee, starship-white #f3f3fc, sunset-red #ff3300,
 * night-rain #455580. Body background is black;
 * --font-color resolves to beta-blue.
 * Grid takes the theme's blue (alpha-blue), exactly as lcars.ts takes
 * LCARS blue. Sunset-red is the palette's only warm colour, so it is
 * reserved for danger; load takes starship-white to stay distinct.
 */
export const lowerDecksPaddTheme: ThemePlugin = {
  id: 'lower-decks-padd',
  name: 'Lower Decks PADD',
  description: 'thelcars.com Lower Decks PADD — cool PADD blues with a red alert on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(136, 238, 255, 0.45)',
    '--border-strong': '#88eeff',
    '--text': '#7799dd',
    '--text-muted': '#66ccff',
    '--text-faint': '#7480a0',
    '--solar': '#88eeff',
    '--solar-soft': 'rgba(136, 238, 255, 0.18)',
    '--battery': '#7799dd',
    '--battery-soft': 'rgba(119, 153, 221, 0.18)',
    '--load': '#f3f3fc',
    '--load-soft': 'rgba(243, 243, 252, 0.18)',
    '--grid': '#5588ee',
    '--grid-soft': 'rgba(85, 136, 238, 0.20)',
    '--danger': '#ff3300',
    '--danger-soft': 'rgba(255, 51, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
