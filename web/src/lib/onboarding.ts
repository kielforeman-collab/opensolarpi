/**
 * Phase 1 first-boot QR pairing + Phase 1b Tailscale — pure helpers.
 *
 * Single source of truth for the onboarding payload shape (plan §Phase 1 #3):
 *   http://<lan-ip>:<serving-port>/setup?v=1&host=opensolar.local&ip=<lan-ip>
 *     &site=<site-id>&pub=<ed25519 device key>&claim=OSP-XXXX-XXXX
 *     &exp=<unix-expiry>
 * A plain web link any phone camera can open (the legacy osp://onboard
 * custom scheme scanned as "app not found" with no app installed);
 * the parser still accepts the legacy form.
 *
 * This module is deliberately dependency-free and DOM-free so it can be
 * unit-tested with plain node (see web/tests/). It never touches the
 * network; api.ts owns the fetch calls against the daemon contract.
 */

// ---------------------------------------------------------------------------
// Onboarding payload (plain setup link; legacy osp://onboard accepted)
// ---------------------------------------------------------------------------

export interface OnboardingPayload {
  version: string;
  host: string | null;
  ip: string | null;
  site: string | null;
  pub: string | null;
  claim: string | null;
  exp: number | null;
  /** Daemon serving port from the link authority (8080 default). */
  port?: number;
}

/** Parse an onboarding payload: the canonical plain link
 *  `http://<ip-or-host>:<port>/setup?...` (any serving port) or the legacy
 *  `osp://onboard?...`. Returns null when the text is not an onboarding
 *  payload at all (so callers can fall back to treating the scan as a
 *  bare claim code or a Tailscale login URL). */
export function parseOnboardingPayload(text: string): OnboardingPayload | null {
  const trimmed = text.trim();
  const lower = trimmed.toLowerCase();
  const isLegacy = lower.startsWith('osp://onboard');
  const isSetupLink = /^http:\/\/[^/?#]+:\d{1,5}\/setup(?:[?#]|$)/.test(lower);
  if (!isLegacy && !isSetupLink) return null;
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return null;
  }
  const q = url.searchParams;
  const expRaw = q.get('exp');
  const exp = expRaw !== null && /^\d+$/.test(expRaw) ? Number(expRaw) : null;
  return {
    version: q.get('v') ?? '1',
    host: q.get('host'),
    ip: q.get('ip'),
    site: q.get('site'),
    pub: q.get('pub'),
    claim: q.get('claim') ? normaliseClaimCode(q.get('claim')!) : null,
    exp,
    port: Number(url.port) || Number(q.get('port')) || 8080
  };
}

/** Build the plain setup link from its fields (used by tests and by
 *  the demo/preview path; the Pi itself renders the real QR server-side).
 *  Authority is the LAN IP when known, else the mDNS host — same rule
 *  as the daemon's OnboardingPayload::to_uri. */
export function buildOnboardingPayload(p: OnboardingPayload): string {
  const q = new URLSearchParams();
  q.set('v', p.version || '1');
  if (p.host) q.set('host', p.host);
  if (p.ip) q.set('ip', p.ip);
  if (p.site) q.set('site', p.site);
  if (p.pub) q.set('pub', p.pub);
  if (p.claim) q.set('claim', p.claim);
  if (p.exp !== null) q.set('exp', String(p.exp));
  const authority = p.ip || p.host || 'opensolar.local';
  const port = p.port && p.port !== 8080 ? p.port : 8080;
  if (port !== 8080) q.set('port', String(port));
  return `http://${authority}:${port}/setup?${q.toString()}`;
}

/** True when the payload's expiry (unix seconds) has passed. Null expiry
 *  means "no expiry advertised" — treated as not expired. */
export function isPayloadExpired(p: OnboardingPayload, nowUnix = Math.floor(Date.now() / 1000)): boolean {
  return p.exp !== null && p.exp <= nowUnix;
}

// ---------------------------------------------------------------------------
// Claim codes: OSP-XXXX-XXXX. Alphabet per daemon onboarding.rs
// CLAIM_CODE_ALPHABET (no 0/1, no I/O; L IS allowed). The web test suite
// reads the Rust constant and asserts this string matches it exactly.
// ---------------------------------------------------------------------------

export const CLAIM_CODE_ALPHABET = '23456789ABCDEFGHJKLMNPQRSTUVWXYZ';

const CROCKFORD_GROUP = '[2-9A-HJ-NP-Z]{4}';

/** Normalise user input / scanned text to canonical `OSP-XXXX-XXXX` form. */
export function normaliseClaimCode(raw: string): string {
  const cleaned = raw.trim().toUpperCase().replace(/[\s-]/g, '');
  const body = cleaned.startsWith('OSP') ? cleaned.slice(3) : cleaned;
  if (body.length !== 8) return raw.trim().toUpperCase();
  return `OSP-${body.slice(0, 4)}-${body.slice(4)}`;
}

/** Strict shape check for a canonical claim code. */
export function isValidClaimCode(raw: string): boolean {
  return new RegExp(`^OSP-${CROCKFORD_GROUP}-${CROCKFORD_GROUP}$`).test(
    raw.trim().toUpperCase()
  );
}

// ---------------------------------------------------------------------------
// Tailscale tailnet URLs (Phase 1b #4) — v1 is plain HTTP over the tailnet:
// http://<pi>.<tailnet>.ts.net:18081 — the WireGuard tunnel is the
// encryption. https://<host>.<tailnet>.ts.net (tailscale serve) is a
// follow-up, not v1.
// ---------------------------------------------------------------------------

