/**
 * Guided setup wizard — Phase 1 #7 (state machine + steps).
 *
 * Same steps as the web wizard, phone-first:
 *   scan → claim → wifi → inverter → batteries → generator → confirm → live
 *
 * This module is the pure state machine (no DOM): which step is active,
 * what is allowed next, and what each step needs. `wizard-ui.ts` renders
 * it. The detection steps call the Phase 2 stub client (`detection.ts`);
 * until Phase 2 lands those steps resolve as `not-available` and the user
 * can continue manually — the wizard is navigable end-to-end either way.
 * The wizard never blocks on detection: a step with no result yet can be
 * skipped, and skipping is recorded so the confirm step can say so.
 */

import {
  detectDevices,
  detectionNeedsConfirmation,
  type DetectionKind,
  type DetectionResult
} from './detection';
import { provisionPiOverBle } from '../native-bridge';

export const WIZARD_STEPS = [
  'scan',
  'claim',
  'wifi',
  'inverter',
  'batteries',
  'generator',
  'confirm',
  'live'
] as const;

export type WizardStep = (typeof WIZARD_STEPS)[number];

export const WIZARD_STEP_LABELS: Record<WizardStep, string> = {
  scan: 'Scan the QR code',
  claim: 'Claim this Pi',
  wifi: 'Home Wi-Fi',
  inverter: 'Find your inverter',
  batteries: 'Find your batteries',
  generator: 'Generator?',
  confirm: 'Confirm',
  live: 'Live data'
};

export const DETECTION_STEP_KIND: Partial<Record<WizardStep, DetectionKind>> = {
  inverter: 'inverter',
  batteries: 'battery',
  generator: 'generator'
};

export interface WizardState {
  step: WizardStep;
  stepIndex: number;
  /** Pi base URL once pairing gave us one (LAN IP or mDNS host). */
  baseUrl?: string;
  siteId?: string;
  siteName?: string;
  /** True when the Pi is on SoftAP and needs home Wi-Fi credentials. */
  piOnSoftAp: boolean;
  wifiDone: boolean;
  wifiSkipped: boolean;
  detection: Partial<Record<DetectionKind, DetectionResult>>;
  detectionSkipped: DetectionKind[];
  confirmed: boolean;
}

export function initialWizardState(): WizardState {
  return {
    step: 'scan',
    stepIndex: 0,
    piOnSoftAp: false,
    wifiDone: false,
    wifiSkipped: false,
    detection: {},
    detectionSkipped: [],
    confirmed: false
  };
}

export function canGoBack(state: WizardState): boolean {
  return state.stepIndex > 0;
}

export function canGoNext(state: WizardState): boolean {
  return state.stepIndex < WIZARD_STEPS.length - 1;
}

export function goToStep(state: WizardState, step: WizardStep): WizardState {
  const stepIndex = WIZARD_STEPS.indexOf(step);
  return { ...state, step, stepIndex };
}

export function nextStep(state: WizardState): WizardState {
  if (!canGoNext(state)) return state;
  const step = WIZARD_STEPS[state.stepIndex + 1];
  return { ...state, step, stepIndex: state.stepIndex + 1 };
}

export function prevStep(state: WizardState): WizardState {
  if (!canGoBack(state)) return state;
  const step = WIZARD_STEPS[state.stepIndex - 1];
  return { ...state, step, stepIndex: state.stepIndex - 1 };
}

/**
 * Wi-Fi step: only needed when the Pi is on SoftAP. Credentials go over
 * the existing BLE GATT provisioning path (native-bridge
 * `provisionPiOverBle`, service UUID shared with `wifi.rs`). On a non-BLE
 * device the caller falls back to the SoftAP web form (already exists).
 */
export async function submitWifiOverBle(params: {
  ssid: string;
  password: string;
  country?: string;
}): Promise<{ deviceId: string; deviceName: string }> {
  if (!params.ssid.trim()) throw new Error('Enter the Wi-Fi network name');
  return provisionPiOverBle(params);
}

/** Run one detection step. Never throws — see detection.ts. */
export async function runDetectionStep(
  state: WizardState,
  step: WizardStep
): Promise<{ state: WizardState; result: DetectionResult | null }> {
  const kind = DETECTION_STEP_KIND[step];
  if (!kind || !state.baseUrl) return { state, result: null };
  const result = await detectDevices(state.baseUrl, kind);
  return {
    state: { ...state, detection: { ...state.detection, [kind]: result } },
    result
  };
}

export function skipDetectionStep(state: WizardState, step: WizardStep): WizardState {
  const kind = DETECTION_STEP_KIND[step];
  if (!kind) return state;
  return {
    ...state,
    detectionSkipped: [...new Set([...state.detectionSkipped, kind])]
  };
}

export function detectionStepDone(state: WizardState, step: WizardStep): boolean {
  const kind = DETECTION_STEP_KIND[step];
  if (!kind) return false;
  const result = state.detection[kind];
  if (!result) return false;
  // `not-available` still counts as done-for-now: the user was told
  // detection is not in this build and chose to continue.
  if (result.status === 'not-available') return true;
  return detectionNeedsConfirmation(result) || result.status === 'none';
}

/** Confirm step summary: what the wizard found, skipped, or never ran. */
export function confirmSummary(state: WizardState): {
  kind: DetectionKind;
  label: string;
  summary: string;
}[] {
  return (Object.keys(DETECTION_STEP_KIND) as WizardStep[])
    .map((step) => DETECTION_STEP_KIND[step]!)
    .map((kind) => {
      const result = state.detection[kind];
      const label =
        kind === 'inverter' ? 'Inverter' : kind === 'battery' ? 'Battery packs' : 'Generator';
      if (!result) {
        return { kind, label, summary: 'Not checked yet' };
      }
      if (result.status === 'not-available') {
        return { kind, label, summary: 'Detection not available in this Pi build yet — add manually later' };
      }
      if (result.status === 'none') {
        return { kind, label, summary: 'Nothing found' };
      }
      return {
        kind,
        label,
        summary: result.candidates.map((c) => c.label).join(', ')
      };
    });
}

export function markConfirmed(state: WizardState): WizardState {
  return { ...state, confirmed: true };
}
