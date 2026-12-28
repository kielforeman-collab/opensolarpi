// Phase 1.4 web performance: request gate behaviour + source guards
// for the lazy-route / $state.raw / poll-pause changes, so a future
// edit cannot silently re-eager-import Settings or re-storm fetches.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequestGate } from './.compiled/requestGate.js';

const webDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(webDir, rel), 'utf8');

test('request gate coalesces concurrent runs into one fetch batch', async () => {
  let calls = 0;
  const gate = createRequestGate(10_000, () => 0);
  const fn = async () => {
    calls++;
    await new Promise((r) => setTimeout(r, 5));
    return calls;
  };
  const [a, b, c] = await Promise.all([gate.run(fn), gate.run(fn), gate.run(fn)]);
  assert.equal(calls, 1);
  assert.deepEqual([a, b, c], [1, 1, 1]);
});

test('request gate skips non-forced runs inside the TTL, forced runs execute', async () => {
  let now = 0;
  let calls = 0;
  const gate = createRequestGate(10_000, () => now);
  const fn = async () => ++calls;
  assert.equal(await gate.run(fn), 1);
  now = 5_000;
  assert.equal(await gate.run(fn), undefined);
  assert.equal(calls, 1);
  assert.equal(await gate.run(fn, { force: true }), 2);
  now = 20_000;
  assert.equal(await gate.run(fn), 3);
});

test('forced run during an in-flight run queues one follow-up', async () => {
  let calls = 0;
  const gate = createRequestGate(10_000, () => 0);
  const fn = async () => {
    const mine = ++calls;
    await new Promise((r) => setTimeout(r, 5));
    return mine;
  };
  const first = gate.run(fn);
  const forced = gate.run(fn, { force: true });
  const forced2 = gate.run(fn, { force: true });
  assert.equal(await first, 1);
  assert.equal(await forced, 2);
  assert.equal(await forced2, 2);
  assert.equal(calls, 2);
});

test('App lazy-loads heavy views and raw-states snapshot data', () => {
  const app = read('src/App.svelte');
  for (const comp of ['Settings', 'EnergyView', 'DevicesView', 'ControlsView', 'SetupWizard', 'KioskFlow', 'UplotChart']) {
    assert.ok(!app.includes(`import ${comp} from`), `${comp} must not be eagerly imported`);
    assert.ok(app.includes(`import('./lib/components/${comp}.svelte')`), `${comp} lazy import missing`);
  }
  assert.ok(app.includes('let snap = $state.raw'));
  assert.ok(app.includes('let historyPoints = $state.raw'));
  // Poll pausing: first-boot routes and kiosk skip the aux batch,
  // hidden tabs stop the stream.
  assert.ok(app.includes("if (setupRoute || wizardRoute || tailnetRoute) return;"));
  assert.ok(app.includes('document.hidden'));
});

test('Settings does not re-fetch what App already loaded', () => {
  const settings = read('src/lib/components/Settings.svelte');
  assert.ok(!settings.includes('fetchEdgeAuthStatus'));
  assert.ok(!settings.includes('onMount'));
  assert.ok(settings.includes('createFirstOpenTracker'));
});

test('leak and animation guards stay in place', () => {
  assert.ok(read('src/lib/components/SoundToggle.svelte').includes('$effect(() => soundEnabled.subscribe'));
  assert.ok(read('src/lib/components/QrScanner.svelte').includes('destroyed'));
  assert.ok(!read('src/lib/components/CellChart.svelte').includes('transition: height'));
  const css = fs.readdirSync(path.join(webDir, 'src/styles'))
    .map((f) => read(path.join('src/styles', f))).join('\n');
  assert.ok(!css.includes('box-shadow: 0 0 0 6px'));
  const uplot = read('src/lib/components/UplotChart.svelte');
  assert.ok(!uplot.includes('let lastThemeId = $state'));
});
