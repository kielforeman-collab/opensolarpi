import type { ThemePlugin } from './types';

/** The original dark theme (previous `:root` defaults in app.css). */
export const darkTheme: ThemePlugin = {
  id: 'dark',
  name: 'Dark',
  description: 'Default dark instrumentation theme.',
  isDark: true,
  vars: {
    '--bg': '#111315',
    '--surface': '#181b1f',
    '--surface-elevated': '#20242a',
    '--border': 'rgba(255, 255, 255, 0.085)',
    '--border-strong': 'rgba(255, 255, 255, 0.16)',
    '--text': '#eef1f4',
    '--text-muted': '#9aa3ad',
    '--text-faint': '#68727d',
    '--solar': '#f59e0b',
    '--solar-soft': 'rgba(245, 158, 11, 0.14)',
    '--battery': '#10b981',
    '--battery-soft': 'rgba(16, 185, 129, 0.14)',
    '--load': '#f97316',
    '--load-soft': 'rgba(249, 115, 22, 0.14)',
    '--grid': '#38bdf8',
    '--grid-soft': 'rgba(56, 189, 248, 0.14)',
    '--danger': '#ef4444',
    '--danger-soft': 'rgba(239, 68, 68, 0.14)',
    '--radius': '12px',
    '--radius-sm': '8px',
    '--font-sans': "'Inter', -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    '--font-mono': "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, monospace"
  }
};
