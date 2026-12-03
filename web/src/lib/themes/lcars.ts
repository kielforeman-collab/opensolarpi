import type { ThemePlugin } from './types';

/**
 * LCARS — Star Trek: The Next Generation flagship theme.
 *
 * Design rules (from the LCARS style guide):
 * - Flat colour blocks, no gradients, no shadows: black background with
 *   ~6px black gaps between blocks (the layout's `gap` does this).
 * - LCARS palette: orange #FF9900, peach/tan #FFCC99, purple/lavender
 *   #CC99CC, blue #6666CC, on black.
 * - Pill buttons: oblong rounded-end buttons, uppercase labels
 *   (radius-sm is 999px; the uppercase treatment lives in app.css under
 *   `[data-theme='lcars']`).
 * - The classic LCARS "elbow" curve on panel corners (also in app.css).
 *
 * Legibility over cosplay: the four power-flow series stay distinguishable
 * by hue AND by their labels — solar is LCARS orange, battery is lavender,
 * load is peach, grid is LCARS blue, danger is orange-red. Battery green
 * is deliberately NOT used: green is not in the LCARS palette, and the
 * lavender/blue split keeps battery vs grid readable at a glance.
 */
export const lcarsTheme: ThemePlugin = {
  id: 'lcars',
  name: 'LCARS',
  description: 'Star Trek: The Next Generation LCARS — flat orange/peach/purple blocks on black.',
  isDark: true,
  vars: {
    '--bg': '#000000',
    '--surface': '#000000',
    '--surface-elevated': '#141414',
    '--border': 'rgba(255, 153, 0, 0.45)',
    '--border-strong': '#ff9900',
    '--text': '#ffcc99',
    '--text-muted': '#cc99cc',
    '--text-faint': '#9999cc',
    '--solar': '#ff9900',
    '--solar-soft': 'rgba(255, 153, 0, 0.18)',
    '--battery': '#cc99cc',
    '--battery-soft': 'rgba(204, 153, 204, 0.18)',
    '--load': '#ffcc99',
    '--load-soft': 'rgba(255, 204, 153, 0.18)',
    '--grid': '#6666cc',
    '--grid-soft': 'rgba(102, 102, 204, 0.20)',
    '--danger': '#ff3300',
    '--danger-soft': 'rgba(255, 51, 0, 0.18)',
    '--radius': '0px',
    '--radius-sm': '999px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
