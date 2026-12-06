import type { ThemePlugin } from './types';

/**
 * LCARS Lower Decks — thelcars.com Lower Decks theme.
 *
 * Palette from LCARS-26 `lower-decks.css` (`:root`):
 * daybreak #ff9911, orange #ff7700, october-sunset #ff4400,
 * honey #ffcc99, harvestgold #ffaa44, butter #ffeecc.
 * Body background is black; --font-color resolves to daybreak.
 * This palette has no blue at all, so the grid role takes butter,
 * the palest shade — the only remaining hue-lightness step that stays
 * distinguishable from solar, battery and load.
 */
export const lowerDecksTheme: ThemePlugin = {
  id: 'lower-decks',
  name: 'Lower Decks',
  description: 'thelcars.com Lower Decks — all-orange sunset palette on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(255, 153, 17, 0.45)',
    '--border-strong': '#ff9911',
    '--text': '#ff9911',
    '--text-muted': '#ffcc99',
    '--text-faint': '#ffaa44',
    '--solar': '#ff9911',
    '--solar-soft': 'rgba(255, 153, 17, 0.18)',
    '--battery': '#ffcc99',
    '--battery-soft': 'rgba(255, 204, 153, 0.18)',
    '--load': '#ff7700',
    '--load-soft': 'rgba(255, 119, 0, 0.18)',
    '--grid': '#ffeecc',
    '--grid-soft': 'rgba(255, 238, 204, 0.20)',
    '--danger': '#ff4400',
    '--danger-soft': 'rgba(255, 68, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
