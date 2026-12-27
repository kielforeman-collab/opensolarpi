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
// Phase 2.2 split: Settings shell + settings/* group components.
const settingsSrc = () =>
  fs.readdirSync(path.join(webDir, 'src/lib/components/settings'))
    .map((f) => fs.readFileSync(path.join(webDir, 'src/lib/components/settings', f), 'utf8'))
    .join('\n') +
  fs.readFileSync(path.join(webDir, 'src/lib/components/Settings.svelte'), 'utf8');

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
  const settings = settingsSrc();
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

import { SETTINGS_FIELD_INDEX, filterSettingsFields } from './.compiled/settingsGroups.js';

test('settings filter finds fields and jumps to their group', () => {
  const mqtt = filterSettingsFields('mqtt');
  assert.ok(mqtt.some((f) => f.label === 'MQTT & Home Assistant' && f.group === 'connections'));
  assert.ok(filterSettingsFields('broker').every((f) => f.group === 'connections'));
  assert.ok(filterSettingsFields('SOC').some((f) => f.group === 'power'));
  assert.deepEqual(filterSettingsFields('  '), []);
  assert.deepEqual(filterSettingsFields('zzzz-no-match'), []);
});

test('filter index labels all exist in Settings.svelte (no drift)', () => {
  const src = settingsSrc().replaceAll('&amp;', '&');
  for (const f of SETTINGS_FIELD_INDEX) {
    assert.ok(src.includes(f.label), `stale filter label: ${f.label}`);
    if (f.fieldId) assert.ok(src.includes(`id="${f.fieldId}"`), `stale field id: ${f.fieldId}`);
  }
});

test('list nav with value summaries, phone detail, power sub-nav', () => {
  const src = settingsSrc();
  assert.ok(src.includes('settings-nav-row') && src.includes('groupSummary(g.id)'));
  assert.ok(src.includes('settings-back') && src.includes('mobileDetail'));
  assert.ok(src.includes('settings-subnav') && src.includes('panel-battery'));
  assert.ok(!src.includes('role="tablist" aria-label="Settings groups"'), 'tab strip retired');
});

test('every number input carries min and max', () => {
  const src = settingsSrc();
  const nums = src.match(/<input[^>]*type="number"[^>]*>/g) ?? [];
  assert.equal(nums.length, 62);
  for (const n of nums) assert.ok(n.includes('min=') && n.includes('max='), n);
});

test('reset uses daemon defaults, danger zoned, link rows present', () => {
  const src = settingsSrc();
  assert.ok(src.includes('fetchConfigDefaults') && src.includes('dangerArmed'));
  assert.ok((src.match(/<ResetButton/g) ?? []).length >= 9);
  assert.ok(src.includes('to defaults'));
  assert.ok(src.includes('danger-zone'));
  assert.ok(src.includes("onShowView?.('settings', 'remote')"));
  assert.ok(src.includes("onShowView?.('settings', 'ecosystem')"));
  const api = fs.readdirSync(path.join(webDir, 'src/lib/api'))
    .map((f) => fs.readFileSync(path.join(webDir, 'src/lib/api', f), 'utf8'))
    .join('\n');
  assert.ok(api.includes('/api/v1/config/defaults'));
});
