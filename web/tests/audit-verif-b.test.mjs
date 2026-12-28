// Audit-verification PR B regressions (§2.3 firstOpen race, §2.4
// config $state.raw, §2.5 shared auxGate TTL, §3.7 UplotChart nits).
// Behavioural tests for the DOM-free logic (keyed request gate,
// first-open tracker); source guards for the Svelte wiring, which
// the existing node:test setup cannot mount (no jsdom/vitest in the
// lockfile — component mounting is covered by svelte-check typing
// the lazy-group props instead).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createKeyedRequestGate } from './.compiled/requestGate.js';
import { createFirstOpenTracker } from './.compiled/settingsGroups.js';

const webDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(webDir, rel), 'utf8');

test('per-resource gate: Overview fetch does not suppress Settings profiles/sys', async () => {
  let now = 0;
  const gates = createKeyedRequestGate(10_000, () => now);
  const fetched = [];
  const fetch = (resource) => async () => {
    fetched.push(resource);
    return resource;
  };
  // Overview scope: totals/config/offgrid/alerts, skips profiles/sys.
  for (const r of ['auth', 'totals', 'config', 'offgrid', 'alerts'])
    assert.equal(await gates.run(r, fetch(r)), r);
  // 2 s later the user opens Settings: profiles/sys were never
  // fetched, so they must run despite the fresh Overview stamp;
  // already-fetched resources stay TTL-skipped.
  now = 2_000;
  assert.equal(await gates.run('profiles', fetch('profiles')), 'profiles');
  assert.equal(await gates.run('sys', fetch('sys')), 'sys');
  assert.equal(await gates.run('config', fetch('config')), undefined);
  assert.equal(await gates.run('auth', fetch('auth')), undefined);
  assert.deepEqual(fetched, ['auth', 'totals', 'config', 'offgrid', 'alerts', 'profiles', 'sys']);
  // After the TTL every resource refetches; force bypasses per key.
  now = 12_001;
  assert.equal(await gates.run('config', fetch('config')), 'config');
  assert.equal(await gates.run('config', fetch('config')), undefined);
  assert.equal(await gates.run('config', fetch('config'), { force: true }), 'config');
});

test('per-resource gate: reverse order (Devices first) does not suppress totals/alerts', async () => {
  let now = 0;
  const gates = createKeyedRequestGate(10_000, () => now);
  const fetch = (resource) => async () => resource;
  for (const r of ['auth', 'profiles', 'config', 'offgrid', 'sys'])
    assert.equal(await gates.run(r, fetch(r)), r);
  now = 1_000;
  assert.equal(await gates.run('totals', fetch('totals')), 'totals');
  assert.equal(await gates.run('alerts', fetch('alerts')), 'alerts');
  assert.equal(await gates.run('profiles', fetch('profiles')), undefined);
});

test('per-resource gate: same key coalesces, different keys run in parallel, invalidate is scoped', async () => {
  let now = 0;
  const gates = createKeyedRequestGate(10_000, () => now);
  let calls = 0;
  const slow = async () => {
    const mine = ++calls;
    await new Promise((r) => setTimeout(r, 5));
    return mine;
  };
  const [a, b, c] = await Promise.all([
    gates.run('config', slow),
    gates.run('config', slow),
    gates.run('sys', slow)
  ]);
  assert.equal(calls, 2, 'config coalesced into one, sys ran separately');
  assert.equal(a, b);
  assert.notEqual(a, c);
  // Scoped invalidate (signed-out cleanup) frees only that resource.
  gates.invalidate('config');
  assert.equal(await gates.run('config', slow), 3);
  assert.equal(await gates.run('sys', slow), undefined);
  // Unscoped invalidate (connection switch) frees everything.
  gates.invalidate();
  assert.equal(await gates.run('sys', slow), 4);
});

test('first-open tracker: claim on mount fires exactly once per group', () => {
  const tracker = createFirstOpenTracker();
  // Selection happens before the lazy chunk resolves and must not
  // consume the claim — nothing is claimed until a group mounts.
  assert.equal(tracker.hasOpened('security'), false);
  // First mount of each lazy-fetching group claims (fetch runs)…
  for (const id of ['security', 'devices', 'connections', 'system'])
    assert.equal(tracker.claim(id), true, `${id} first mount must claim`);
  // …every later mount does not (no refetch on group switching).
  for (const id of ['security', 'devices', 'connections', 'system']) {
    assert.equal(tracker.claim(id), false, `${id} remount must not claim`);
    assert.equal(tracker.hasOpened(id), true);
  }
  // Groups are independent of each other.
  assert.equal(tracker.claim('power'), true);
});

