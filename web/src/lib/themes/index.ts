import type { ThemePlugin } from './types';

export type { ThemePlugin } from './types';
import { lcarsTheme } from './lcars';
import { classicTheme } from './classic';
import { nemesisBlueTheme } from './nemesis-blue';
import { lowerDecksTheme } from './lower-decks';
import { lowerDecksPaddTheme } from './lower-decks-padd';
import { voyagerTheme } from './voyager';
import { picardTheme } from './picard';
import { mockupTheme } from './mockup';
import { mockupDarkTheme } from './mockup-dark';

/**
 * Theme plugin registry.
 *
 * To add a theme plugin: create one file in this directory exporting a
 * `ThemePlugin` (see `types.ts` for the shape and the worked example),
 * import it here, and add it to `THEMES`. Nothing else changes.
 *
 * The Default (light) theme is the default for fresh installs; Dark
 * is its pair — those are the Light/Dark themes. A saved theme choice
 * is never overridden — this only decides what a fresh install sees.
 * LCARS stays selectable. Theme ids keep their historical values
 * (`mockup` / `mockup-dark`) so saved preferences migrate in place.
 */
export const THEMES: ThemePlugin[] = [
  mockupTheme,
  mockupDarkTheme,
  lcarsTheme,
  classicTheme,
  nemesisBlueTheme,
  lowerDecksTheme,
  lowerDecksPaddTheme,
  voyagerTheme,
  picardTheme
];

export const DEFAULT_THEME_ID = 'mockup';

const STORAGE_KEY = 'opensolarpi_theme_v1';

/**
 * Retired theme ids from before the Light/Dark consolidation. A saved
 * preference for one of these migrates to its Light/Dark successor
 * instead of resetting to the default.
 */
export const LEGACY_THEME_ALIASES: Record<string, string> = {
  light: 'mockup',
  daylight: 'mockup',
  dark: 'mockup-dark'
};

export function migrateThemeId(id: string): string {
  return LEGACY_THEME_ALIASES[id] ?? id;
}

export function getTheme(id: string): ThemePlugin {
  const migrated = migrateThemeId(id);
  return THEMES.find((t) => t.id === migrated) ?? THEMES.find((t) => t.id === DEFAULT_THEME_ID)!;
}

/** The persisted theme id, or null when the user has never picked one. */
export function loadSavedThemeId(): string | null {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    return saved && THEMES.some((t) => t.id === migrateThemeId(saved)) ? migrateThemeId(saved) : null;
  } catch {
    return null;
  }
}

/**
 * Apply a theme: set `data-theme` on <html> (drives the per-theme CSS
 * overrides in app.css) and write every theme variable onto
 * documentElement.style, then persist the choice.
 */
export function applyTheme(theme: ThemePlugin): void {
  const root = document.documentElement;
  root.setAttribute('data-theme', theme.id);
  for (const [key, value] of Object.entries(theme.vars)) {
    root.style.setProperty(key, value);
  }
  try {
    localStorage.setItem(STORAGE_KEY, theme.id);
  } catch {
    // Private mode / storage unavailable: theme still applies for this session.
  }
}

/** Resolve the theme to use on first load: saved choice, else the default. */
export function resolveInitialTheme(): ThemePlugin {
  return getTheme(loadSavedThemeId() ?? DEFAULT_THEME_ID);
}
