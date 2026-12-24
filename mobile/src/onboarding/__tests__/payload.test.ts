import { describe, it, expect } from 'vitest';
import {
  parseOnboardingPayload,
  normalizeClaimCode,
  isValidClaimCode,
  isCanonicalClaimCode,
  payloadBaseUrl,
  payloadBaseUrlCandidates,
  PayloadParseError
} from '../payload';

const NOW = 1_795_000_000; // fixed "now" for expiry tests
const GOOD =
  'http://192.168.1.42:8080/setup?v=1&host=opensolar.local&ip=192.168.1.42&site=site-1&name=Home&pub=ed25519:AAA&claim=OSP-ABCD-EFGH&exp=1795003600';
const LEGACY_GOOD =
  'osp://onboard?v=1&host=opensolar.local&ip=192.168.1.42&site=site-1&name=Home&pub=ed25519:AAA&claim=OSP-ABCD-EFGH&exp=1795003600';

describe('parseOnboardingPayload', () => {
  it('parses the full canonical payload', () => {
    const p = parseOnboardingPayload(GOOD, NOW);
    expect(p).toEqual({
      version: 1,
      host: 'opensolar.local',
      ip: '192.168.1.42',
      siteId: 'site-1',
      siteName: 'Home',
      devicePublicKey: 'ed25519:AAA',
      claimCode: 'OSP-ABCD-EFGH',
      exp: 1795003600,
      port: 8080
    });
  });

  it('still accepts the legacy osp:// form', () => {
    expect(parseOnboardingPayload(LEGACY_GOOD, NOW)).toEqual(
      parseOnboardingPayload(GOOD, NOW)
    );
  });

  it('accepts a non-default serving port and uses it for base URLs', () => {
    const p = parseOnboardingPayload(
      GOOD.replace(':8080/', ':18081/') + '&port=18081',
      NOW
    );
    expect(p.port).toBe(18081);
    expect(payloadBaseUrl(p)).toBe('http://opensolar.local:18081');
    expect(payloadBaseUrlCandidates(p)).toEqual([
      'http://opensolar.local:18081',
      'http://192.168.1.42:18081'
    ]);
  });

  it('accepts a host-only payload (mDNS fallback path)', () => {
    const p = parseOnboardingPayload(
      'osp://onboard?v=1&host=opensolar.local&site=s1&claim=OSP-ABCD-EFGH',
      NOW
    );
    expect(p.ip).toBeUndefined();
    expect(p.host).toBe('opensolar.local');
    expect(payloadBaseUrl(p)).toBe('http://opensolar.local:8080');
  });

  it('accepts an ip-only payload', () => {
    const p = parseOnboardingPayload(
      'osp://onboard?v=1&ip=10.0.0.5&site=s1&claim=osp-abcd-efgh',
      NOW
    );
    expect(p.claimCode).toBe('OSP-ABCD-EFGH');
    expect(payloadBaseUrl(p)).toBe('http://10.0.0.5:8080');
    expect(payloadBaseUrlCandidates(p)).toEqual(['http://10.0.0.5:8080']);
  });

  it('tries the mDNS host first, LAN IP second (daemon spec order)', () => {
    const p = parseOnboardingPayload(GOOD, NOW);
    expect(payloadBaseUrl(p)).toBe('http://opensolar.local:8080');
    expect(payloadBaseUrlCandidates(p)).toEqual([
      'http://opensolar.local:8080',
      'http://192.168.1.42:8080'
    ]);
  });

  it('rejects non-osp URLs', () => {
    expect(() => parseOnboardingPayload('https://example.com/x', NOW)).toThrowError(PayloadParseError);
    try {
      parseOnboardingPayload('https://example.com/x', NOW);
    } catch (e) {
      expect((e as PayloadParseError).code).toBe('wrong-scheme');
    }
  });

  it('rejects garbage', () => {
    expect(() => parseOnboardingPayload('not a url at all', NOW)).toThrowError(PayloadParseError);
  });

  it('rejects an unsupported version', () => {
    try {
      parseOnboardingPayload('osp://onboard?v=2&site=s1&claim=OSP-ABCD-EFGH&host=h.local', NOW);
      expect.unreachable();
    } catch (e) {
      expect((e as PayloadParseError).code).toBe('unsupported-version');
    }
  });

  it('rejects a missing version', () => {
    try {
      parseOnboardingPayload('osp://onboard?site=s1&claim=OSP-ABCD-EFGH&host=h.local', NOW);
      expect.unreachable();
    } catch (e) {
      expect((e as PayloadParseError).code).toBe('unsupported-version');
    }
  });

  it('rejects missing site / claim / host', () => {
    for (const [url, code] of [
      ['osp://onboard?v=1&claim=OSP-ABCD-EFGH&host=h.local', 'missing-site'],
      ['osp://onboard?v=1&site=s1&host=h.local', 'missing-claim'],
      ['osp://onboard?v=1&site=s1&claim=OSP-ABCD-EFGH', 'missing-host']
    ] as const) {
      try {
        parseOnboardingPayload(url, NOW);
        expect.unreachable();
      } catch (e) {
        expect((e as PayloadParseError).code).toBe(code);
      }
    }
  });

  it('rejects a malformed claim code (I is not in the Crockford alphabet)', () => {
    try {
      parseOnboardingPayload('osp://onboard?v=1&site=s1&claim=OSP-ABCD-EFGI&host=h.local', NOW);
      expect.unreachable();
    } catch (e) {
      expect((e as PayloadParseError).code).toBe('invalid-claim');
    }
  });

  it('rejects an expired payload before any network call', () => {
    try {
      parseOnboardingPayload(GOOD, 1_795_003_601);
      expect.unreachable();
    } catch (e) {
      expect((e as PayloadParseError).code).toBe('expired');
    }
  });

  it('rejects an invalid IP', () => {
    expect(() =>
      parseOnboardingPayload('osp://onboard?v=1&ip=999.1.1.1&site=s1&claim=OSP-ABCD-EFGH', NOW)
    ).toThrowError(PayloadParseError);
  });
});

