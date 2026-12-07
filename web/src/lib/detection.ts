// Phase 2 device detection — DOM-free helpers (ranked candidates,
// confidence display). No fetch here: the client lives in api.ts and the
// wizard in SetupWizard.svelte. Kept DOM-free so `npm test` can cover it
// in plain node.
import type { DetectionCandidate } from './types';

/** Candidates ranked best-first by confidence (stable for equal scores). */
export function sortCandidatesByConfidence(
  candidates: DetectionCandidate[]
): DetectionCandidate[] {
  return [...candidates]
    .map((c, i) => ({ c, i }))
    .sort((a, b) => b.c.confidence - a.c.confidence || a.i - b.i)
    .map(({ c }) => c);
}

/** Confidence as a whole percent, clamped to 0–100. */
export function confidencePct(candidate: { confidence: number }): number {
  if (!Number.isFinite(candidate.confidence)) return 0;
  return Math.max(0, Math.min(100, Math.round(candidate.confidence * 100)));
}

export type ConfidenceBand = 'high' | 'medium' | 'low';

/** Display band: high ≥ 80%, medium ≥ 50%, low below that. */
export function confidenceBand(candidate: { confidence: number }): ConfidenceBand {
  const pct = confidencePct(candidate);
  if (pct >= 80) return 'high';
  if (pct >= 50) return 'medium';
  return 'low';
}

/** One-line label for a candidate row: profile + transport. */
export function candidateLabel(candidate: DetectionCandidate): string {
  return `${candidate.profile_id} · ${candidate.port}`;
}

/** Profiles whose kind matches a detection kind. Battery scans match BMS
 *  profiles too (`bms`, `can_bms` …); if nothing matches, the caller
 *  should fall back to the full list rather than an empty picker. */
export function profilesForKind<T extends { kind: string }>(
  profiles: T[],
  kind: 'inverter' | 'battery' | 'generator'
): T[] {
  const matched = profiles.filter((p) => {
    const k = p.kind.toLowerCase();
    if (kind === 'inverter') return k === 'inverter';
    if (kind === 'battery') return k === 'battery' || k.includes('bms');
    return k === 'generator';
  });
  return matched.length ? matched : profiles;
}
