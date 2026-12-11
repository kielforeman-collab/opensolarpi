/**
 * Camera QR scan — Phase 1 #6 (phone side).
 *
 * Scanner choice (checked Dec 6, 2026 — see mobile README):
 * - @capacitor-mlkit/barcode-scanning is the maintained native scanner,
 *   but its current releases need Capacitor 7/8; this app is Capacitor 6
 *   and a framework upgrade is out of scope for Phase 1.
 * - @capacitor-community/barcode-scanner is archived and peers Capacitor 5.
 * - So the scan runs on the standard WebView camera path instead:
 *   `getUserMedia` + `jsQR` frame decoding. It needs no native plugin, works
 *   in the Capacitor WebView and in the PWA, and degrades cleanly when the
 *   camera is denied (the wizard then offers typed-code entry + mDNS
 *   discovery). When the app moves to Capacitor 8, swap `scanQrCode`'s
 *   internals for the ML Kit plugin — the return type stays the same.
 *
 * No hand-rolled decoder: jsQR does the decoding; this module only owns the
 * camera lifecycle, the frame loop, and the permission states.
 */

import jsQR from 'jsqr';

export type CameraState =
  | 'idle'
  | 'requesting'
  | 'scanning'
  | 'denied'
  | 'unavailable'
  | 'done';

export interface QrScanResult {
  /** Raw decoded text — expected to be a plain setup-link payload
   *  (`http://<ip>:8080/setup?...`; legacy `osp://onboard?...` also parses). */
  text: string;
}

export interface QrScannerHandle {
  state: CameraState;
  /** Stop the camera and release it. Safe to call twice. */
  stop: () => void;
  /** Resolves with the first decoded QR text. Never resolves after stop(). */
  result: Promise<QrScanResult>;
}

function cameraErrorToState(err: unknown): CameraState {
  if (err instanceof DOMException) {
    if (err.name === 'NotAllowedError' || err.name === 'SecurityError') return 'denied';
    if (err.name === 'NotFoundError' || err.name === 'OverconstrainedError') return 'unavailable';
  }
  return 'unavailable';
}

/** Human copy for a camera state — shown in the wizard, not just logged. */
export function cameraStateCopy(state: CameraState): string {
  switch (state) {
    case 'denied':
      return 'Camera access was denied. You can allow it in the phone settings, or type the 8-character code from the Pi screen instead.';
    case 'unavailable':
      return 'No camera is available on this device. Type the 8-character code from the Pi screen instead.';
    case 'requesting':
      return 'Asking for camera access…';
    case 'scanning':
      return 'Point the camera at the QR code on the Pi screen.';
    default:
      return '';
  }
}

/**
 * Open the rear camera and resolve with the first QR code decoded.
 * The caller renders `video` (created here and returned) inside its own
 * viewfinder element. Stops automatically after a decode or on `stop()`.
 */
export async function scanQrCode(video: HTMLVideoElement): Promise<QrScannerHandle> {
  let stream: MediaStream | null = null;
  let raf = 0;
  let stopped = false;
  let state: CameraState = 'requesting';

  let resolveResult!: (r: QrScanResult) => void;
  let rejectResult!: (e: Error) => void;
  const result = new Promise<QrScanResult>((resolve, reject) => {
    resolveResult = resolve;
    rejectResult = reject;
  });
  // The promise is intentionally left to hang after stop(): the caller
  // races it against its own cancellation. Attach a no-op catch so an
  // unhandled rejection can never surface from the stop path.
  result.catch(() => {});

  const stop = () => {
    if (stopped) return;
    stopped = true;
    cancelAnimationFrame(raf);
    stream?.getTracks().forEach((t) => t.stop());
    stream = null;
    video.pause();
    video.srcObject = null;
  };

  const handle: QrScannerHandle = {
    get state() {
      return state;
    },
    stop,
    result
  };

  try {
    if (!navigator.mediaDevices?.getUserMedia) {
      state = 'unavailable';
      rejectResult(new Error(cameraStateCopy('unavailable')));
      return handle;
    }
    stream = await navigator.mediaDevices.getUserMedia({
      video: { facingMode: 'environment' },
      audio: false
    });
  } catch (e) {
    state = cameraErrorToState(e);
    rejectResult(new Error(cameraStateCopy(state)));
    return handle;
  }

  state = 'scanning';
  video.srcObject = stream;
  video.setAttribute('playsinline', 'true');
  try {
    await video.play();
  } catch {
    // play() can reject if the view is torn down immediately; the loop
    // below still reads frames once the video has data.
  }

  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  const tick = () => {
    if (stopped) return;
    if (video.readyState === video.HAVE_ENOUGH_DATA && ctx) {
      canvas.width = video.videoWidth;
      canvas.height = video.videoHeight;
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
      const image = ctx.getImageData(0, 0, canvas.width, canvas.height);
      const code = jsQR(image.data, image.width, image.height, {
        inversionAttempts: 'attemptBoth'
      });
      if (code?.data) {
        state = 'done';
        stop();
        resolveResult({ text: code.data });
        return;
      }
    }
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);

  return handle;
}

/** Quick capability probe for the wizard: is a camera scan even possible? */
export async function cameraScanAvailable(): Promise<boolean> {
  if (!navigator.mediaDevices?.getUserMedia) return false;
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    return devices.some((d) => d.kind === 'videoinput');
  } catch {
    // enumerateDevices needs permission to list labels, but a device list
    // (even empty-labelled) still answers the question well enough.
    return true;
  }
}
