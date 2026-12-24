/**
 * Onboarding QR payload — Phase 1 #3 / #6 (phone side).
 *
 * Canonical shape (single source of truth: the daemon's
 * `edge/crates/opensolar-core/src/onboarding.rs`, Phase 1 #3):
 *
 *   http://<lan-ip>:<serving-port>/setup?v=1&host=opensolar.local&ip=<lan-ip>
 *     &site=<site-id>&pub=<ed25519 device key>&claim=OSP-XXXX-XXXX
 *     &exp=<unix-expiry>
 *
 * A plain web link any phone camera can open (the legacy osp://onboard
 * custom scheme scanned as "app not found" with no app installed);
 * this parser still accepts the legacy form for in-app scans of older
 * codes.
 *
 * `host` and `ip` are both optional but at least one must be present.
 * Reach order follows the daemon spec (onboarding.rs): `host` (mDNS) is
 * the primary address and `ip` is the fallback when mDNS does not resolve
 * (notably Android Chrome) — so candidates are tried host-first.
 * `exp` is a unix epoch (seconds). An expired payload is rejected locally
 * before any network call, so a stale screenshot of the Pi screen can never
 * claim a site.
 *
 * This module is pure (no DOM, no Capacitor) so it is unit-testable in Node.
 */

// Alphabet is the daemon's single source of truth
// (edge/crates/opensolar-core/src/onboarding.rs CLAIM_CODE_ALPHABET,
// same set generate_claim_code uses in identity.rs): 2-9 and A-Z except
// I and O. Note L and U ARE allowed, and 0/1 are NOT — plain Crockford
// excludes L/U, this alphabet does not.
export const CLAIM_CODE_ALPHABET = '23456789ABCDEFGHJKLMNPQRSTUVWXYZ';
const CLAIM_CODE_RE = /^OSP-([2-9A-HJ-NP-Z]{4})-([2-9A-HJ-NP-Z]{4})$/;

export interface OnboardingPayload {
  /** Protocol version. Only `1` is understood today. */
  version: 1;
  /** mDNS hostname, e.g. `opensolar.local`. */
  host?: string;
  /** LAN IP of the Pi, e.g. `192.168.1.42`. Preferred over `host` when present. */
  ip?: string;
  /** Site id (daemon `config.site_id`). */
  siteId: string;
  /** Human-readable site name (`name=` param), when the QR carries it. */
  siteName?: string;
  /** Pi Ed25519 device public key (`ed25519:<base64>`). */
  devicePublicKey?: string;
  /** 8-char claim code, canonical `OSP-XXXX-XXXX` form. */
  claimCode: string;
  /** Unix expiry (seconds). Absent = no expiry stated (treat as valid). */
  exp?: number;
  /** Daemon serving port from the link authority (8080 default). */
  port?: number;
}

export type PayloadParseErrorCode =
  | 'not-osp-url'
  | 'wrong-scheme'
  | 'unsupported-version'
  | 'missing-site'
  | 'missing-claim'
  | 'invalid-claim'
  | 'missing-host'
  | 'expired';

export class PayloadParseError extends Error {
  readonly code: PayloadParseErrorCode;
  constructor(code: PayloadParseErrorCode, detail?: string) {
    super(detail ?? code);
    this.name = 'PayloadParseError';
    this.code = code;
  }
}

/**
 * Normalise a user-typed claim code: trim, uppercase, tolerate missing
 * `OSP-` prefix and missing/extra dashes, reject anything outside the
 * Crockford alphabet. Returns the canonical `OSP-XXXX-XXXX` form or null.
 */
export function normalizeClaimCode(raw: string): string | null {
  const compact = raw.trim().toUpperCase().replace(/[^0-9A-Z]/g, '');
  const body = compact.startsWith('OSP') ? compact.slice(3) : compact;
  if (body.length !== 8) return null;
  if ([...body].some((c) => !CLAIM_CODE_ALPHABET.includes(c))) return null;
  return `OSP-${body.slice(0, 4)}-${body.slice(4)}`;
}

export function isValidClaimCode(raw: string): boolean {
  return normalizeClaimCode(raw) !== null;
}

