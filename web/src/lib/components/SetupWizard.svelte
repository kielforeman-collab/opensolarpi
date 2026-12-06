<script lang="ts">
  /**
   * Phase 1 #7 — guided setup wizard shell on the phone (wizard UI only).
   *
   * Steps: home Wi-Fi if the Pi is on SoftAP → detect inverter → detect
   * battery packs → generator? → confirm → live data.
   *
   * The detection ENGINE is Phase 2 and does not exist yet — each detection
   * step calls runSetupDetection() (api.ts), which is a typed client stub
   * against the Phase 2 contract and answers `not_implemented` until the
   * engine lands. The wizard is fully navigable end-to-end with the
   * endpoints that do exist (claim handshake, Wi-Fi provisioning) and
   * never presents a stub result as detected hardware.
   *
   * `?demo=1` renders the wizard with sample data so the flow can be
   * previewed / screenshotted without a daemon or hardware.
   */
  import { onMount } from 'svelte';
  import {
    claimOnboard,
    fetchSetupState,
    provisionWifi,
    runSetupDetection
  } from '../api';
  import { saveEdgeToken } from '../connection';
  import {
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload
  } from '../onboarding';
  import QrScanner from './QrScanner.svelte';
  import type { DetectionResult } from '../types';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  type StepId = 'pair' | 'wifi' | 'inverter' | 'battery' | 'generator' | 'confirm' | 'live';
  const STEPS: Array<{ id: StepId; label: string }> = [
    { id: 'pair', label: 'Pair' },
    { id: 'wifi', label: 'Wi-Fi' },
    { id: 'inverter', label: 'Inverter' },
    { id: 'battery', label: 'Batteries' },
    { id: 'generator', label: 'Generator' },
    { id: 'confirm', label: 'Confirm' },
    { id: 'live', label: 'Live data' }
  ];

  let step = $state<StepId>('pair');
  let stepIndex = $derived(STEPS.findIndex((s) => s.id === step));
  let claimed = $state(false);
  let softapActive = $state(false);
  let claimedSite = $state<string | null>(null);

  // Pair step
  let scannedPayload = $state<string | null>(null);
  let typedCode = $state('');
  let claimBusy = $state(false);
  let claimError = $state<string | null>(null);
  let showScanner = $state(false);
  let scannerNote = $state<string | null>(null);

  // Install prompt (Phase 1 #6 handoff: claim → install prompt / A2HS → wizard)
  let installPromptEvent = $state<any>(null);
  let installDone = $state(false);
  const isIos = $derived(
    typeof navigator !== 'undefined' &&
      /iphone|ipad|ipod/i.test(navigator.userAgent) &&
      !(window as any).MSStream
  );
  const isStandalone = $derived(
    typeof window !== 'undefined' &&
      (window.matchMedia('(display-mode: standalone)').matches ||
        (navigator as any).standalone === true)
  );

  // Wi-Fi step (SoftAP web form path — the SoftAP form + BLE GATT service
  // UUID already exist; the wizard wires to the existing provision endpoint)
  let wifiSsid = $state('');
  let wifiPassword = $state('');
  let wifiBusy = $state(false);
  let wifiMsg = $state<string | null>(null);
  let wifiSkipped = $state(false);

  // Detection steps (Phase 2 stub — see runSetupDetection)
  let inverterResult = $state<DetectionResult | null>(null);
  let batteryResult = $state<DetectionResult | null>(null);
  let generatorResult = $state<DetectionResult | null>(null);
  let detectBusy = $state(false);
  let hasGenerator = $state<boolean | null>(null);

  function go(s: StepId) {
    step = s;
    window.scrollTo({ top: 0 });
  }
  function next() {
    const i = stepIndex;
    if (i < STEPS.length - 1) go(STEPS[i + 1].id);
  }
  function back() {
    const i = stepIndex;
    if (i > 0) go(STEPS[i - 1].id);
  }

  async function checkClaimed() {
    if (demoMode) {
      softapActive = true;
      return;
    }
    try {
      const s = await fetchSetupState();
      claimed = s.claimed;
      softapActive = s.softap_active;
      claimedSite = s.site_name || null;
      if (claimed) step = 'wifi';
    } catch {
      // Daemon unreachable — the wizard still lets the user walk through
      // and pair by code; the claim call will surface the real error.
    }
  }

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
      if (res.owner_token) saveEdgeToken(res.owner_token);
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

  async function promptInstall() {
    if (!installPromptEvent) return;
    try {
      installPromptEvent.prompt();
      const choice = await installPromptEvent.userChoice;
      if (choice?.outcome === 'accepted') installDone = true;
      installPromptEvent = null;
    } catch {
      // prompt dismissed; A2HS guidance below still applies
    }
  }

  async function submitWifi() {
    if (!wifiSsid.trim()) {
      wifiMsg = 'Enter your home Wi-Fi network name.';
      return;
    }
    wifiBusy = true;
    wifiMsg = null;
    try {
      if (demoMode) {
        wifiMsg = 'Demo: credentials not sent. The Pi would now join “' + wifiSsid.trim() + '”.';
      } else {
        const res = await provisionWifi({ ssid: wifiSsid.trim(), password: wifiPassword });
        wifiMsg = res.message || `Wi-Fi saved — the Pi is joining ${res.ssid}.`;
      }
      setTimeout(next, 900);
    } catch (e: any) {
      wifiMsg = e?.message ?? 'Could not save Wi-Fi credentials.';
    } finally {
      wifiBusy = false;
    }
  }

  async function runDetection(kind: 'inverter' | 'battery' | 'generator') {
    detectBusy = true;
    try {
      if (demoMode) {
        // Demo fixtures are labelled as such — never presented as a real scan.
        const demo: DetectionResult =
          kind === 'inverter'
            ? {
                status: 'found',
                kind,
                devices: [{ id: 'demo-inverter-1', kind, label: 'Demo RUiXU RX-12K (demo data)', profile_id: 'ruixu_rx12k_saj_h2', detail: 'Demo — not a real scan' }],
                message: 'Demo data — the Phase 2 engine is not running.'
              }
            : kind === 'battery'
              ? {
                  status: 'found',
                  kind,
                  devices: [{ id: 'demo-batt-1', kind, label: 'Demo 10 × RX-LFP48100 bank (demo data)', detail: 'Demo — not a real scan' }],
                  message: 'Demo data — the Phase 2 engine is not running.'
                }
              : { status: 'none', kind, devices: [], message: 'Demo: no generator attached.' };
        if (kind === 'inverter') inverterResult = demo;
        if (kind === 'battery') batteryResult = demo;
        if (kind === 'generator') generatorResult = demo;
        return;
      }
      // TODO(phase2-detection): real engine. Until then the stub answers
      // `not_implemented` and the step shows the manual path.
      const res = await runSetupDetection(kind);
      if (kind === 'inverter') inverterResult = res;
      if (kind === 'battery') batteryResult = res;
      if (kind === 'generator') generatorResult = res;
    } finally {
      detectBusy = false;
    }
  }

  onMount(() => {
    const onBeforeInstall = (e: Event) => {
      e.preventDefault();
      installPromptEvent = e;
    };
    window.addEventListener('beforeinstallprompt', onBeforeInstall);
    void checkClaimed();
    return () => window.removeEventListener('beforeinstallprompt', onBeforeInstall);
  });