describe('claim-code validation', () => {
  it('normalises typed codes: case, missing prefix, missing dashes', () => {
    expect(normalizeClaimCode('OSP-ABCD-EFGH')).toBe('OSP-ABCD-EFGH');
    expect(normalizeClaimCode('osp-abcd-efgh')).toBe('OSP-ABCD-EFGH');
    expect(normalizeClaimCode('abcdefgh')).toBe('OSP-ABCD-EFGH');
    expect(normalizeClaimCode('  ABCD EFGH ')).toBe('OSP-ABCD-EFGH');
    // L and U are allowed in the daemon alphabet; digits are 2-9 only (no 0/1).
    expect(normalizeClaimCode('OSP-LU23-4567')).toBe('OSP-LU23-4567');
  });

  it('rejects daemon-alphabet-excluded letters (I, O, 0, 1) and wrong lengths', () => {
    expect(normalizeClaimCode('OSP-ABCD-EFGI')).toBeNull(); // I excluded
    expect(normalizeClaimCode('OSP-ABCD-EFGO')).toBeNull(); // O excluded
    expect(normalizeClaimCode('OSP-ABCD-EFG0')).toBeNull(); // 0 excluded
    expect(normalizeClaimCode('OSP-ABCD-EFG1')).toBeNull(); // 1 excluded
    expect(normalizeClaimCode('OSP-ABC-EFGH')).toBeNull(); // too short
    expect(normalizeClaimCode('OSP-ABCD-EFGHJ')).toBeNull(); // too long
    expect(normalizeClaimCode('')).toBeNull();
  });

  it('isValidClaimCode agrees with normalize', () => {
    expect(isValidClaimCode('abcdefgh')).toBe(true);
    expect(isValidClaimCode('OSP-ABCD-EFGI')).toBe(false);
  });

  it('isCanonicalClaimCode requires the strict OSP-XXXX-XXXX form', () => {
    expect(isCanonicalClaimCode('OSP-ABCD-EFGH')).toBe(true);
    expect(isCanonicalClaimCode('abcdefgh')).toBe(false);
    expect(isCanonicalClaimCode('OSP-ABCD-EFGI')).toBe(false);
  });
});
