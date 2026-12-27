// Detection-step state shape (Phase 2.2 split from SetupWizard).
import type { DetectionCandidate, DetectionKind, DeviceConfig, ProfileVerificationRecord } from '../../types';

export type DetectKind = Exclude<DetectionKind, 'generator'>;

export type DetectPhase = 'idle' | 'scanning' | 'done' | 'failed' | 'unavailable';
export interface DetectState {
  phase: DetectPhase;
  scanId: string | null;
  candidates: DetectionCandidate[];
  selected: number | null;
  error: string | null;
  confirmed: DeviceConfig | null;
  // The confirm response's verification row, shown next to the
  // confirmed device.
  confirmedVerification: ProfileVerificationRecord | null;
  confirmBusy: boolean;
  confirmError: string | null;
  showManual: boolean;
}
export function freshDetectState(): DetectState {
  return {
    phase: 'idle',
    scanId: null,
    candidates: [],
    selected: null,
    error: null,
    confirmed: null,
    confirmedVerification: null,
    confirmBusy: false,
    confirmError: null,
    showManual: false
  };
}
