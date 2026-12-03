import type { ThemePlugin } from './types';

/** The original light theme (previous `[data-theme='light']` in app.css). */
export const lightTheme: ThemePlugin = {
  id: 'light',
  name: 'Light',
  description: 'Light theme for bright rooms and daylight use.',
  isDark: false,
  vars: {
    '--bg': '#f4f5f2',
    '--surface': '#ffffff',
    '--surface-elevated': '#eceee9',
    '--border': 'rgba(17, 19, 21, 0.09)',
    '--border-strong': 'rgba(17, 19, 21, 0.18)',
    '--text': '#14171a',
    '--text-muted': '#525b65',
    '--text-faint': '#7c8691',
    '--solar': '#b45309',
    '--solar-soft': 'rgba(180, 83, 9, 0.14)',
    '--battery': '#059669',
    '--battery-soft': 'rgba(5, 150, 105, 0.14)',
    '--load': '#ea580c',
    '--load-soft': 'rgba(234, 88, 12, 0.14)',
    '--grid': '#0284c7',
    '--grid-soft': 'rgba(2, 132, 199, 0.14)',
    '--danger': '#dc2626',
    '--danger-soft': 'rgba(220, 38, 38, 0.14)',
    '--radius': '12px',
    '--radius-sm': '8px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
