// Unit tests for web/src/lib/onboarding.ts (Phase 1 payload parsing,
// claim codes, Phase 1b tailnet URLs / key expiry / failover ordering).
// Run via `npm test` (tests/run-tests.mjs compiles onboarding.ts first).
import test from 'node:test';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import {
  CLAIM_CODE_ALPHABET,
  buildOnboardingPayload,
  isPayloadExpired,
  isValidClaimCode,
  keyExpiryInfo,
  normaliseClaimCode,
  normaliseDnsName,
  orderConnectionCandidates,
  parseOnboardingPayload,
  tailnetDashboardUrl
} from './.compiled/onboarding.js';

const SAMPLE =
  'http://192.168.1.42:8080/setup?v=1&host=opensolar.local&ip=192.168.1.42&site=site-1&pub=ABCDEF&claim=OSP-7K2Q-9X4M&exp=1893456000';
const LEGACY_SAMPLE =
  'osp://onboard?v=1&host=opensolar.local&ip=192.168.1.42&site=site-1&pub=ABCDEF&claim=OSP-7K2Q-9X4M&exp=1893456000';

test('parseOnboardingPayload: parses the canonical payload', () => {
  const p = parseOnboardingPayload(SAMPLE);
  assert.ok(p);
  assert.equal(p.version, '1');
  assert.equal(p.host, 'opensolar.local');
  assert.equal(p.ip, '192.168.1.42');
  assert.equal(p.site, 'site-1');
  assert.equal(p.pub, 'ABCDEF');
  assert.equal(p.claim, 'OSP-7K2Q-9X4M');
  assert.equal(p.exp, 1893456000);
});

test('parseOnboardingPayload: still accepts the legacy osp:// form', () => {
  const p = parseOnboardingPayload(LEGACY_SAMPLE);
  assert.ok(p);
  assert.equal(p.claim, 'OSP-7K2Q-9X4M');
});

test('buildOnboardingPayload: plain web link, LAN IP authority', () => {
  const built = buildOnboardingPayload(parseOnboardingPayload(SAMPLE));
  assert.ok(built.startsWith('http://192.168.1.42:8080/setup?v=1&'), built);
});

test('non-default serving port parses and round-trips', () => {
  const p = parseOnboardingPayload(SAMPLE.replace(':8080/', ':18081/') + '&port=18081');
  assert.ok(p);
  assert.equal(p.port, 18081);
  const built = buildOnboardingPayload(p);
  assert.ok(built.startsWith('http://192.168.1.42:18081/setup?'), built);
  assert.equal(parseOnboardingPayload(built).port, 18081);
  assert.equal(parseOnboardingPayload(SAMPLE).port, 8080);
});

test('parseOnboardingPayload: rejects non-onboarding text', () => {
  assert.equal(parseOnboardingPayload('https://login.tailscale.com/a/abc'), null);
  assert.equal(parseOnboardingPayload('OSP-7K2Q-9X4M'), null);
  assert.equal(parseOnboardingPayload(''), null);
});

test('parseOnboardingPayload: missing optional fields become null', () => {
  const p = parseOnboardingPayload('osp://onboard?v=1&claim=OSP-7K2Q-9X4M');
  assert.ok(p);
  assert.equal(p.host, null);
  assert.equal(p.exp, null);
});

test('build/parse round-trip', () => {
  const p = parseOnboardingPayload(SAMPLE);
  assert.equal(parseOnboardingPayload(buildOnboardingPayload(p)).claim, 'OSP-7K2Q-9X4M');
});

test('isPayloadExpired: honours exp, null never expires', () => {
  assert.equal(isPayloadExpired({ exp: 1000 }, 2000), true);
  assert.equal(isPayloadExpired({ exp: 3000 }, 2000), false);
  assert.equal(isPayloadExpired({ exp: null }, 2000), false);
});

test('normaliseClaimCode: spaces, lowercase, missing dashes', () => {
  assert.equal(normaliseClaimCode('osp 7k2q 9x4m'), 'OSP-7K2Q-9X4M');
  assert.equal(normaliseClaimCode('7K2Q9X4M'), 'OSP-7K2Q-9X4M');
  assert.equal(normaliseClaimCode('OSP-7K2Q-9X4M'), 'OSP-7K2Q-9X4M');
});