/** Strict check on an already-canonical code (what the QR carries). */
export function isCanonicalClaimCode(raw: string): boolean {
  return CLAIM_CODE_RE.test(raw.trim().toUpperCase());
}

function isValidIpv4(s: string): boolean {
  const parts = s.split('.');
  return (
    parts.length === 4 &&
    parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255 && String(Number(p)) === p)
  );
}

/**
 * Parse an onboarding QR payload: the canonical plain link
 * `http://<ip-or-host>:<port>/setup?...` (any serving port) or the legacy
 * `osp://onboard?...`. `nowSeconds` is injectable for tests (defaults
 * to the current time).
 *
 * @throws PayloadParseError with a machine-readable `code` for UI copy.
 */
export function parseOnboardingPayload(raw: string, nowSeconds?: number): OnboardingPayload {
  const text = raw.trim();
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    throw new PayloadParseError('not-osp-url', 'Not a URL — is that the OpenSolarPi QR code?');
  }
  const isLegacy = url.protocol === 'osp:' && url.hostname.toLowerCase() === 'onboard';
  const isSetupLink =
    url.protocol === 'http:' && url.port !== '' && url.pathname === '/setup';
  if (!isLegacy && !isSetupLink) {
    throw new PayloadParseError(
      url.protocol === 'osp:' || url.protocol === 'http:' ? 'not-osp-url' : 'wrong-scheme',
      'Not an OpenSolarPi setup code (expected an http://…:<port>/setup link)'
    );
  }
  const q = url.searchParams;
  const version = q.get('v');
  if (version !== '1') {
    throw new PayloadParseError(
      'unsupported-version',
      version === null
        ? 'Onboarding code has no version — update the Pi or the app'
        : `Onboarding code version ${version} is newer than this app understands — update the app`
    );
  }
  const siteId = q.get('site');
  if (!siteId) throw new PayloadParseError('missing-site', 'Onboarding code has no site id');
  const claimRaw = q.get('claim');
  if (!claimRaw) throw new PayloadParseError('missing-claim', 'Onboarding code has no claim code');
  const claimCode = normalizeClaimCode(claimRaw);
  if (!claimCode) {
    throw new PayloadParseError('invalid-claim', 'Onboarding code has a malformed claim code');
  }
  const host = q.get('host') ?? undefined;
  const ip = q.get('ip') ?? undefined;
  if (!host && !ip) {
    throw new PayloadParseError(
      'missing-host',
      'Onboarding code has neither an address nor a Pi name — the app will try discovery instead'
    );
  }
  if (ip && !isValidIpv4(ip)) {
    throw new PayloadParseError('not-osp-url', `Onboarding code carries an invalid IP address: ${ip}`);
  }
  const expRaw = q.get('exp');
  let exp: number | undefined;
  if (expRaw !== null) {
    exp = Number(expRaw);
    if (!Number.isFinite(exp) || exp <= 0) {
      throw new PayloadParseError('not-osp-url', 'Onboarding code has a malformed expiry');
    }
  }
  const now = nowSeconds ?? Math.floor(Date.now() / 1000);
  if (exp !== undefined && exp <= now) {
    throw new PayloadParseError('expired', 'This code has expired — the Pi screen shows a fresh one');
  }
  return {
    version: 1,
    host,
    ip,
    siteId,
    siteName: q.get('name') ?? undefined,
    devicePublicKey: q.get('pub') ?? undefined,
    claimCode,
    exp,
    port: Number(url.port) || Number(q.get('port')) || 8080
  };
}

/** Preferred base URL for daemon API calls: mDNS host first, LAN IP fallback (daemon spec). */
export function payloadBaseUrl(payload: OnboardingPayload, port = payload.port ?? 8080): string {
  if (payload.host) return `http://${payload.host}:${port}`;
  return `http://${payload.ip}:${port}`;
}

/** Candidate base URLs to try in order (mDNS host, then LAN IP). */
export function payloadBaseUrlCandidates(
  payload: OnboardingPayload,
  port = payload.port ?? 8080
): string[] {
  const out: string[] = [];
  if (payload.host) out.push(`http://${payload.host}:${port}`);
  if (payload.ip) out.push(`http://${payload.ip}:${port}`);
  return out;
}
