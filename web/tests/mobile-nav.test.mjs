// Mobile bottom bar + hamburger + Overview swipe pages: route
// mapping, swipe maths, and the title-bar rules (one row, no chat
// icon on mobile, lock/admin under the hamburger).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  ALL_VIEWS,
  BOTTOM_BAR_VIEWS,
  MENU_GROUPS,
  PHONE_PAGES,
  isView,
  stepMainView,
  stepPhonePage,
  swipeStep
} from './.compiled/mobileNav.js';

const webDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// Phase 2.2 split: App shell + lib/app/* chunks, app.css + styles/*.
const readTree = (rel) =>
  fs.readdirSync(path.join(webDir, rel), { recursive: true })
    .filter((f) => /\.(svelte|css|ts)$/.test(f))
    .map((f) => fs.readFileSync(path.join(webDir, rel, f), 'utf8'))
    .join('\n');
const app =
  fs.readFileSync(path.join(webDir, 'src/App.svelte'), 'utf8') + readTree('src/lib/app');
const css = readTree('src/styles');

test('bottom bar is the four monitoring views; hamburger carries all six', () => {
  assert.deepEqual(BOTTOM_BAR_VIEWS, ['overview', 'energy', 'devices', 'controls']);
  const menuViews = MENU_GROUPS.flatMap((g) => g.views);
  assert.deepEqual([...menuViews].sort(), [...ALL_VIEWS].sort());
  assert.equal(new Set(menuViews).size, ALL_VIEWS.length);
  // Alerts/Settings are hamburger-only, never bottom-bar items.
  assert.ok(!BOTTOM_BAR_VIEWS.includes('alerts'));
  assert.ok(!BOTTOM_BAR_VIEWS.includes('settings'));
});

test('deep-link view validation accepts exactly the six views', () => {
  for (const v of ALL_VIEWS) assert.ok(isView(v));
  assert.ok(!isView('chat'));
  assert.ok(!isView('layouts'));
  assert.ok(!isView(null));
  assert.ok(!isView(undefined));
});

test('Overview swipe pages are Flow/Battery/System/Log, clamped', () => {
  assert.deepEqual(PHONE_PAGES, ['flow', 'battery', 'system', 'log']);
  assert.equal(stepPhonePage('flow', 1), 'battery');
  assert.equal(stepPhonePage('battery', 1), 'system');
  assert.equal(stepPhonePage('log', 1), 'log');
  assert.equal(stepPhonePage('flow', -1), 'flow');
  assert.equal(stepPhonePage('system', -1), 'battery');
});

test('main-view swipe steps the bottom-bar views only', () => {
  assert.equal(stepMainView('overview', 1), 'energy');
  assert.equal(stepMainView('controls', 1), 'controls');
  assert.equal(stepMainView('overview', -1), 'overview');
  assert.equal(stepMainView('alerts', 1), 'alerts');
  assert.equal(stepMainView('settings', -1), 'settings');
});

test('swipe classification needs deliberate horizontal travel', () => {
  assert.equal(swipeStep(-100, 10), 1); // leftward → next
  assert.equal(swipeStep(100, -10), -1); // rightward → previous
  assert.equal(swipeStep(-40, 0), 0); // too short
  assert.equal(swipeStep(-100, 90), 0); // mostly vertical scroll
  assert.equal(swipeStep(0, -200), 0);
});

test('bottom bar renders four views plus Menu with the alert badge', () => {
  const nav = app.slice(app.indexOf('class="bottomnav"'), app.indexOf('</nav>', app.indexOf('class="bottomnav"')));
  for (const label of ['Overview', 'Energy', 'Devices', 'Controls', 'Menu']) {
    assert.ok(nav.includes(label), `bottom bar missing ${label}`);
  }
  assert.ok(!nav.includes('>Alerts<') && !nav.includes('Settings\n'));
  assert.ok(nav.includes('aria-expanded={menuOpen}'));
  assert.ok(nav.includes('class="badge"'));
});

test('hamburger drawer holds the full menu and the admin row', () => {
  assert.ok(app.includes('class="mobile-menu"'));
  assert.ok(app.includes('MENU_GROUPS'));
  assert.ok(app.includes('Admin unlocked — Lock session'));
  assert.ok(app.includes('Admin sign in'));
  // Drawer and backdrop exist only at phone widths.
  assert.match(css, /\.menu-backdrop,\s*\.mobile-menu \{\s*display: none;/);
});

test('mobile title bar is one row with no chat/voice icon', () => {
  // ≤900px hides the voice listener, mockup lock/bell, and the
  // default topbar chips; those actions live in the drawer.
  assert.match(css, /\.topbar \.tbv,\s*\.mockup-topbar \.tbv,\s*\.mockup-topbar \.icon-btn,\s*\.topbar-meta \{\s*display: none !important;/);
  // Bottom bar: five columns, safe-area padding, 44px+ targets.
  assert.match(css, /grid-template-columns: repeat\(5, minmax\(0, 1fr\)\)/);
  assert.ok(css.includes('env(safe-area-inset-bottom)'));
  assert.match(css, /\.bottomnav button \{[^}]*min-height: 52px/);
  assert.match(css, /\.mobile-menu \.menu-row \{[^}]*min-height: 48px/);
});

test('Overview pager is not mockup-gated any more', () => {
  assert.ok(!css.includes('.mockup-layout .phone-'));
  assert.ok(app.includes('class="phone-pager"'));
  assert.ok(!app.includes('{#if isMockupLayout}\n          <nav class="phone-pager"'));
});