test('isValidClaimCode: daemon alphabet only (no 0/1/I/O; L allowed)', () => {
  assert.equal(isValidClaimCode('OSP-7K2Q-9X4M'), true);
  assert.equal(isValidClaimCode('osp-7k2q-9x4m'), true);
  assert.equal(isValidClaimCode('OSP-7K2Q-9X4I'), false); // I excluded
  assert.equal(isValidClaimCode('OSP-7K2Q-9X4O'), false); // O excluded
  assert.equal(isValidClaimCode('OSP-7K2Q-9X4L'), true); // L allowed (1.6)
  assert.equal(isValidClaimCode('OSP-7K2Q-9X40'), false); // 0 excluded
  assert.equal(isValidClaimCode('OSP-7K2Q-9X41'), false); // 1 excluded
  assert.equal(isValidClaimCode('OSP-7K2Q'), false);
  assert.equal(isValidClaimCode('OSP-7K2Q-9X4M-EXTRA'), false);
});

test('claim alphabet matches Rust CLAIM_CODE_ALPHABET, every char valid', () => {
  const rustPath = path.resolve(
    path.dirname(fileURLToPath(import.meta.url)),
    '../../edge/crates/opensolar-core/src/onboarding.rs'
  );
  const rust = fs.readFileSync(rustPath, 'utf8');
  const m = rust.match(/CLAIM_CODE_ALPHABET: &\[u8\] = b"([0-9A-Z]+)"/);
  assert.ok(m, 'Rust CLAIM_CODE_ALPHABET not found');
  assert.equal(CLAIM_CODE_ALPHABET, m[1]);
  assert.equal(new Set(CLAIM_CODE_ALPHABET).size, CLAIM_CODE_ALPHABET.length);
  // Property: each alphabet char is accepted in every code position,
  // and every other 0-9A-Z char is rejected in every position.
  for (const ch of '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ') {
    const allowed = CLAIM_CODE_ALPHABET.includes(ch);
    for (let pos = 0; pos < 8; pos++) {
      const body = '22222222'.split('');
      body[pos] = ch;
      const code = `OSP-${body.slice(0, 4).join('')}-${body.slice(4).join('')}`;
      assert.equal(isValidClaimCode(code), allowed, `${code} pos ${pos}`);
    }
  }
});

test('tailnetDashboardUrl: MagicDNS preferred, 100.x fallback, else null', () => {
  assert.equal(
    tailnetDashboardUrl({ dnsName: 'opensolarpi.tail.ts.net.', ipAddresses: ['100.64.1.2'] }),
    'http://opensolarpi.tail.ts.net:18081'
  );
  assert.equal(
    tailnetDashboardUrl({ dnsName: null, ipAddresses: ['100.64.1.2'] }),
    'http://100.64.1.2:18081'
  );
  assert.equal(tailnetDashboardUrl({ dnsName: null, ipAddresses: [] }), null);
});

test('normaliseDnsName: strips trailing dot', () => {
  assert.equal(normaliseDnsName('a.b.ts.net.'), 'a.b.ts.net');
  assert.equal(normaliseDnsName(null), null);
});

test('keyExpiryInfo: levels at the 7/30-day boundaries', () => {
  const now = 1_700_000_000;
  assert.equal(keyExpiryInfo(now - 86400, now).level, 'expired');
  assert.equal(keyExpiryInfo(now + 3 * 86400, now).level, 'critical');
  assert.equal(keyExpiryInfo(now + 3 * 86400, now).daysLeft, 3);
  assert.equal(keyExpiryInfo(now + 20 * 86400, now).level, 'warn');
  assert.equal(keyExpiryInfo(now + 100 * 86400, now).level, 'ok');
  assert.equal(keyExpiryInfo(null, now).level, 'ok');
  assert.equal(keyExpiryInfo(null, now).daysLeft, null);
});

test('orderConnectionCandidates: LAN first, tailnet second, no relay fallback', () => {
  const out = orderConnectionCandidates({
    lanHints: ['http://opensolar.local:8080'],
    origin: 'http://192.168.1.42:8080',
    tailscale: { dnsName: 'pi.tail.ts.net', ipAddresses: ['100.64.1.2'] }
  });
  assert.deepEqual(
    out.map((c) => c.kind),
    ['lan', 'lan', 'tailscale', 'tailscale']
  );
  assert.equal(out[2].baseUrl, 'http://pi.tail.ts.net:18081');
  assert.equal(out[3].baseUrl, 'http://100.64.1.2:18081');
});

test('orderConnectionCandidates: no tailnet known keeps LAN-only behaviour', () => {
  const out = orderConnectionCandidates({
    lanHints: ['http://opensolar.local:8080'],
    origin: null,
    tailscale: null
  });
  assert.deepEqual(
    out.map((c) => c.kind),
    ['lan']
  );
});

test('orderConnectionCandidates: dedupes origin == lan hint', () => {
  const out = orderConnectionCandidates({
    lanHints: ['http://opensolar.local:8080'],
    origin: 'http://opensolar.local:8080',
    tailscale: null
  });
  assert.equal(out.length, 1);
});
