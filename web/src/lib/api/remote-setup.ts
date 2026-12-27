// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  ClaimRequest,
  ClaimResponse,
  DetectionConfirmResponse,
  DetectionScanStatus,
  PairedDeviceInfo,
  ProfileVerificationRecord,
  RemoteStatusResponse,
  SetupStateResponse,
  TailscaleLoginStatus,
} from '../types';

export async function fetchRemoteStatus(): Promise<RemoteStatusResponse> {
  const res = await apiFetch('/api/v1/remote/status');
  if (!res.ok) throw new Error(`Remote status HTTP ${res.status}`);
  return res.json();
}

export async function rotateClaimCode(): Promise<{
  claim_code: string;
  pairing_qr_svg: string;
}> {
  const res = await apiFetch('/api/v1/remote/pairing/rotate', { method: 'POST' });
  if (!res.ok) throw new Error(`Rotate claim code HTTP ${res.status}`);
  return res.json();
}

export async function connectTailscale(params: {
  auth_key: string;
  login_server?: string;
}): Promise<{ ok: boolean; message: string; command_hint?: string }> {
  const res = await apiFetch('/api/v1/remote/tailscale/connect', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  return res.json();
}

// --- Phase 1 first-boot QR pairing + Phase 1b interactive Tailscale login ---
//
// These endpoints are the daemon agent's contract (see types.ts). Until the
// daemon lands them, callers must tolerate 404/501 — fetchSetupState falls
// back to GET /api/v1/remote/status so the first-run screen still renders.

export async function fetchSetupState(): Promise<SetupStateResponse> {
  const res = await apiFetch('/api/v1/setup/state');
  if (res.ok) {
    const state: SetupStateResponse = await res.json();
    // The setup-state endpoint carries the claim code + onboarding URI
    // but no QR SVG; the first-run screen renders `pairing_qr_svg`, so
    // fetch the daemon-rendered onboarding QR (public while unclaimed)
    // and attach it. A failure here leaves the placeholder, not a crash.
    if (!state.claimed) {
      try {
        const qr = await apiFetch('/api/v1/setup/onboarding-qr.svg');
        if (qr.ok) state.pairing_qr_svg = await qr.text();
      } catch {
        // leave pairing_qr_svg as-is (null)
      }
    }
    return state;
  }
  // Daemon predates the endpoint: derive the same shape from remote status.
  // `claimed` is unknown there, so treat "remote status answers" as the
  // fallback signal and let the caller decide (setup screen shows the QR +
  // claim code and polls; a claimed Pi redirects away once the real
  // endpoint answers claimed:true).
  const remote = await fetchRemoteStatus();
  return {
    claimed: false,
    site_id: '',
    site_name: '',
    claim_code: remote.claim_code || null,
    claim_expires_at_unix: null,
    pairing_qr_svg: remote.pairing_qr_svg || null,
    host: remote.lan_hint ?? null,
    lan_ip: null,
    softap_active: false,
    onboarding_payload: null
  };
}

/** Paired devices for Settings → Security (authenticated). */
export async function fetchPairedDevices(): Promise<PairedDeviceInfo[]> {
  const res = await apiFetch('/api/v1/setup/devices');
  if (!res.ok) throw new Error(`Paired devices HTTP ${res.status}`);
  return res.json();
}

export async function revokePairedDevice(id: string): Promise<void> {
  const res = await apiFetch(`/api/v1/setup/devices/${encodeURIComponent(id)}`, {
    method: 'DELETE'
  });
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error || `Revoke device HTTP ${res.status}`);
  }
}

export async function claimOnboard(req: ClaimRequest): Promise<ClaimResponse> {
  const res = await apiFetch('/api/v1/setup/claim', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      claim_code: req.claim_code,
      device_public_key: req.device_public_key ?? null,
      device_name: req.device_name ?? null
    })
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    return {
      ok: false,
      claimed: false,
      site_id: '',
      error: body.error || `Claim HTTP ${res.status}`
    };
  }
  return body as ClaimResponse;
}

/** Start the interactive Tailscale login: daemon runs `tailscale up`
 *  (no auth key) in the background and returns the login URL to render
 *  as a QR. The process must stay alive until approval — poll the status. */
export async function startTailscaleLogin(): Promise<{
  ok: boolean;
  login_url: string | null;
  expires_at_unix: number | null;
  error?: string;
}> {
  const res = await apiFetch('/api/v1/remote/tailscale/login/start', { method: 'POST' });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    return {
      ok: false,
      login_url: null,
      expires_at_unix: null,
      error: body.error || `Tailscale login start HTTP ${res.status}`
    };
  }
  return body;
}

