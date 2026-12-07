/**
 * Phase 2 detection client — STUB (Phase 1 #7 wizard shell only).
 *
 * The wizard UI calls these functions for its detect-inverter / detect-
 * battery / generator steps, but the detection engine itself is Phase 2
 * (plan items #10–#11) and does NOT exist yet. This module defines the
 * small typed contract the wizard is built against so Phase 2 only has to
 * fill in the endpoint — the wizard, its steps and its tests do not change.
 *
 * TODO(phase2): implement the daemon endpoints below and replace
 * `callDetectionEndpoint`'s not-implemented branch with the real fetch.
 * Expected contract (to be confirmed by the Phase 2 agent):
 *
 *   POST {base}/api/v1/setup/detect
 *   { "kind": "inverter" | "battery" | "generator" }
 *   → 200 { "kind": "...", "status": "found" | "none" | "multiple",
 *           "candidates": [{ "profile": "ruixu_rx12k_saj_h2",
 *                            "label": "RUiXU RX-12K", "confidence": 0.97,
 *                            "transport": "modbus-tcp", "address": "192.168.1.10:502" }] }
 *   → 404 while the endpoint does not exist yet (wizard treats as
 *     "detection not available yet" and lets the user continue manually).
 */

export type DetectionKind = 'inverter' | 'battery' | 'generator';

export interface DetectionCandidate {
  profile: string;
  label: string;
  confidence: number;
  transport: string;
  address?: string;
}

export type DetectionStatus = 'found' | 'multiple' | 'none' | 'not-available';

export interface DetectionResult {
  kind: DetectionKind;
  status: DetectionStatus;
  candidates: DetectionCandidate[];
  /** Present when status is `not-available`: why detection could not run. */
  detail?: string;
}

export const DETECTION_ENDPOINT = '/api/v1/setup/detect';

export class DetectionNotAvailableError extends Error {
  constructor(detail: string) {
    super(detail);
    this.name = 'DetectionNotAvailableError';
  }
}

/**
 * TODO(phase2): wire this to the real endpoint. Today it probes the
 * endpoint once; a 404 (or any network failure, since the daemon may be an
 * older build) resolves to `not-available` instead of throwing, so the
 * wizard stays navigable end-to-end before Phase 2 lands.
 */
export async function detectDevices(
  baseUrl: string,
  kind: DetectionKind,
  timeoutMs = 30000
): Promise<DetectionResult> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(`${baseUrl.replace(/\/+$/, '')}${DETECTION_ENDPOINT}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ kind }),
      signal: ctrl.signal
    });
    if (res.status === 404) {
      return {
        kind,
        status: 'not-available',
        candidates: [],
        detail:
          'Device detection is not in this Pi build yet (Phase 2). You can continue and add devices manually for now.'
      };
    }
    if (!res.ok) {
      return {
        kind,
        status: 'not-available',
        candidates: [],
        detail: `Detection answered with status ${res.status} — try again, or continue manually.`
      };
    }
    const data = (await res.json()) as {
      status?: string;
      candidates?: DetectionCandidate[];
      detail?: string;
    };
    const status = data.status as DetectionStatus;
    if (status !== 'found' && status !== 'multiple' && status !== 'none') {
      return { kind, status: 'not-available', candidates: [], detail: 'Detection returned an unexpected answer.' };
    }
    return { kind, status, candidates: data.candidates ?? [], detail: data.detail };
  } catch {
    return {
      kind,
      status: 'not-available',
      candidates: [],
      detail: 'Could not reach the Pi to run detection — check the connection and try again.'
    };
  } finally {
    clearTimeout(timer);
  }
}

/** A detection step is blocking only when it actually found something to confirm. */
export function detectionNeedsConfirmation(result: DetectionResult): boolean {
  return result.status === 'found' || result.status === 'multiple';
}
