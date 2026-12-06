/**
 * Claim handshake client — Phase 1 #4 / #6 (phone side).
 *
 * Contract (see CONTRACT.md — the daemon endpoint does NOT exist yet at the
 * time of writing; this client is built against the agreed shape and the
 * daemon backend agent owns the endpoint):
 *
 *   POST {base}/api/v1/setup/claim
 *   { "claim_code": "OSP-XXXX-XXXX", "phone_device_id": "<uuid>",
 *     "phone_public_key": "ed25519:<base64>"? }
 *   → 200 { "owner_token": "...", "site_id": "...", "site_name": "..." }
 *   → 404 claim unknown · 410 claim expired/used · 429 slow down
 *
 * The claim is single-use and LAN/SoftAP-only by design (plan Phase 1
 * security notes). This client tries each base-URL candidate in turn
 * (mDNS host, then LAN IP — the daemon spec's order), then falls back to mDNS discovery
 * (`discoverLocalPis` from native-bridge) when the QR only carried a name
 * that does not resolve — e.g. the phone is on a different subnet or the
 * `.local` name is not reachable from this network.
 */

import { discoverLocalPis } from '../native-bridge';
import {
  getPhoneDeviceId,
  getPhonePublicKey,
  storeOwnerCredential,
  type StorageTier
} from './secure-store';
import {
  payloadBaseUrlCandidates,
  type OnboardingPayload
} from './payload';

export interface ClaimSuccess {
  siteId: string;
  siteName?: string;
  baseUrl: string;
  /** Where the token ended up — the UI says so honestly. */
  storageTier: StorageTier;
}

export class ClaimError extends Error {
  readonly status?: number;
  readonly code: 'unknown-claim' | 'expired-claim' | 'rate-limited' | 'unreachable' | 'server-error';
  constructor(
    code: ClaimError['code'],
    message: string,
    status?: number
  ) {
    super(message);
    this.name = 'ClaimError';
    this.code = code;
    this.status = status;
  }
}

const CLAIM_PATH = '/api/v1/setup/claim';
const FETCH_TIMEOUT_MS = 8000;

async function postClaim(baseUrl: string, body: Record<string, unknown>): Promise<Response> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), FETCH_TIMEOUT_MS);
  try {
    return await fetch(`${baseUrl.replace(/\/+$/, '')}${CLAIM_PATH}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      signal: ctrl.signal
    });
  } finally {
    clearTimeout(timer);
  }
}

function claimErrorForStatus(status: number): ClaimError {
  if (status === 404) {
    return new ClaimError('unknown-claim', 'That code was not recognised — check the Pi screen for a fresh code', 404);
  }
  if (status === 410) {
    return new ClaimError('expired-claim', 'This code has already been used or expired — the Pi screen shows a fresh one', 410);
  }
  if (status === 429) {
    return new ClaimError('rate-limited', 'Too many attempts — wait a moment and try the fresh code on the Pi screen', 429);
  }
  return new ClaimError('server-error', `The Pi answered with an unexpected status (${status})`, status);
}

/**
 * Run the claim handshake for a parsed QR payload and persist the minted
 * owner credential behind the biometric lock. Returns the paired site.
 *
 * @throws ClaimError — `unreachable` when no candidate Pi answers at all
 *   (phone not on the Pi's network / Pi still booting), the status-coded
 *   variants when the Pi answers but refuses the claim.
 */
export async function claimSite(payload: OnboardingPayload): Promise<ClaimSuccess> {
  const body = {
    claim_code: payload.claimCode,
    phone_device_id: getPhoneDeviceId(),
    phone_public_key: await getPhonePublicKey()
  };
  // Drop the undefined key so the daemon sees exactly the agreed shape.
  if (body.phone_public_key === undefined) delete (body as Record<string, unknown>).phone_public_key;

  const candidates = payloadBaseUrlCandidates(payload);
  let lastError: Error | null = null;

  for (const baseUrl of candidates) {
    let res: Response;
    try {
      res = await postClaim(baseUrl, body);
    } catch (e) {
      lastError = e instanceof Error ? e : new Error(String(e));
      continue;
    }
    if (!res.ok) throw claimErrorForStatus(res.status);
    const data = (await res.json()) as {
      owner_token?: string;
      site_id?: string;
      site_name?: string;
    };
    if (!data.owner_token || !data.site_id) {
      throw new ClaimError('server-error', 'The Pi claimed the site but returned no owner credential');
    }
    const storageTier = await storeOwnerCredential({
      siteId: data.site_id,
      siteName: data.site_name ?? payload.siteId,
      token: data.owner_token,
      baseUrl
    });
    return { siteId: data.site_id, siteName: data.site_name, baseUrl, storageTier };
  }

  // QR carried only an mDNS name (or the IP was stale): try discovery.
  // discoverLocalPis probes opensolar.local / opensolarpi.local via
  // /api/v1/health and returns reachable Pis.
  try {
    const found = await discoverLocalPis();
    const match = found.find((p) => !payload.siteId || p.siteId === payload.siteId) ?? found[0];
    if (match) {
      const res = await postClaim(match.url, body);
      if (!res.ok) throw claimErrorForStatus(res.status);
      const data = (await res.json()) as { owner_token?: string; site_id?: string; site_name?: string };
      if (!data.owner_token || !data.site_id) {
        throw new ClaimError('server-error', 'The Pi claimed the site but returned no owner credential');
      }
      const storageTier = await storeOwnerCredential({
        siteId: data.site_id,
        siteName: data.site_name ?? match.name,
        token: data.owner_token,
        baseUrl: match.url
      });
      return { siteId: data.site_id, siteName: data.site_name, baseUrl: match.url, storageTier };
    }
  } catch (e) {
    if (e instanceof ClaimError) throw e;
    lastError = e instanceof Error ? e : new Error(String(e));
  }

  throw new ClaimError(
    'unreachable',
    lastError
      ? `Could not reach the Pi (${lastError.message}). Check the phone is on the same Wi-Fi as the Pi, or on its setup hotspot.`
      : 'Could not reach the Pi. Check the phone is on the same Wi-Fi as the Pi, or on its setup hotspot.'
  );
}

/**
 * Typed claim-code entry (no-camera fallback, Phase 1 #9): same handshake,
 * driven by a code the user typed from the Pi screen plus the Pi's address.
 * `hostOrIp` is the mDNS name or LAN IP shown under the QR.
 */
export async function claimSiteByCode(params: {
  claimCode: string;
  hostOrIp: string;
  siteId?: string;
}): Promise<ClaimSuccess> {
  const { normalizeClaimCode } = await import('./payload');
  const claimCode = normalizeClaimCode(params.claimCode);
  if (!claimCode) throw new ClaimError('unknown-claim', 'That code does not look right — it is 8 characters, like OSP-ABCD-EFGH');
  const host = params.hostOrIp.trim();
  return claimSite({
    version: 1,
    host: host.includes('.') && !/^\d+\.\d+\.\d+\.\d+$/.test(host) ? host : undefined,
    ip: /^\d+\.\d+\.\d+\.\d+$/.test(host) ? host : undefined,
    siteId: params.siteId ?? '',
    claimCode
  });
}