/** Pollable interactive-login status (states + tailnet IP/MagicDNS +
 *  key-expiry info). */
export async function fetchTailscaleLoginStatus(): Promise<TailscaleLoginStatus> {
  const res = await apiFetch('/api/v1/remote/tailscale/login/status');
  if (!res.ok) throw new Error(`Tailscale login status HTTP ${res.status}`);
  return res.json();
}

/**
 * Phase 2 device-detection client — the real engine contract:
 * POST /api/v1/detection/scan {} → { scan_id }
 * GET  /api/v1/detection/scan/{id} → { status, candidates }
 * POST /api/v1/detection/confirm { scan_id, candidate_index } → 201
 *   { device, map_verified, ags_prefill } (Phase 3 #19/#18: the scan
 *   match IS the per-device map verification; ags_prefill is present
 *   only when the profile declares a generator dry-contact register)
 * GET  /api/v1/detection/verifications → { verifications } (Phase 3 #19)
 *
 * The engine is built by a parallel stream: until it lands, the daemon
 * answers 404 and the client throws DetectionNotAvailableError so the
 * wizard can show the honest "engine not on this daemon yet" state plus
 * the manual add path — never fake candidates.
 */
export class DetectionNotAvailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DetectionNotAvailableError';
  }
}

function detectionHttpError(status: number, body: any, what: string): Error {
  if (status === 404 || status === 501) {
    return new DetectionNotAvailableError(
      `Detection engine not available on this daemon (HTTP ${status}) — the Phase 2 engine is not installed yet.`
    );
  }
  return new Error(body?.error || body?.message || `${what} HTTP ${status}`);
}

export async function startDetectionScan(): Promise<{ scan_id: string }> {
  const res = await apiFetch('/api/v1/detection/scan', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({})
  });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection scan');
  }
  const body = await res.json();
  if (!body?.scan_id) throw new Error('Detection scan answered without a scan_id.');
  return { scan_id: body.scan_id };
}

export async function fetchDetectionScan(scanId: string): Promise<DetectionScanStatus> {
  const res = await apiFetch(`/api/v1/detection/scan/${encodeURIComponent(scanId)}`);
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection scan status');
  }
  const body = await res.json();
  return {
    status: body.status,
    candidates: Array.isArray(body.candidates) ? body.candidates : [],
    error: body.error ?? null,
    message: body.message ?? null
  };
}

/** Poll GET /api/v1/detection/scan/{id} until the scan is done/failed.
 *  Calls onUpdate with every polled status so the UI can show progress.
 *  Throws on timeout (default 120 s) or on a fetch error. */
export async function pollDetectionScan(
  scanId: string,
  opts: {
    intervalMs?: number;
    timeoutMs?: number;
    onUpdate?: (status: DetectionScanStatus) => void;
  } = {}
): Promise<DetectionScanStatus> {
  const intervalMs = opts.intervalMs ?? 1000;
  const timeoutMs = opts.timeoutMs ?? 120_000;
  const started = Date.now();
  for (;;) {
    const status = await fetchDetectionScan(scanId);
    opts.onUpdate?.(status);
    if (status.status === 'done' || status.status === 'failed') return status;
    if (Date.now() - started > timeoutMs) {
      throw new Error(
        `Detection scan timed out after ${Math.round(timeoutMs / 1000)} s — the scan may still be running on the daemon.`
      );
    }
    await new Promise((r) => setTimeout(r, intervalMs));
  }
}

/** Confirm one ranked candidate: POST /api/v1/detection/confirm.
 *  Returns the created device plus its live-scan verification row and
 *  the AGS dry-contact pre-fill (Phase 3 #19/#18). */
export async function confirmDetectionCandidate(
  scanId: string,
  candidateIndex: number
): Promise<import('../types').DetectionConfirmResponse> {
  const res = await apiFetch('/api/v1/detection/confirm', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ scan_id: scanId, candidate_index: candidateIndex })
  });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection confirm');
  }
  return res.json();
}

/** Live-scan map verifications (GET /api/v1/detection/verifications,
 *  Phase 3 #19): one row per scan-verified device. */
export async function fetchProfileVerifications(): Promise<
  import('../types').ProfileVerificationRecord[]
> {
  const res = await apiFetch('/api/v1/detection/verifications');
  if (!res.ok) throw new Error(`Profile verifications HTTP ${res.status}`);
  const body = await res.json();
  return Array.isArray(body.verifications) ? body.verifications : [];
}

/** Connect to the live 1-2s WebSocket telemetry stream (uses the active LAN or tailnet connection). */