</script>

<div class="wizard">
  <header>
    <div class="brand">OpenSolarPi</div>
    <h1>Guided setup</h1>
    {#if demoMode}<div class="notice">Demo preview — sample data, no daemon or hardware.</div>{/if}
    <ol class="stepper" aria-label="Setup progress">
      {#each STEPS as s, i}
        <li class:done={i < stepIndex} class:current={s.id === step}>
          <button onclick={() => go(s.id)} disabled={s.id === 'live' && !claimed}>
            <span class="n">{i < stepIndex ? '✓' : i + 1}</span>
            <span class="lbl">{s.label}</span>
          </button>
        </li>
      {/each}
    </ol>
  </header>

  {#if step === 'pair'}
    <section class="panel">
      <h2>1 · Pair your phone</h2>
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

      {#if claimed || installPromptEvent || isIos}
        <div class="install-box">
          <h3>Add OpenSolarPi to your home screen</h3>
          {#if isStandalone || installDone}
            <p>✓ Installed — you are running the app.</p>
          {:else if installPromptEvent}
            <p>Install the app so setup (and live data) is one tap away.</p>
            <button class="btn primary" onclick={promptInstall}>Install app</button>
          {:else if isIos}
            <p>
              On iPhone: tap <strong>Share</strong> in Safari, then
              <strong> Add to Home Screen</strong>.
            </p>
          {:else}
            <p>
              Use your browser’s menu → <strong>Install app</strong> /
              <strong>Add to Home screen</strong> to install.
            </p>
          {/if}
        </div>
      {/if}

      <div class="actions">
        <span></span>
        <button class="btn primary" onclick={next} disabled={!claimed}>Continue →</button>
      </div>
    </section>
  {:else if step === 'wifi'}
    <section class="panel">
      <h2>2 · Home Wi-Fi</h2>
      {#if softapActive}
        <p>
          The Pi is broadcasting its setup hotspot. Give it your home Wi-Fi
          credentials and it will join your network (the phone passes them
          over the hotspot — no BLE app needed).
        </p>
      {:else}
        <p>
          If the Pi is already on your home Wi-Fi, skip this step. If it is
          on its setup hotspot, enter your home network below.
        </p>
      {/if}
      <form
        onsubmit={(e) => {
          e.preventDefault();
          void submitWifi();
        }}
      >
        <div class="field">
          <label for="wiz-ssid">Home Wi-Fi network (SSID)</label>
          <input id="wiz-ssid" class="input" bind:value={wifiSsid} placeholder="MyHomeWiFi" autocomplete="off" />
        </div>
        <div class="field">
          <label for="wiz-wifi-pass">Wi-Fi password</label>
          <input id="wiz-wifi-pass" class="input" type="password" bind:value={wifiPassword} autocomplete="off" />
        </div>
        {#if wifiMsg}<p class="msg" role="status">{wifiMsg}</p>{/if}
        <div class="actions">
          <button class="btn" type="button" onclick={() => { wifiSkipped = true; next(); }}>Skip — already on Wi-Fi</button>
          <button class="btn primary" type="submit" disabled={wifiBusy}>{wifiBusy ? 'Saving…' : 'Connect Pi to Wi-Fi'}</button>
        </div>
      </form>
      <p class="fine">BLE provisioning (same GATT service the app uses) is an alternative path — the SoftAP form above is the PWA path.</p>
      <div class="actions"><button class="btn" onclick={back}>← Back</button></div>
    </section>
  {:else if step === 'inverter' || step === 'battery' || step === 'generator'}
    {@const kind = step}
    {@const result = kind === 'inverter' ? inverterResult : kind === 'battery' ? batteryResult : generatorResult}
    <section class="panel">
      <h2>
        {kind === 'inverter' ? '3 · Detect inverter' : kind === 'battery' ? '4 · Detect battery packs' : '5 · Generator?'}
      </h2>
      <p>
        {#if kind === 'inverter'}
          The Pi probes its serial / network ports and proposes the matching
          inverter (e.g. RUiXU RX-12K). Confirm it — nothing is configured
          until you do.
        {:else if kind === 'battery'}
          Battery packs are found over the BMS (CAN / RS485). The wizard
          lists what it found so you can confirm the bank.
        {:else}
          If a generator is wired to the inverter’s dry-contact start, the
          wizard finds it here. No generator? Just say so — this step is
          optional.
        {/if}
      </p>
      <!-- TODO(phase2-detection): the detection engine lands in Phase 2.
           Until then runSetupDetection() answers `not_implemented` and this
           step says so plainly instead of faking a scan. -->
      <div class="actions">
        <button class="btn primary" onclick={() => void runDetection(kind)} disabled={detectBusy}>
          {detectBusy ? 'Scanning…' : result ? 'Scan again' : 'Start detection'}
        </button>
      </div>
      {#if result}
        {#if result.status === 'not_implemented'}
          <p class="notice" role="status">
            Detection is not available yet — the Phase 2 detection engine
            has not landed. {result.message ?? ''} You can still continue;
            devices are added by hand in Settings → Devices for now.
          </p>
        {:else if result.status === 'found'}
          <ul class="found-list">
            {#each result.devices as d}
              <li>
                <strong>{d.label}</strong>
                {#if d.profile_id}<span class="mono fine"> · {d.profile_id}</span>{/if}
                {#if d.detail}<div class="fine">{d.detail}</div>{/if}
              </li>
            {/each}
          </ul>
          {#if result.message}<p class="fine">{result.message}</p>{/if}
        {:else if result.status === 'none'}
          <p class="notice" role="status">Nothing found on this scan. Check the wiring and try again, or continue without it.</p>
        {:else}
          <p class="error" role="alert">{result.message ?? 'Detection failed.'}</p>
        {/if}
      {/if}
      {#if kind === 'generator'}
        <div class="field">
          <label>Do you have a generator connected?</label>
          <div class="actions">
            <button class="btn" class:primary={hasGenerator === true} onclick={() => (hasGenerator = true)}>Yes</button>
            <button class="btn" class:primary={hasGenerator === false} onclick={() => (hasGenerator = false)}>No generator</button>
          </div>
        </div>
      {/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
    </section>
  {:else if step === 'confirm'}
    <section class="panel">
      <h2>6 · Confirm</h2>
      <p>Check what setup found before it goes live:</p>
      <ul class="summary">
        <li>Phone paired: <strong>{claimed ? 'Yes' : 'Not yet'}</strong></li>
        <li>Home Wi-Fi: <strong>{wifiSkipped ? 'Skipped (already connected)' : wifiSsid ? wifiSsid : 'Not entered'}</strong></li>
        <li>
          Inverter:
          <strong>
            {inverterResult?.status === 'found' ? inverterResult.devices.map((d) => d.label).join(', ') : 'Not detected yet'}
          </strong>
        </li>
        <li>
          Batteries:
          <strong>
            {batteryResult?.status === 'found' ? batteryResult.devices.map((d) => d.label).join(', ') : 'Not detected yet'}
          </strong>
        </li>
        <li>Generator: <strong>{hasGenerator === true ? 'Yes' : hasGenerator === false ? 'No' : 'Not answered'}</strong></li>
      </ul>
      <p class="fine">
        Detection results marked “not detected yet” mean the Phase 2 engine
        has not run — nothing was guessed. You can finish setup now and add
        devices later from Settings → Devices.
      </p>
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Finish setup →</button>
      </div>
    </section>
  {:else if step === 'live'}
    <section class="panel">
      <h2>7 · Live data</h2>
      <p>
        Setup is done{claimedSite ? ` for ${claimedSite}` : ''}. Your dashboard
        now shows live solar, battery and load data — updated every 2 seconds
        over the local connection.
      </p>
      <div class="actions">
        <a class="btn primary" href="/">Open the live dashboard →</a>
        <a class="btn" href="/?tailnet=1">Set up remote access</a>
      </div>
      <p class="fine">
        If the dashboard shows “Connecting…”, the Pi may still be joining
        your Wi-Fi — give it a minute, then refresh.
      </p>
    </section>
  {/if}
</div>

<style>
  .wizard {
    max-width: 640px;
    margin: 0 auto;
    padding: 24px 16px 48px;
    display: grid;
    gap: 16px;
  }
  .brand {
    font-weight: 700;
    letter-spacing: 0.04em;
    color: var(--solar, #ffb000);
  }
  h1 {
    font-size: 30px;
    margin: 6px 0 4px;
  }
  .stepper {
    list-style: none;
    display: flex;
    gap: 4px;
    padding: 0;
    margin: 14px 0 0;
    flex-wrap: wrap;
  }
  .stepper li {
    flex: 1;
    min-width: 64px;
  }
  .stepper button {
    width: 100%;
    background: none;
    border: none;
    border-top: 3px solid var(--border, #333);
    padding: 6px 2px 0;
    color: var(--text-muted, #888);
    font-size: 11.5px;
    cursor: pointer;
    display: grid;
    gap: 2px;
    justify-items: center;
  }
  .stepper li.current button {
    border-top-color: var(--solar, #ffb000);
    color: var(--text, #eee);
    font-weight: 700;
  }
  .stepper li.done button {
    border-top-color: var(--battery, #46c98e);
    color: var(--battery, #46c98e);
  }
  .stepper button:disabled {
    cursor: default;
    opacity: 0.6;
  }
  .notice {
    border: 1px solid var(--border, #333);
    border-radius: 10px;
    padding: 10px 12px;
    font-size: 13px;
  }
  .actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    justify-content: space-between;
    margin-top: 14px;
    align-items: center;
  }
  .claim-form {
    display: grid;
    gap: 6px;
    margin-top: 14px;
  }
  .claim-row {
    display: flex;
    gap: 8px;
  }
  .claim-row .input {
    flex: 1;
  }
  .error {
    color: var(--danger, #e5484d);
    font-size: 13px;
    margin: 4px 0 0;
  }
  .msg {
    font-size: 13px;
    margin: 8px 0 0;
  }
  .fine {
    color: var(--text-muted, #888);
    font-size: 12.5px;
  }
  .install-box {
    border: 1px dashed var(--border, #333);
    border-radius: 10px;
    padding: 12px;
    margin-top: 16px;
  }
  .install-box h3 {
    margin: 0 0 6px;
    font-size: 15px;
  }
  .field {
    display: grid;
    gap: 6px;
    margin-bottom: 12px;
  }
  .found-list {
    margin: 12px 0;
    padding-left: 18px;
  }
  .summary {
    display: grid;
    gap: 8px;
    padding-left: 18px;
  }
</style>
