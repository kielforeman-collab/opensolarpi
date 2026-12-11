/**
 * First-boot flow shape (Dec 11 2026 redesign decisions).
 *
 * Pure, DOM-free step logic so the ordering rules are unit-testable:
 * - Secure (OS/hotspot default passwords) stays in first boot, right
 *   after claiming — short, never an admin-password gate.
 * - Wi-Fi/SoftAP step only when the Pi has no network (SoftAP active).
 * - PWA install before Tailscale; Tailscale is skippable and local
 *   setup works without it.
 * - Generator is yes/no only during setup; AGS/dry-contact detail
 *   lives in Settings. Generator control stays locked/read-only.
 * - Claim code/QR rotates every 10 minutes while unclaimed; the
 *   expiry is shown honestly (daemon enforces the rotation).
 */

export type FirstBootStepId =
  | 'pair'
  | 'secure'
  | 'wifi'
  | 'install'
  | 'tailscale'
  | 'inverter'
  | 'battery'
  | 'generator'
  | 'confirm'
  | 'live';

export interface FirstBootStep {
  id: FirstBootStepId;
  label: string;
}

const LABELS: Record<FirstBootStepId, string> = {
  pair: 'Pair',
  secure: 'Secure',
  wifi: 'Wi-Fi',
  install: 'Install app',
  tailscale: 'Remote',
  inverter: 'Inverter',
  battery: 'Batteries',
  generator: 'Generator',
  confirm: 'Confirm',
  live: 'Live data'
};

/** Claim code / QR lifetime while unclaimed (daemon-enforced). */
export const CLAIM_ROTATION_SECS = 600;

/**
 * The step list for this Pi. `softapActive` means the Pi has no home
 * network yet and is broadcasting its setup hotspot — only then does
 * the Wi-Fi step appear, and it comes before Tailscale (which needs
 * internet). On the LAN there is no Wi-Fi step at all.
 */
export function firstBootSteps(opts: { softapActive: boolean }): FirstBootStep[] {
  const ids: FirstBootStepId[] = ['pair', 'secure'];
  if (opts.softapActive) ids.push('wifi');
  ids.push('install', 'tailscale', 'inverter', 'battery', 'generator', 'confirm', 'live');
  return ids.map((id) => ({ id, label: LABELS[id] }));
}

export function isFirstBootStepId(value: string | null | undefined): value is FirstBootStepId {
  return value !== null && value !== undefined && value in LABELS;
}

/** Next step id, or null at the end. Unknown current → first step. */
export function nextFirstBootStep(
  steps: FirstBootStep[],
  current: FirstBootStepId
): FirstBootStepId | null {
  const i = steps.findIndex((s) => s.id === current);
  if (i < 0) return steps[0]?.id ?? null;
  return steps[i + 1]?.id ?? null;
}

/** Previous step id, or null at the start. */
export function prevFirstBootStep(
  steps: FirstBootStep[],
  current: FirstBootStepId
): FirstBootStepId | null {
  const i = steps.findIndex((s) => s.id === current);
  if (i <= 0) return null;
  return steps[i - 1].id;
}

/**
 * Where the wizard lands on entry: unclaimed → pair; claimed (the QR
 * scan just landed, or a deep link) → the requested step when valid
 * for this Pi's step list, else Secure (right after claiming).
 * A `wifi` deep link on a LAN Pi falls back instead of showing a
 * step that should not exist.
 */
export function entryFirstBootStep(opts: {
  claimed: boolean;
  softapActive: boolean;
  requested?: string | null;
}): FirstBootStepId {
  const steps = firstBootSteps({ softapActive: opts.softapActive });
  if (!opts.claimed) return 'pair';
  if (isFirstBootStepId(opts.requested) && steps.some((s) => s.id === opts.requested)) {
    return opts.requested;
  }
  return 'secure';
}

/** Honest expiry copy for the claim code/QR, e.g. "refreshes in 7m". */
export function claimExpiryLabel(
  expiresAtUnix: number | null | undefined,
  nowUnix = Math.floor(Date.now() / 1000)
): string | null {
  if (!expiresAtUnix) return null;
  const secs = expiresAtUnix - nowUnix;
  if (secs <= 0) return 'refreshing…';
  if (secs < 60) return `refreshes in ${secs}s`;
  return `refreshes in ${Math.ceil(secs / 60)}m`;
}
