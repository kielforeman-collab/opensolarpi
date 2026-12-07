// Phase 4 #25: layout control wiring helpers — mirrors
// pi-native-egui/src/layout_controls.rs (same cases, same coercion).
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  applyPendingEdits,
  coerceConfigNumber,
  configSectionForPath,
  configSubpath,
  isValidConfigPath,
  isValidLayoutAction,
  resolveConfigPath,
  resolveConfigValue,
  setConfigPath
} from './.compiled/layoutConfig.js';

test('sections, subpaths and validation', () => {
  assert.equal(configSectionForPath('offgrid.ags.enabled'), 'offgrid');
  assert.equal(configSectionForPath('app.poll_interval_ms'), 'app');
  assert.equal(configSectionForPath('plugins.spot_tariff.enabled'), 'plugins');
  assert.equal(configSectionForPath('bogus.x'), null);
  // A bare section still resolves (validity needs a field below it).
  assert.equal(configSectionForPath('offgrid'), 'offgrid');
  assert.equal(configSubpath('offgrid.ags.enabled'), 'ags.enabled');
  assert.equal(isValidConfigPath('offgrid.ags.enabled'), true);
  assert.equal(isValidConfigPath('offgrid'), false);
  assert.equal(isValidConfigPath('nope.x'), false);
  assert.equal(isValidLayoutAction('ags:start'), true);
  assert.equal(isValidLayoutAction('ags:stop'), true);
  assert.equal(isValidLayoutAction('ags:exercise'), true);
  assert.equal(isValidLayoutAction('save'), true);
  assert.equal(isValidLayoutAction('ota:rollback'), true);
  assert.equal(isValidLayoutAction('ags:explode'), false);
  assert.equal(isValidLayoutAction('save-all'), false);
});

test('resolve prefers pending, then config, then undefined', () => {
  const docs = {
    app: { poll_interval_ms: 2000, control: { allow_ui_writes: false } },
    offgrid: { ags: { enabled: true, start_soc_pct: 20 } },
    plugins: { spot_tariff: { enabled: false } }
  };
  assert.equal(resolveConfigValue(docs, {}, 'app.poll_interval_ms'), 2000);
  assert.equal(resolveConfigValue(docs, {}, 'offgrid.ags.enabled'), true);
  assert.equal(resolveConfigValue(docs, {}, 'app.missing'), undefined);
  assert.equal(
    resolveConfigValue(docs, { 'app.poll_interval_ms': 5000 }, 'app.poll_interval_ms'),
    5000
  );
});

test('set + resolve round-trip through nested paths', () => {
  const doc = { a: { b: 1 } };
  setConfigPath(doc, 'a.c.d', 42);
  assert.equal(resolveConfigPath(doc, 'a.c.d'), 42);
  assert.equal(resolveConfigPath(doc, 'a.b'), 1);
  assert.equal(resolveConfigPath(doc, 'x.y'), undefined);
});

test('applyPendingEdits groups by section and coerces ints', () => {
  const docs = {
    app: { poll_interval_ms: 2000, control: { allow_ui_writes: false } },
    // 20.5 (not 20): JS JSON has one number type, so an integer-valued
    // current would make coerceConfigNumber round — the float path is
    // what this case exercises.
    offgrid: { ags: { start_soc_pct: 20.5 } },
    plugins: { spot_tariff: { enabled: false } }
  };
  const out = applyPendingEdits(
    {
      'app.poll_interval_ms': 5000.0,
      'app.control.allow_ui_writes': true,
      'offgrid.ags.start_soc_pct': 25.5,
      'bogus.x': 1
    },
    docs
  );
  assert.equal(out.app.poll_interval_ms, 5000);
  assert.equal(Number.isInteger(out.app.poll_interval_ms), true);
  assert.equal(out.app.control.allow_ui_writes, true);
  assert.equal(out.offgrid.ags.start_soc_pct, 25.5);
  assert.equal(out.plugins, undefined);
  // Bases are untouched (clones, not mutation).
  assert.equal(docs.app.poll_interval_ms, 2000);
});

test('coerceConfigNumber rounds floats for integer fields', () => {
  assert.equal(coerceConfigNumber(2000.0, 2000), 2000);
  // JS JSON has one number type, so an integer-valued current (20.0
  // parses as 20) means "integer field" — the value rounds. The Rust
  // side keeps the f64/u64 distinction; both agree on the cases
  // that matter: integer field → integer out, float field → tenths.
  assert.equal(coerceConfigNumber(20.6, 20), 21);
  assert.equal(coerceConfigNumber(20.64, 20.5), 20.6);
  assert.equal(coerceConfigNumber(7.0, undefined), 7);
  assert.equal(coerceConfigNumber(7.04, undefined), 7);
});
