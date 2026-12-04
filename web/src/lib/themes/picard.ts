import type { ThemePlugin } from './types';

/**
 * LCARS Picard — thelcars.com Picard theme.
 *
 * Palette from LCARS-26 `picard.css` (`:root`):
 * light-orange-red #ff6753, orange-red #e7442a, pale-orange-red #ff977b,
 * bright-blue #41c4f7, blue #37a6d1, dark-blue #1c3c55,
 * medium-dark-blue #2a7193, light-gray #9ea5ba, ghost-gray #d2d5df,
 * primary-gray #6d748c, medium-dark-gray #52596e, dark-gray #2f3749,
 * starlight #f3f4f7. Body background is black with body text light-gray.
 * Grid takes the theme's blue (blue), exactly as lcars.ts takes LCARS blue.
 * Elevated surfaces use dark-gray from the palette instead of the
 * neutral #141414 the other LCARS themes use.
 */
export const picardTheme: ThemePlugin = {
  id: 'picard',
  name: 'Picard',
  description: 'thelcars.com Picard — orange-red and steel blue on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#2f3749',
    '--border': 'rgba(255, 103, 83, 0.45)',
    '--border-strong': '#ff6753',
    '--text': '#9ea5ba',
    '--text-muted': '#8a90a3',
    '--text-faint': '#757a8b',
    '--solar': '#ff6753',
    '--solar-soft': 'rgba(255, 103, 83, 0.18)',
    '--battery': '#41c4f7',
    '--battery-soft': 'rgba(65, 196, 247, 0.18)',
    '--load': '#ff977b',
    '--load-soft': 'rgba(255, 151, 123, 0.18)',
    '--grid': '#37a6d1',
    '--grid-soft': 'rgba(55, 166, 209, 0.20)',
    '--danger': '#e7442a',
    '--danger-soft': 'rgba(231, 68, 42, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
