/**
 * Phase 2 detection client — wired to the real engine (plan items #10–#11).
 *
 * Contract (daemon `edge/crates/opensolar-api/src/detection.rs`):
 *
 *   POST {base}/api/v1/detection/scan {}
 *   → 202 { "scan_id": "..." } (scan runs async; probes serial ports ×
 *     bauds × profiles × unit IDs plus Modbus TCP hosts)
 *   GET {base}/api/v1/detection/scan/{id}
 *   → { "status": "running"|"done"|"failed", "candidates": [{
 *       "port", "profile_id", "kind", "baud", "unit_id",
 *       "confidence": 0..1, "evidence": [...], "transport": ... }],
 *       "error"?: "..." }
 *   POST {base}/api/v1/detection/confirm { "scan_id", "candidate_index" }
 *   → 201 with the created device (the only step that writes config).
 *
 * Each wizard step runs a full bus scan and shows every candidate the
 * engine found, best first — same as the web wizard. The `kind` argument
 * only labels the step; the engine has no per-kind scan. A 404/501 on
 * scan start (daemon predates the engine) resolves to `not-available`
 * instead of throwing, so the wizard stays navigable end-to-end.
 *
 * Pick-and-confirm UI is not wired yet: `detectDevices` returns the
 * `scanId` and the full candidate list in confirm order, and
 * `confirmDetectionCandidate` persists the pick. The wizard shows the
 * candidates and records the step; confirming from the phone UI is the
 * remaining piece (web wizard already does it).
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
  /** Scan id for `confirmDetectionCandidate`; null when no scan ran. */
  scanId?: string | null;
}

export const DETECTION_ENDPOINT = '/api/v1/detection/scan';

export class DetectionNotAvailableError extends Error {
  constructor(detail: string) {
    super(detail);
    this.name = 'DetectionNotAvailableError';
  }
}

interface EngineCandidate {
  port?: string;
  profile_id?: string;
  kind?: string;
  baud?: number;
  unit_id?: number;
  confidence?: number;
  evidence?: string[];
  transport?: string;
}

function mapCandidate(c: EngineCandidate): DetectionCandidate {
  const profile = c.profile_id ?? 'unknown';
  return {
    profile,
    label: profile,
    confidence: typeof c.confidence === 'number' ? c.confidence : 0,
    transport: c.transport ?? 'unknown',
    address: c.port
  };
}

function notAvailable(kind: DetectionKind, detail: string): DetectionResult {
  return { kind, status: 'not-available', candidates: [], detail, scanId: null };
}

export async function detectDevices(
  baseUrl: string,
  kind: DetectionKind,
  timeoutMs = 120000
): Promise<DetectionResult> {
  const base = baseUrl.replace(/\/+$/, '');
  let scanId: string;
  try {
    const start = await fetch(`${base}${DETECTION_ENDPOINT}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({})
    });
    if (start.status === 404 || start.status === 501) {
      return notAvailable(
        kind,
        'Device detection is not in this Pi build yet. You can continue and add devices manually for now.'
      );
    }
    if (!start.ok) {
      return notAvailable(
        kind,
        `Detection answered with status ${start.status} — try again, or continue manually.`
      );
    }
    const started = (await start.json()) as { scan_id?: string };
    if (!started.scan_id) {
      return notAvailable(kind, 'Detection returned an unexpected answer.');
    }
    scanId = started.scan_id;
  } catch {
    return notAvailable(
      kind,
      'Could not reach the Pi to run detection — check the connection and try again.'
    );
  }

  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 1000));
    let scan: {
      status?: string;
      candidates?: EngineCandidate[];
      error?: string;
    };
    try {
      const res = await fetch(`${base}/api/v1/detection/scan/${scanId}`);
      if (!res.ok) {
        return notAvailable(kind, `Detection answered with status ${res.status} — try again, or continue manually.`);
      }
      scan = (await res.json()) as typeof scan;
    } catch {
      return notAvailable(kind, 'Lost connection to the Pi while the scan was running.');
    }
    if (scan.status === 'failed') {
      return notAvailable(kind, scan.error ?? 'The detection scan failed — try again, or continue manually.');
    }
    if (scan.status === 'done') {
      const candidates = (scan.candidates ?? []).map(mapCandidate);
      if (candidates.length === 0) {
        return { kind, status: 'none', candidates: [], scanId };
      }
      return {
        kind,
        status: candidates.length === 1 ? 'found' : 'multiple',
        candidates,
        scanId
      };
    }
    // status "running" (or unknown) — keep polling until the deadline.
  }
  return notAvailable(
    kind,
    'The detection scan is still running on the Pi — try again in a moment, or continue manually.'
  );
}

/**
 * Persist the user's pick from a `detectDevices` result. `candidateIndex`
 * is the index into `result.candidates` (same order the engine returned).
 * Returns the created device as the daemon reports it. Throws
 * `DetectionNotAvailableError` when the scan is unknown to the daemon.
 */
export async function confirmDetectionCandidate(
  baseUrl: string,
  scanId: string,
  candidateIndex: number
): Promise<unknown> {
  const base = baseUrl.replace(/\/+$/, '');
  const res = await fetch(`${base}/api/v1/detection/confirm`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ scan_id: scanId, candidate_index: candidateIndex })
  });
  if (res.status === 404) {
    throw new DetectionNotAvailableError('That scan is no longer on the Pi — run detection again.');
  }
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `Confirming the device failed (status ${res.status}).`);
  }
  return (await res.json()) as unknown;
}

/** A detection step is blocking only when it actually found something to confirm. */
export function detectionNeedsConfirmation(result: DetectionResult): boolean {
  return result.status === 'found' || result.status === 'multiple';
}
