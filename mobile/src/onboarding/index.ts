/**
 * Onboarding entry point — Phase 1 #6 / #7, Phase 1b #4 (native app).
 *
 * The Capacitor app bundles the Svelte PWA from `../web/build`; this module
 * is the phone-side onboarding flow the PWA mounts into a plain `<div>`:
 *
 *   import { mountOnboardingWizard } from '<mobile>/src/onboarding';
 *   mountOnboardingWizard(document.getElementById('onboarding')!, {
 *     onDone: () => showDashboard()
 *   });
 *
 * It is framework-free on purpose (see wizard-ui.ts): this stream owns
 * `mobile/` only, so the wizard cannot be a Svelte component in `web/`.
 *
 * Start here when wiring the flow into the app shell; the pieces are also
 * importable individually for tests or for a PWA path that reuses them.
 */

export { parseOnboardingPayload, normalizeClaimCode, isValidClaimCode, payloadBaseUrl, payloadBaseUrlCandidates, PayloadParseError } from './payload';
export type { OnboardingPayload, PayloadParseErrorCode } from './payload';
export { claimSite, claimSiteByCode, ClaimError } from './claim';
export type { ClaimSuccess } from './claim';
export { scanQrCode, cameraScanAvailable, cameraStateCopy } from './qr-scan';
export type { CameraState, QrScanResult, QrScannerHandle } from './qr-scan';
export { storeOwnerCredential, loadOwnerCredential, clearOwnerCredential, getPhoneDeviceId, getPhonePublicKey } from './secure-store';
export type { OwnerCredential, StorageTier } from './secure-store';
export { detectDevices, detectionNeedsConfirmation, confirmDetectionCandidate, DETECTION_ENDPOINT, DetectionNotAvailableError } from './detection';
export type { DetectionKind, DetectionCandidate, DetectionResult, DetectionStatus } from './detection';
export { fetchTailnetInfo, tailnetInfoFromStatus, tailnetDashboardUrl, keyExpiryFromStatus, keyExpiryCopy, tailscaleStoreUrl, detectPlatform, TAILSCALE_ADMIN_MACHINES_URL, TAILSCALE_IOS_APP_URL, TAILSCALE_ANDROID_APP_URL } from './tailscale';
export type { PiTailscaleStatus, TailnetInfo, TailnetKeyExpiry } from './tailscale';
export { WIZARD_STEPS, WIZARD_STEP_LABELS, initialWizardState, goToStep, nextStep, prevStep, canGoBack, canGoNext, runDetectionStep, skipDetectionStep, detectionStepDone, confirmSummary, markConfirmed, submitWifiOverBle } from './wizard';
export type { WizardStep, WizardState } from './wizard';
export { mountOnboardingWizard } from './wizard-ui';
export type { OnboardingWizardOptions } from './wizard-ui';
