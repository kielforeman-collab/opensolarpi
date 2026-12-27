<script lang="ts">
  /**
   * Guided setup wizard on the phone (Dec 11 2026 first-boot redesign).
   *
   * Steps (see firstBoot.ts): Pair → Secure (OS/hotspot defaults,
   * right after claiming, no admin-password gate) → Wi-Fi only when
   * the Pi has no network (SoftAP) → Install app (PWA) → Tailscale
   * (skippable; honest copy) → detect inverter → detect battery
   * packs → generator yes/no only (AGS detail lives in Settings;
   * control stays locked) → confirm → live data.
   *
   * Detection is Phase 2: each detection step starts a real engine scan
   * (POST /api/v1/detection/scan, polled via GET
   * /api/v1/detection/scan/{id}), shows the ranked candidates with
   * confidence + evidence, and confirms the user's pick (POST
   * /api/v1/detection/confirm). If the engine is not on this daemon yet
   * the step says so plainly and offers the manual add path (same
   * profile picker + config save Settings → Devices uses) instead of
   * pretending a scan happened. Never show fake candidates.
   *
   * `?demo=1` renders the wizard with sample data so the flow can be
   * previewed / screenshotted without a daemon or hardware.
   * `?wizard=1&step=inverter|battery|generator` (from Devices → + Add
   * device) jumps straight to that detection step once paired.
   */
  import { onMount } from 'svelte';
  import {
    fetchSetupState,
    fetchTailscaleLoginStatus
  } from '../api';
  import {
    entryFirstBootStep,
    firstBootSteps,
    nextFirstBootStep,
    prevFirstBootStep,
    type FirstBootStepId
  } from '../firstBoot';
  import { tailnetDashboardUrl } from '../onboarding';
  import FirstBootShell from './FirstBootShell.svelte';
  import {
    freshDetectState,
    type DetectKind,
    type DetectState
  } from './wizard/detectState';
  import PairStep from './wizard/PairStep.svelte';
  import SecureStep from './wizard/SecureStep.svelte';
  import WifiStep from './wizard/WifiStep.svelte';
  import InstallStep from './wizard/InstallStep.svelte';
  import TailscaleStep from './wizard/TailscaleStep.svelte';
  import DetectStep from './wizard/DetectStep.svelte';
  import GeneratorStep from './wizard/GeneratorStep.svelte';
  import ConfirmStep from './wizard/ConfirmStep.svelte';
  import LiveStep from './wizard/LiveStep.svelte';
  import './wizard/wizard.css';
  import type {
    DeviceProfileSummary,
    TailscaleLoginStatus
  } from '../types';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  type StepId = FirstBootStepId;
  let step = $state<StepId>('pair');
  let claimed = $state(false);
  let softapActive = $state(false);
  let claimedSite = $state<string | null>(null);
  // Wi-Fi step exists only when the Pi has no network (SoftAP).
  const steps = $derived(firstBootSteps({ softapActive }));
  const stepIndex = $derived(steps.findIndex((x) => x.id === step));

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

  // Detection steps (Phase 2 engine: scan → ranked candidates → confirm).
  let inverterDetect = $state<DetectState>(freshDetectState());
  let batteryDetect = $state<DetectState>(freshDetectState());

  // Secure step — change the well-known OS / hotspot default
  // passwords right after claiming. No admin-password gate: the
  // paired phone's device token authorises the change (an existing
  // admin password can be typed instead). Blank = keep current.
  let secureCurrentPw = $state('');
  let secureOsPw = $state('');
  let secureOsPw2 = $state('');
  let secureHotspotPw = $state('');
  let secureHotspotPw2 = $state('');
  let secureBusy = $state(false);
  let secureMsg = $state<string | null>(null);
  let secureError = $state<string | null>(null);
  let osPwDone = $state(false);
  let hotspotPwDone = $state(false);

  let hasGenerator = $state<boolean | null>(null);

  // Manual add fallback (same profile picker + config save as
  // Settings → Devices): pick a profile, a port, baud + unit id.
  let profiles = $state<DeviceProfileSummary[]>([]);
  let profilesLoaded = $state(false);
  let serialPorts = $state<Array<{ path: string; persistent_by_id: string | null; description: string }>>([]);
  let manualProfileId = $state('');
  let manualPort = $state('');
  let manualBaud = $state(9600);
  let manualUnitId = $state(1);
  let manualName = $state('');
  let manualBusy = $state(false);
  let manualError = $state<string | null>(null);

  function detectFor(kind: DetectKind): DetectState {
    return kind === 'inverter' ? inverterDetect : batteryDetect;
  }
  function confirmedLabel(kind: DetectKind): string | null {
    const c = detectFor(kind).confirmed;
    if (!c) return null;
    return c.name ?? c.id ?? (c.profile_id ? `Device (${c.profile_id})` : 'Device added');
  }

  function go(s: StepId) {
    step = s;
    window.scrollTo({ top: 0 });
  }
  function next() {
    const n = nextFirstBootStep(steps, step);
    if (n) go(n);
  }
  function back() {
    const b = prevFirstBootStep(steps, step);
    if (b) go(b);
  }

  async function checkClaimed() {
    const want = new URLSearchParams(window.location.search).get('step');
    if (demoMode) {
      softapActive = true;
      claimed = true;
      step = entryFirstBootStep({ claimed: true, softapActive: true, requested: want });
      return;
    }
    try {
      const s = await fetchSetupState();
      claimed = s.claimed;
      softapActive = s.softap_active;
      claimedSite = s.site_name || null;
      // Deep link from Devices → + Add device (?wizard=1&step=inverter)
      // jumps to that step once paired; otherwise Secure, right after
      // claiming. A wifi deep link on a LAN Pi falls back (no such step).
      step = entryFirstBootStep({ claimed, softapActive, requested: want });
    } catch {
      // Daemon unreachable — the wizard still lets the user walk through
      // and pair by code; the claim call will surface the real error.
    }
  }

  let tsLogin = $state<TailscaleLoginStatus | null>(null);
  let tsLoginQr = $state<string | null>(null);
  let tsBusy = $state(false);
  let tsError = $state<string | null>(null);
  let tsSkipped = $state(false);
  const tsDashboardUrl = $derived(
    tsLogin?.state === 'connected'
      ? tailnetDashboardUrl({ dnsName: tsLogin.dns_name, ipAddresses: tsLogin.ip_addresses })
      : null
  );

  async function pollTailscale() {
    if (demoMode || !tsLogin || tsLogin.state === 'connected' || tsLogin.state === 'expired') return;
    try {
      tsLogin = await fetchTailscaleLoginStatus();
      if (tsLogin.state === 'connected' && tsLogin.dns_name) {
        try {
          localStorage.setItem(
            'opensolarpi_tailnet_v1',
            JSON.stringify({
              dnsName: tsLogin.dns_name,
              ipAddresses: tsLogin.ip_addresses,
              tailnet: tsLogin.tailnet
            })
          );
        } catch {
          // ignore storage errors
        }
      }
    } catch {
      // transient failure is not a login failure; keep polling
    }
  }

  onMount(() => {
    const onBeforeInstall = (e: Event) => {
      e.preventDefault();
      installPromptEvent = e;
    };
    window.addEventListener('beforeinstallprompt', onBeforeInstall);
    void checkClaimed();
    const tsTimer = setInterval(() => void pollTailscale(), 3000);
    return () => {
      window.removeEventListener('beforeinstallprompt', onBeforeInstall);
      clearInterval(tsTimer);
    };
  });