export interface TailnetInfo {
  /** MagicDNS name, e.g. `opensolarpi.tailnet.ts.net` (trailing dot stripped). */
  dnsName: string | null;
  /** Tailnet IPs, e.g. `100.x.y.z`. */
  ipAddresses: string[];
  /** Tailnet name, e.g. `user@gmail.com` / tailnet domain, when known. */
  tailnet?: string | null;
}

export function normaliseDnsName(dns: string | null | undefined): string | null {
  if (!dns) return null;
  const cleaned = dns.trim().replace(/\.$/, '');
  return cleaned.length > 0 ? cleaned : null;
}

/** The dashboard URL to show on the post-join screen. Prefers MagicDNS,
 *  falls back to the first 100.x address. Returns null when neither is known. */
export function tailnetDashboardUrl(t: TailnetInfo): string | null {
  const dns = normaliseDnsName(t.dnsName);
  if (dns) return `http://${dns}:18081`;
  const ip = (t.ipAddresses ?? []).find((a) => a.startsWith('100.'));
  if (ip) return `http://${ip}:18081`;
  return null;
}

/** Follow-up (NOT v1): https URL once `tailscale serve --bg --https=443`
 *  is enabled. Kept here so the wizard can advertise it when the daemon
 *  reports it, without the v1 flow depending on it. */
export function tailnetHttpsUrl(t: TailnetInfo): string | null {
  const dns = normaliseDnsName(t.dnsName);
  return dns ? `https://${dns}` : null;
}

/** Tailscale admin console deep link for the "Disable key expiry" step
 *  (Admin Console → Machines → this Pi → Disable key expiry). */
export const TAILSCALE_ADMIN_MACHINES_URL = 'https://login.tailscale.com/admin/machines';

/** Store deep links for the phone-side Tailscale app (Phase 1b #4). */
export const TAILSCALE_APP_LINKS = {
  ios: 'https://apps.apple.com/app/tailscale/id1470499037',
  android: 'https://play.google.com/store/apps/details?id=com.tailscale.ipn',
  download: 'https://tailscale.com/download'
} as const;

// ---------------------------------------------------------------------------
// Node-key expiry (Phase 1b #6): default 180 days; the Pi drops off the
// tailnet until re-authenticated. Surface warnings from the status endpoint.
// ---------------------------------------------------------------------------

export type KeyExpiryLevel = 'ok' | 'warn' | 'critical' | 'expired';

export function keyExpiryInfo(
  expiresAtUnix: number | null | undefined,
  nowUnix = Math.floor(Date.now() / 1000)
): { level: KeyExpiryLevel; daysLeft: number | null; message: string } {
  if (expiresAtUnix === null || expiresAtUnix === undefined) {
    return {
      level: 'ok',
      daysLeft: null,
      message: 'Key expiry unknown — check the Tailscale admin console.'
    };
  }
  const daysLeft = Math.floor((expiresAtUnix - nowUnix) / 86400);
  if (daysLeft < 0) {
    return {
      level: 'expired',
      daysLeft,
      message: 'This Pi’s Tailscale key has expired — it is off the tailnet until you re-authenticate it.'
    };
  }
  if (daysLeft <= 7) {
    return {
      level: 'critical',
      daysLeft,
      message: `Tailscale key expires in ${daysLeft} day${daysLeft === 1 ? '' : 's'} — re-authenticate the Pi soon or it will drop off your tailnet.`
    };
  }
  if (daysLeft <= 30) {
    return {
      level: 'warn',
      daysLeft,
      message: `Tailscale key expires in ${daysLeft} days. Disable key expiry in the admin console to stop this recurring.`
    };
  }
  return {
    level: 'ok',
    daysLeft,
    message: `Tailscale key valid for ${daysLeft} more days.`
  };
}

// ---------------------------------------------------------------------------
// Connection failover ordering (Phase 1b #5).
// Order is deliberate: LAN first (zero-latency, works offline), then the
// tailnet candidate (direct WireGuard when away from home). The relay leg
// is gone (Phase 1c) — there is no third fallback.
// The tailnet candidate must never outrank a reachable LAN.
// ---------------------------------------------------------------------------

export type CandidateKind = 'lan' | 'tailscale';

export interface ConnectionCandidate {
  kind: CandidateKind;
  baseUrl: string;
  label: string;
}

export function orderConnectionCandidates(opts: {
  lanHints: string[];
  origin?: string | null;
  tailscale?: TailnetInfo | null;
}): ConnectionCandidate[] {
  const out: ConnectionCandidate[] = [];
  const seen = new Set<string>();
  const push = (kind: CandidateKind, baseUrl: string, label: string) => {
    const key = `${kind}:${baseUrl.replace(/\/+$/, '')}`;
    if (!baseUrl || seen.has(key)) return;
    seen.add(key);
    out.push({ kind, baseUrl: baseUrl.replace(/\/+$/, ''), label });
  };

  for (const hint of opts.lanHints ?? []) push('lan', hint, 'LAN');
  if (opts.origin) push('lan', opts.origin, 'This origin');

  // Tailnet: MagicDNS first, then the 100.x IP. Plain HTTP on :18081 for v1.
  if (opts.tailscale) {
    const url = tailnetDashboardUrl(opts.tailscale);
    if (url) push('tailscale', url, 'Tailscale (MagicDNS)');
    const ip = (opts.tailscale.ipAddresses ?? []).find((a) => a.startsWith('100.'));
    if (ip) push('tailscale', `http://${ip}:18081`, 'Tailscale (100.x IP)');
  }
  return out;
}
