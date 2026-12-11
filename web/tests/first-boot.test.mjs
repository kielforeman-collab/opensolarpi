// Unit tests for web/src/lib/firstBoot.ts (Dec 11 2026 first-boot
// redesign decisions). Run via `npm test`.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CLAIM_ROTATION_SECS,
  claimExpiryLabel,
  entryFirstBootStep,
  firstBootSteps,
  nextFirstBootStep,
  prevFirstBootStep
} from './.compiled/firstBoot.js';

const ids = (softapActive) => firstBootSteps({ softapActive }).map((s) => s.id);

test('LAN Pi: no Wi-Fi step; install before Tailscale; secure right after pair', () => {
  assert.deepEqual(ids(false), [
    'pair',
    'secure',
    'install',
    'tailscale',
    'inverter',
    'battery',
    'generator',
    'confirm',
    'live'
  ]);
});

test('SoftAP Pi: Wi-Fi step appears before install/Tailscale', () => {
  const list = ids(true);
  assert.deepEqual(list, [
    'pair',
    'secure',
    'wifi',
    'install',
    'tailscale',
    'inverter',
    'battery',
    'generator',
    'confirm',
    'live'
  ]);
  assert.ok(list.indexOf('install') < list.indexOf('tailscale'));
});

test('next/prev walk the list and stop at the ends', () => {
  const steps = firstBootSteps({ softapActive: false });
  assert.equal(nextFirstBootStep(steps, 'pair'), 'secure');
  assert.equal(nextFirstBootStep(steps, 'tailscale'), 'inverter');
  assert.equal(nextFirstBootStep(steps, 'live'), null);
  assert.equal(prevFirstBootStep(steps, 'pair'), null);
  assert.equal(prevFirstBootStep(steps, 'secure'), 'pair');
});

test('entry: unclaimed pairs first; claimed lands on Secure', () => {
  assert.equal(entryFirstBootStep({ claimed: false, softapActive: false }), 'pair');
  assert.equal(entryFirstBootStep({ claimed: true, softapActive: false }), 'secure');
});

test('entry: deep links honoured only when the step exists for this Pi', () => {
  assert.equal(
    entryFirstBootStep({ claimed: true, softapActive: false, requested: 'inverter' }),
    'inverter'
  );
  // Wi-Fi deep link on a LAN Pi must not resurrect the Wi-Fi step.
  assert.equal(
    entryFirstBootStep({ claimed: true, softapActive: false, requested: 'wifi' }),
    'secure'
  );
  assert.equal(
    entryFirstBootStep({ claimed: true, softapActive: true, requested: 'wifi' }),
    'wifi'
  );
  assert.equal(
    entryFirstBootStep({ claimed: true, softapActive: false, requested: 'bogus' }),
    'secure'
  );
});

test('claim rotation is 10 minutes and expiry copy is honest', () => {
  assert.equal(CLAIM_ROTATION_SECS, 600);
  const now = 1_700_000_000;
  assert.equal(claimExpiryLabel(null, now), null);
  assert.equal(claimExpiryLabel(now + 420, now), 'refreshes in 7m');
  assert.equal(claimExpiryLabel(now + 45, now), 'refreshes in 45s');
  assert.equal(claimExpiryLabel(now - 5, now), 'refreshing…');
});