test('Settings first-open wiring claims on mount, never on selection', () => {
  const settings = read('src/lib/components/Settings.svelte');
  assert.ok(!settings.includes('groupLoaded'), 'selection-time marking is the §2.3 race');
  assert.ok(settings.includes('createFirstOpenTracker()'));
  for (const id of ['system', 'devices', 'connections', 'security'])
    assert.ok(
      settings.includes(`claimFirstOpen={() => firstOpenTracker.claim('${id}')}`),
      `${id} must pass a mount-time claim`
    );
  for (const group of ['SystemGroup', 'DevicesGroup', 'ConnectionsGroup', 'SecurityGroup']) {
    const src = read(`src/lib/components/settings/${group}.svelte`);
    assert.ok(src.includes('if (!claimFirstOpen()) return;'), `${group} claims in its effect`);
    assert.ok(!src.includes('firstOpen: boolean'), `${group} must not take a stale boolean`);
  }
});

test('Settings group loaders are strictly typed (no any masking prop mismatches)', () => {
  const settings = read('src/lib/components/Settings.svelte');
  assert.ok(!settings.includes('Promise<{ default: any }>'));
  assert.ok(settings.includes('ReturnType<(typeof groupLoaders)[K]>'));
  // onShowView is optional in the shell, so it is optional in the
  // groups that receive it (they already call it with ?.).
  for (const group of ['SystemGroup', 'ConnectionsGroup']) {
    const src = read(`src/lib/components/settings/${group}.svelte`);
    assert.ok(src.includes('onShowView?: (view: string, section?: string) => void;'), group);
  }
});

test('config is deep $state while snap/history stay raw', () => {
  const app = read('src/App.svelte');
  assert.ok(app.includes('let config = $state<AppConfig | null>(null);'));
  assert.ok(!app.includes('let config = $state.raw'));
  assert.ok(app.includes('let snap = $state.raw'));
  assert.ok(app.includes('let historyPoints = $state.raw'));
});

test('App aux refresh gates per resource, not through one shared gate', () => {
  const app = read('src/App.svelte');
  assert.ok(app.includes('createKeyedRequestGate<AuxResource>(10_000)'));
  assert.ok(!app.includes('createRequestGate(10_000)'));
  for (const r of ['auth', 'totals', 'profiles', 'config', 'offgrid', 'sys', 'alerts'])
    assert.ok(app.includes(`fetchOrSkip('${r}'`), `${r} fetched through its own gate`);
});

test('Settings syncs late-arriving edgeAuth/sysStatus props', () => {
  const settings = read('src/lib/components/Settings.svelte');
  assert.ok(settings.includes('if (edgeAuth === syncedEdgeAuth) return;'));
  assert.ok(settings.includes('passwordConfigured = edgeAuth?.password_configured ?? null;'));
  assert.ok(settings.includes('totpEnabled = edgeAuth ? (edgeAuth.totp_enabled ?? false) : null;'));
  assert.ok(settings.includes('if (appSysStatus === syncedAppSysStatus) return;'));
  assert.ok(settings.includes('if (appSysStatus) sysStatus = appSysStatus;'));
  // Recovery codes fetch when TOTP becomes known after mount.
  const security = read('src/lib/components/settings/SecurityGroup.svelte');
  assert.ok(security.includes('recoveryFetchAttempted'));
});

test('UplotChart mount/theme nits stay fixed', () => {
  const chart = read('src/lib/components/UplotChart.svelte');
  assert.ok(!chart.includes('let lastWidth = 0;'), 'no redundant initial setSize');
  assert.ok(chart.includes('let lastWidth = Math.max(container.clientWidth, 240);'));
  assert.ok(chart.includes('if (pts === lastPoints) return;'), 'no redundant mount setData');
  assert.ok(
    !chart.includes('if (container && len > 0) createChart();'),
    'theme change recreates even with zero points'
  );
});
