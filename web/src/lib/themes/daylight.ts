import type { ThemePlugin } from './types';

/**
 * High-contrast daylight theme: pure white background, near-black text,
 * saturated accents. Built for a 10-inch touchscreen in a bright room —
 * maximum legibility at arm's length, no subtle greys.
 */
export const daylightTheme: ThemePlugin = {
  id: 'daylight',
  name: 'Daylight',
  description: 'Maximum-contrast white theme for bright rooms and sunlight.',
  isDark: false,
  vars: {
    '--bg': '#ffffff',
    '--surface': '#ffffff',
    '--surface-elevated': '#e8e8e8',
    '--border': 'rgba(0, 0, 0, 0.25)',
    '--border-strong': 'rgba(0, 0, 0, 0.55)',
    '--text': '#000000',
    '--text-muted': '#333333',
    '--text-faint': '#595959',
    '--solar': '#b45309',
    '--solar-soft': 'rgba(180, 83, 9, 0.16)',
    '--battery': '#047857',
    '--battery-soft': 'rgba(4, 120, 87, 0.16)',
    '--load': '#c2410c',
    '--load-soft': 'rgba(194, 65, 12, 0.16)',
    '--grid': '#0369a1',
    '--grid-soft': 'rgba(3, 105, 161, 0.16)',
    '--danger': '#b91c1c',
    '--danger-soft': 'rgba(185, 28, 28, 0.16)',
    '--radius': '12px',
    '--radius-sm': '8px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