</script>

<FirstBootShell title="Guided setup">
<div class="wizard">
  <header>
    {#if demoMode}<div class="notice">Demo preview — sample data, no daemon or hardware.</div>{/if}
    <ol class="stepper" aria-label="Setup progress">
      {#each steps as s, i}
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
    <PairStep
      bind:claimBusy bind:claimError bind:claimed bind:claimedSite {next} bind:scannedPayload
      bind:scannerNote bind:showScanner bind:typedCode
    />
  {:else if step === 'secure'}
    <SecureStep
      {back} {demoMode} bind:hotspotPwDone {next} bind:osPwDone bind:secureBusy
      bind:secureCurrentPw bind:secureError bind:secureHotspotPw bind:secureHotspotPw2
      bind:secureMsg bind:secureOsPw bind:secureOsPw2
    />
  {:else if step === 'wifi'}
    <WifiStep
      {back} {demoMode} {next} bind:wifiBusy bind:wifiMsg bind:wifiPassword bind:wifiSkipped
      bind:wifiSsid
    />
  {:else if step === 'install'}
    <InstallStep
      {back} bind:installDone bind:installPromptEvent {isIos} {isStandalone} {next}
    />
  {:else if step === 'tailscale'}
    <TailscaleStep
      {back} {demoMode} {next} bind:tsBusy {tsDashboardUrl} bind:tsError bind:tsLogin
      bind:tsLoginQr bind:tsSkipped
    />
  {:else if step === 'inverter' || step === 'battery'}
    <DetectStep
      {back} {confirmedLabel} {demoMode} {detectFor} bind:manualBaud bind:manualBusy
      bind:manualError bind:manualName bind:manualPort bind:manualProfileId bind:manualUnitId
      {next} bind:profiles bind:profilesLoaded bind:serialPorts bind:step
    />
  {:else if step === 'generator'}
    <GeneratorStep
      {back} bind:hasGenerator {next}
    />
  {:else if step === 'confirm'}
    <ConfirmStep
      {back} bind:claimed {confirmedLabel} bind:hasGenerator bind:hotspotPwDone bind:installDone
      {isStandalone} {next} bind:osPwDone bind:softapActive bind:tsLogin bind:tsSkipped
      bind:wifiSkipped bind:wifiSsid
    />
  {:else if step === 'live'}
    <LiveStep
      bind:claimedSite bind:tsLogin
    />
  {/if}
</div>
</FirstBootShell>
