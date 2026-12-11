// Settings 8-group restructure: grouping, legacy deep links, and the
// Light/Dark theme rename with saved-preference migration.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { SETTINGS_GROUPS, resolveSettingsGroup } from './.compiled/settingsGroups.js';
import {
  THEMES,
  DEFAULT_THEME_ID,
  getTheme,
  loadSavedThemeId,
  migrateThemeId
} from './.compiled/themes/index.js';

const webDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('exactly 8 groups, setup order, off-grid first, security last', () => {
  assert.deepEqual(
    SETTINGS_GROUPS.map((g) => g.id),
    ['system', 'devices', 'power', 'safety', 'alerts', 'connections', 'display', 'security']
  );
});

test('every former section maps to exactly one group, nothing lost', () => {
  const legacy = SETTINGS_GROUPS.flatMap((g) => g.legacySections);
  assert.equal(new Set(legacy).size, legacy.length);
  assert.deepEqual(
    [...legacy].sort(),
    [
      'alerts', 'appearance', 'battery', 'devices', 'generator', 'homestead',
      'loads', 'mqtt', 'ota', 'plugins', 'profiles', 'safety', 'security',
      'site', 'voice'
    ]
  );
});

test('legacy deep links land in the right group', () => {
  assert.equal(resolveSettingsGroup('#settings/battery'), 'power');
  assert.equal(resolveSettingsGroup('#settings/generator'), 'power');
  assert.equal(resolveSettingsGroup('ota'), 'system');
  assert.equal(resolveSettingsGroup('#settings/profiles'), 'devices');
  assert.equal(resolveSettingsGroup('#settings/appearance'), 'display');
  assert.equal(resolveSettingsGroup('#settings/power'), 'power');
  assert.equal(resolveSettingsGroup('#settings/nonsense'), 'system');
  assert.equal(resolveSettingsGroup(null), 'system');
});

test('themes are Default (light) and Dark; no Mockup names user-visible', () => {
  const names = THEMES.map((t) => t.name);
  assert.ok(names.includes('Default'));
  assert.ok(names.includes('Dark'));
  assert.ok(!names.some((n) => /mockup/i.test(n)));
  assert.equal(getTheme(DEFAULT_THEME_ID).name, 'Default');
  // Exactly one Dark — the retired duplicate is out of the picker.
  assert.equal(names.filter((n) => n === 'Dark').length, 1);
  assert.ok(!names.includes('Light'));
  assert.ok(!names.includes('Daylight'));
});

test('saved theme preferences migrate, never reset', () => {
  assert.equal(migrateThemeId('mockup'), 'mockup');
  assert.equal(migrateThemeId('mockup-dark'), 'mockup-dark');
  assert.equal(migrateThemeId('light'), 'mockup');
  assert.equal(migrateThemeId('daylight'), 'mockup');
  assert.equal(migrateThemeId('dark'), 'mockup-dark');
  assert.equal(getTheme('dark').name, 'Dark');
  assert.equal(getTheme('light').name, 'Default');

  const store = new Map();
  globalThis.localStorage = {
    getItem: (k) => store.get(k) ?? null,
    setItem: (k, v) => store.set(k, v)
  };
  store.set('opensolarpi_theme_v1', 'dark');
  assert.equal(loadSavedThemeId(), 'mockup-dark');
  store.set('opensolarpi_theme_v1', 'mockup');
  assert.equal(loadSavedThemeId(), 'mockup');
  store.set('opensolarpi_theme_v1', 'bogus');
  assert.equal(loadSavedThemeId(), null);
});

test('theme switcher lives in Settings only, not the title bar', () => {
  const app = fs.readFileSync(path.join(webDir, 'src/App.svelte'), 'utf8');
  assert.ok(!app.includes('ThemePicker'), 'App.svelte must not render the theme switcher');
  const settings = fs.readFileSync(
    path.join(webDir, 'src/lib/components/Settings.svelte'),
    'utf8'
  );
  assert.ok(settings.includes('<ThemePicker'));
});

test('US net metering is not selectable; grid-tied editor is in Settings', () => {
  const editor = fs.readFileSync(
    path.join(webDir, 'src/lib/components/TariffEditor.svelte'),
    'utf8'
  );
  assert.ok(!editor.includes('<option value="net_metering1_to1">'));
  assert.ok(editor.indexOf('value="CAD"') < editor.indexOf('value="USD"'), 'Canada first');
  const totals = fs.readFileSync(
    path.join(webDir, 'src/lib/components/TotalsAndForecast.svelte'),
    'utf8'
  );
  assert.ok(!totals.includes('net_metering1_to1'));
  assert.ok(totals.includes('Settings → Power → Grid-Tied'));
});
