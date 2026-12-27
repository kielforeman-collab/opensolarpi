// Mobile navigation model (Kiel's Dec 8 direction, re-confirmed
// Dec 11): on phone widths the bottom bar carries the four most-used
// destinations plus a hamburger holding the full desktop menu. The
// title bar stays one row — lock, notifications and admin sign-in
// live in the hamburger, and there is no chat/voice icon on mobile
// (voice is Pi-only). Overview splits into Flow / Battery / System /
// Log swipe pages, one screen each. Desktop keeps the sidebar;
// embedded/ESP screens have no bottom bar at all (PR #90).
//
// Pure and DOM-free so the route mapping and swipe maths are unit
// tested; App.svelte renders from these tables.

export type View = 'overview' | 'energy' | 'devices' | 'controls' | 'alerts' | 'settings';

export const ALL_VIEWS: View[] = [
  'overview',
  'energy',
  'devices',
  'controls',
  'alerts',
  'settings'
];

export function isView(value: string | null | undefined): value is View {
  return value != null && (ALL_VIEWS as string[]).includes(value);
}

/** The four bottom-bar destinations: the daily monitoring views.
 *  Alerts and Settings are reached through the hamburger (the Menu
 *  button carries the unresolved-alert badge so nothing is hidden). */
export const BOTTOM_BAR_VIEWS: View[] = ['overview', 'energy', 'devices', 'controls'];

export const VIEW_LABELS: Record<View, string> = {
  overview: 'Overview',
  energy: 'Energy',
  devices: 'Devices',
  controls: 'Controls',
  alerts: 'Alerts',
  settings: 'Settings'
};

/** The hamburger drawer: the full desktop menu, same grouping as the
 *  sidebar (Monitor / System). Every view appears exactly once. */
export const MENU_GROUPS: { label: string; views: View[] }[] = [
  { label: 'Monitor', views: ['overview', 'energy', 'devices', 'controls'] },
  { label: 'System', views: ['alerts', 'settings'] }
];

/** Overview phone pages, in swipe order. */
export type PhonePage = 'flow' | 'battery' | 'system' | 'log';

export const PHONE_PAGES: PhonePage[] = ['flow', 'battery', 'system', 'log'];

export const PHONE_LABELS: Record<PhonePage, string> = {
  flow: 'Flow',
  battery: 'Battery',
  system: 'System',
  log: 'Log'
};

/** Step one Overview page in `dir` (+1 forward, -1 back), clamped at
 *  both ends — swiping past Flow or Log stays put. */
export function stepPhonePage(page: PhonePage, dir: number): PhonePage {
  const idx = PHONE_PAGES.indexOf(page);
  const next = Math.max(0, Math.min(PHONE_PAGES.length - 1, idx + Math.sign(dir)));
  return PHONE_PAGES[next];
}

/** Step between the four main views (swipe outside Overview),
 *  clamped; views outside the bottom bar don't move. */
export function stepMainView(view: View, dir: number): View {
  const idx = BOTTOM_BAR_VIEWS.indexOf(view);
  if (idx < 0) return view;
  const next = Math.max(0, Math.min(BOTTOM_BAR_VIEWS.length - 1, idx + Math.sign(dir)));
  return BOTTOM_BAR_VIEWS[next];
}

/** Classify a touch delta as a horizontal swipe: -1 (rightward,
 *  previous), +1 (leftward, next), or 0 (not a swipe). Requires a
 *  deliberate horizontal travel that dominates any vertical drift,
 *  so scrolling a page never flips it. */
export function swipeStep(dx: number, dy: number): -1 | 0 | 1 {
  if (Math.abs(dx) < 64 || Math.abs(dx) < Math.abs(dy) * 1.6) return 0;
  return dx < 0 ? 1 : -1;
}

/** Settings sub-sections (Phase 2.2: moved from App.svelte so
 * shell chunk components can type their props). */
export type SettingsSection = 'settings' | 'remote' | 'ecosystem' | 'kiosk';
/** Which view's auxiliary data a refresh covers. */
export type AuxScope = View | 'all';
