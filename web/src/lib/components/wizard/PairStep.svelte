<script lang="ts">
  // Setup wizard PairStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import QrScanner from '../QrScanner.svelte';
  import { claimOnboard } from '../../api';
  import {
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload
  } from '../../onboarding';
  import { saveEdgeToken } from '../../connection';
  let {
    claimBusy = $bindable(),
    claimError = $bindable(),
    claimed = $bindable(),
    claimedSite = $bindable(),
    next,
    scannedPayload = $bindable(),
    scannerNote = $bindable(),
    showScanner = $bindable(),
    typedCode = $bindable(),
  }: {
    claimBusy: boolean;
    claimError: string | null;
    claimed: boolean;
    claimedSite: string | null;
    next: () => void;
    scannedPayload: string | null;
    scannerNote: string | null;
    showScanner: boolean;
    typedCode: string;
  } = $props();

  async function doClaim(code: string) {
    const normalised = normaliseClaimCode(code);
    if (!isValidClaimCode(normalised)) {
      claimError = 'That does not look like a claim code — it should be OSP-XXXX-XXXX.';
      return;
    }
    claimBusy = true;
    claimError = null;
    try {
      const res = await claimOnboard({ claim_code: normalised });
      if (!res.ok) {
        claimError = res.error ?? 'Claim failed — check the code and try again.';
        return;
      }
      const deviceToken = res.device_token ?? res.owner_token;
      if (deviceToken) saveEdgeToken(deviceToken);
      claimed = true;
      claimedSite = res.site_name ?? null;
      next();
    } catch (e: any) {
      claimError = e?.message ?? 'Claim failed';
    } finally {
      claimBusy = false;
    }
  }

  function handleScan(text: string) {
    showScanner = false;
    scannedPayload = text;
    const parsed = parseOnboardingPayload(text);
    if (parsed?.claim) {
      void doClaim(parsed.claim);
      return;
    }
    const m = text.match(/claim=([A-Za-z0-9-]+)/i);
    void doClaim(m ? decodeURIComponent(m[1]) : text);
  }
</script>

    <section class="panel">
      <h2>Pair your phone</h2>
      {#if claimed}
        <p>✓ This phone is already paired{claimedSite ? ` with ${claimedSite}` : ''}.</p>
      {:else}
        <p>Scan the QR code on the Pi’s screen — or type the 8-character claim code underneath it.</p>
        <div class="actions">
          <button class="btn primary" onclick={() => (showScanner = !showScanner)}>
            {showScanner ? 'Hide camera scanner' : 'Scan the QR code'}
          </button>
          <a class="btn" href="/?setup=1">Open the first-run screen</a>
        </div>
        {#if showScanner}
          <QrScanner onScan={handleScan} onUnavailable={(r) => (scannerNote = r)} />
          {#if scannerNote}<p class="fine">{scannerNote}</p>{/if}
        {/if}
        {#if scannedPayload}
          <p class="fine mono">Scanned: {scannedPayload.slice(0, 80)}{scannedPayload.length > 80 ? '…' : ''}</p>
        {/if}
        <form
          class="claim-form"
          onsubmit={(e) => {
            e.preventDefault();
            void doClaim(typedCode);
          }}
        >
          <label for="wiz-claim-code">Claim code</label>
          <div class="claim-row">
            <input
              id="wiz-claim-code"
              class="input mono"
              bind:value={typedCode}
              placeholder="OSP-XXXX-XXXX"
              autocomplete="off"
              autocapitalize="characters"
              maxlength="13"
            />
            <button class="btn primary" type="submit" disabled={claimBusy}>
              {claimBusy ? 'Claiming…' : 'Claim'}
            </button>
          </div>
          {#if claimError}<p class="error" role="alert">{claimError}</p>{/if}
        </form>
      {/if}

      <div class="actions">
        <span></span>
        <button class="btn primary" onclick={next} disabled={!claimed}>Continue →</button>
      </div>
    </section>
