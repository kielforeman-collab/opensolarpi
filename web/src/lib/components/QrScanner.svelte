<script lang="ts">
  /**
   * Phase 1 #6 — camera QR scanning for the PWA.
   *
   * Uses html5-qrcode (maintained, no hand-rolled scanner). The library is
   * dynamically imported so the scanner code only loads when the user opens
   * the scan step. Every failure mode degrades to the typed-claim-code
   * fallback — a phone with no camera, a denied permission, or no camera
   * at all must never be a dead end.
   */
  import { onDestroy } from 'svelte';

  interface Props {
    /** Called once with the decoded text of a scanned QR code. */
    onScan: (text: string) => void;
    /** Called when scanning cannot start (no camera / denied / insecure context). */
    onUnavailable?: (reason: string) => void;
  }

  let { onScan, onUnavailable }: Props = $props();

  let readerId = 'osp-qr-reader';
  let scanner: { stop: () => Promise<void>; clear: () => void } | null = null;
  let destroyed = false;
  let starting = $state(true);
  let error = $state<string | null>(null);
  let scanned = $state(false);

  async function start() {
    starting = true;
    error = null;
    if (!navigator.mediaDevices?.getUserMedia) {
      const reason =
        'This browser cannot access a camera here (camera access needs HTTPS or localhost). Type the claim code instead.';
      error = reason;
      starting = false;
      onUnavailable?.(reason);
      return;
    }
    try {
      const { Html5Qrcode } = await import('html5-qrcode');
      if (destroyed) return;
      const qr = new Html5Qrcode(readerId);
      scanner = qr as unknown as typeof scanner;
      await qr.start(
        { facingMode: 'environment' },
        { fps: 10, qrbox: { width: 240, height: 240 } },
        (decodedText: string) => {
          if (scanned) return;
          scanned = true;
          void stop();
          onScan(decodedText);
        },
        () => {
          // Per-frame decode miss — expected while aiming; ignore.
        }
      );
      starting = false;
      // Unmounted while the camera was starting: stop immediately
      // or the MediaStream tracks leak with the camera light on.
      if (destroyed) await stop();
    } catch (e: any) {
      const msg = String(e?.message ?? e ?? 'Camera unavailable');
      const reason = /permission|denied|NotAllowed/i.test(msg)
        ? 'Camera permission was denied. Allow camera access in your browser settings, or type the claim code instead.'
        : /not.?found|no camera|Overconstrained|NotFound/i.test(msg)
          ? 'No camera was found on this device. Type the claim code instead.'
          : `Camera could not start (${msg}). Type the claim code instead.`;
      error = reason;
      starting = false;
      onUnavailable?.(reason);
    }
  }

  async function stop() {
    const s = scanner;
    scanner = null;
    try {
      await s?.stop();
    } catch {
      // already stopped / never fully started
    }
    try {
      s?.clear();
    } catch {
      // reader element already gone
    }
    // Belt and braces: stop any track still attached to the video.
    const video = document.querySelector<HTMLVideoElement>(`#${readerId} video`);
    const stream = video?.srcObject as MediaStream | null;
    stream?.getTracks().forEach((t) => t.stop());
    if (video) video.srcObject = null;
  }

  $effect(() => {
    void start();
    return () => {
      destroyed = true;
      void stop();
    };
  });

  onDestroy(() => {
    destroyed = true;
    void stop();
  });
</script>

<div class="qr-scanner">
  {#if starting}
    <p class="panel-sub">Starting camera… point it at the QR code on the Pi’s screen.</p>
  {/if}
  <div id={readerId} class="qr-reader" aria-label="QR code camera view"></div>
  {#if error}
    <p class="scan-error" role="alert">{error}</p>
  {/if}
  {#if !starting && !error}
    <p class="panel-sub">Point your camera at the QR code on the Pi. It scans automatically.</p>
  {/if}
</div>

<style>
  .qr-scanner {
    display: grid;
    gap: 10px;
  }
  .qr-reader {
    width: 100%;
    max-width: 420px;
    margin: 0 auto;
    border-radius: 12px;
    overflow: hidden;
    background: #000;
    min-height: 240px;
  }
  .qr-reader :global(video) {
    width: 100% !important;
    display: block;
  }
  .scan-error {
    color: var(--danger, #e5484d);
    font-size: 13px;
    margin: 0;
  }
</style>
