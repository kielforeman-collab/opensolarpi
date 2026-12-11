<script lang="ts">
  /**
   * Phase 1 #7 — guided setup wizard shell on the phone (wizard UI only).
   *
   * Steps: home Wi-Fi if the Pi is on SoftAP → detect inverter → detect
   * battery packs → generator? → confirm → live data.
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
    changeHotspotPassword,
    changeOsPassword,
    claimOnboard,
    confirmDetectionCandidate,
    DetectionNotAvailableError,
    fetchConfig,
    fetchEdgeAuthStatus,
    fetchOffGridStatus,
    fetchProfiles,
    fetchSerialPorts,
    fetchSetupState,
    pollDetectionScan,
    provisionWifi,
    saveConfig,
    saveOffGridConfig,
    setupEdgeAdmin,
    startDetectionScan
  } from '../api';
  import { saveEdgeToken } from '../connection';
  import { confidenceBand, confidencePct, profilesForKind, sortCandidatesByConfidence } from '../detection';
  import {
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload
  } from '../onboarding';
  import QrScanner from './QrScanner.svelte';
  import type {
    AgsPrefill,
    DetectionCandidate,
    DetectionKind,
    DeviceConfig,
    DeviceProfileSummary,
    ProfileVerificationRecord
  } from '../types';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  type StepId = 'pair' | 'secure' | 'wifi' | 'inverter' | 'battery' | 'generator' | 'confirm' | 'live';
  const STEPS: Array<{ id: StepId; label: string }> = [
    { id: 'pair', label: 'Pair' },
    { id: 'secure', label: 'Secure' },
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

  // Detection steps (Phase 2 engine: scan → ranked candidates → confirm).
  type DetectPhase = 'idle' | 'scanning' | 'done' | 'failed' | 'unavailable';
  interface DetectState {
    phase: DetectPhase;
    scanId: string | null;
    candidates: DetectionCandidate[];
    selected: number | null;
    error: string | null;
    confirmed: DeviceConfig | null;
    // Phase 3 #19/#18: the confirm response's verification row + AGS
    // pre-fill, shown next to the confirmed device.
    confirmedVerification: ProfileVerificationRecord | null;
    confirmedAgsPrefill: AgsPrefill | null;
    confirmBusy: boolean;
    confirmError: string | null;
    showManual: boolean;
  }
  function freshDetectState(): DetectState {
    return {
      phase: 'idle',
      scanId: null,
      candidates: [],
      selected: null,
      error: null,
      confirmed: null,
      confirmedVerification: null,
      confirmedAgsPrefill: null,
      confirmBusy: false,
      confirmError: null,
      showManual: false
    };
  }
  let inverterDetect = $state<DetectState>(freshDetectState());
  let batteryDetect = $state<DetectState>(freshDetectState());
  let generatorDetect = $state<DetectState>(freshDetectState());

  // Secure step (Phase 2 #15) — change the well-known default passwords
  // instead of telling the user to open a terminal: Edge admin (if none
  // exists yet), OS user `opensolar`, and the setup-hotspot PSK. All three
  // are optional; blank means keep the current value.
  let secureLoaded = $state(false);
  let secureSetupRequired = $state<boolean | null>(null);
  let secureAdminPw = $state('');
  let secureAdminPw2 = $state('');
  let secureCurrentPw = $state('');
  let secureOsPw = $state('');
  let secureOsPw2 = $state('');
  let secureHotspotPw = $state('');
  let secureHotspotPw2 = $state('');
  let secureBusy = $state(false);
  let secureMsg = $state<string | null>(null);
  let secureError = $state<string | null>(null);
  let adminPwDone = $state(false);
  let osPwDone = $state(false);
  let hotspotPwDone = $state(false);

  async function loadSecureState() {
    if (secureLoaded) return;
    secureLoaded = true;
    if (demoMode) {
      secureSetupRequired = true;
      return;
    }
    try {
      const st = await fetchEdgeAuthStatus();
      secureSetupRequired = st.setup_required;
    } catch {
      secureSetupRequired = null;
    }
  }

  async function submitSecure() {
    secureMsg = null;
    secureError = null;
    const wantAdmin = secureSetupRequired === true && secureAdminPw.length > 0;
    const wantOs = secureOsPw.length > 0;
    const wantHotspot = secureHotspotPw.length > 0;
    if (!wantAdmin && !wantOs && !wantHotspot) {
      secureMsg = 'Nothing to change — keeping the current passwords.';
      return;
    }
    if (wantAdmin) {
      if (secureAdminPw.length < 8) {
        secureError = 'Admin password must be at least 8 characters long.';
        return;
      }
      if (secureAdminPw !== secureAdminPw2) {
        secureError = 'Admin passwords do not match.';
        return;
      }
    }
    if (wantOs && secureOsPw !== secureOsPw2) {
      secureError = 'OS passwords do not match.';
      return;
    }
    if (wantHotspot && secureHotspotPw !== secureHotspotPw2) {
      secureError = 'Hotspot passwords do not match.';
      return;
    }
    // OS / hotspot changes re-authenticate with the current admin
    // password — the one just set above, or the existing one typed here.
    const currentPw = wantAdmin ? secureAdminPw : secureCurrentPw;
    if ((wantOs || wantHotspot) && !currentPw) {
      secureError =
        secureSetupRequired === true
          ? 'Set the admin password above first — it authorises the OS / hotspot change.'
          : 'Enter the current admin password to change the OS or hotspot password.';
      return;
    }
    secureBusy = true;
    try {
      if (demoMode) {
        if (wantAdmin) adminPwDone = true;
        if (wantOs) osPwDone = true;
        if (wantHotspot) hotspotPwDone = true;
        secureMsg = 'Demo: passwords not changed. The Pi would apply the filled-in ones.';
        return;
      }
      const done: string[] = [];
      if (wantAdmin) {
        const res = await setupEdgeAdmin(secureAdminPw);
        if (res.token) saveEdgeToken(res.token);
        adminPwDone = true;
        secureSetupRequired = false;
        done.push('admin password set');
      }
      if (wantOs) {
        try {
          await changeOsPassword({ currentPassword: currentPw, newPassword: secureOsPw });
          osPwDone = true;
          done.push('OS password changed');
        } catch (e: any) {
          if (e?.unavailable) {
            secureError =
              'OS password change is not available on this install — the image helper is missing. Change it with `passwd` over SSH instead.';
            return;
          }
          throw e;
        }
      }
      if (wantHotspot) {
        const res = await changeHotspotPassword({
          currentPassword: currentPw,
          newPassword: secureHotspotPw
        });
        hotspotPwDone = true;
        done.push(res.applied_live ? 'hotspot password changed (live)' : 'hotspot password saved (next hotspot start)');
      }
      secureMsg = `Done: ${done.join(', ')}.`;
      secureOsPw = '';
      secureOsPw2 = '';
      secureHotspotPw = '';
      secureHotspotPw2 = '';
    } catch (e: any) {
      secureError = e?.message ?? 'Could not change passwords.';
    } finally {
      secureBusy = false;
    }
  }
  let hasGenerator = $state<boolean | null>(null);

  // Phase 3 #18: the inverter confirm's AGS pre-fill (present only
  // when its profile declares a generator dry-contact register) and
  // whether the user applied it to the AGS settings.
  let inverterAgsPrefill = $state<AgsPrefill | null>(null);
  let agsPrefillApplied = $state(false);
  let agsApplyBusy = $state(false);
  let agsApplyMsg = $state<string | null>(null);
  let agsApplyError = $state<string | null>(null);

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

  function detectFor(kind: DetectionKind): DetectState {
    return kind === 'inverter' ? inverterDetect : kind === 'battery' ? batteryDetect : generatorDetect;
  }
  function confirmedLabel(kind: DetectionKind): string | null {
    const c = detectFor(kind).confirmed;
    if (!c) return null;
    return c.name ?? c.id ?? (c.profile_id ? `Device (${c.profile_id})` : 'Device added');
  }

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
      const want = new URLSearchParams(window.location.search).get('step');
      const valid: StepId[] = ['pair', 'secure', 'wifi', 'inverter', 'battery', 'generator', 'confirm', 'live'];
      if (want && (valid as string[]).includes(want)) step = want as StepId;
      return;
    }
    try {
      const s = await fetchSetupState();
      claimed = s.claimed;
      softapActive = s.softap_active;
      claimedSite = s.site_name || null;
      if (claimed) {
        // Deep link from Devices → + Add device (?wizard=1&step=inverter):
        // jump straight to that detection step once paired; otherwise
        // land on the Secure step (Phase 2 #15).
        const want = new URLSearchParams(window.location.search).get('step');
        const valid: StepId[] = ['pair', 'secure', 'wifi', 'inverter', 'battery', 'generator', 'confirm', 'live'];
        step = want && (valid as string[]).includes(want) ? (want as StepId) : 'secure';
      }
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

  async function runDetection(kind: DetectionKind) {
    const st = detectFor(kind);
    st.phase = 'scanning';
    st.error = null;
    st.candidates = [];
    st.selected = null;
    st.confirmError = null;
    st.showManual = false;
    try {
      if (demoMode) {
        // Demo fixtures are labelled as such — never presented as a real scan.
        await new Promise((r) => setTimeout(r, 600));
        st.candidates =
          kind === 'inverter'
            ? [
                {
                  port: '/dev/ttyUSB0',
                  profile_id: 'ruixu_rx12k_saj_h2',
                  kind: 'inverter',
                  baud: 9600,
                  unit_id: 1,
                  confidence: 0.97,
                  evidence: 'Demo — not a real scan'
                }
              ]
            : kind === 'battery'
              ? [
                  {
                    port: '/dev/ttyUSB1',
                    profile_id: 'ruixu_rx_lfp48100_bms',
                    kind: 'battery',
                    baud: 9600,
                    unit_id: 1,
                    confidence: 0.93,
                    evidence: 'Demo — not a real scan'
                  }
                ]
              : [];
        st.scanId = 'demo-scan';
        st.phase = 'done';
        st.selected = st.candidates.length ? 0 : null;
        return;
      }
      const { scan_id } = await startDetectionScan();
      st.scanId = scan_id;
      const final = await pollDetectionScan(scan_id, {
        onUpdate: (s) => {
          st.candidates = sortCandidatesByConfidence(s.candidates);
        }
      });
      if (final.status === 'failed') {
        st.phase = 'failed';
        st.error = final.error ?? final.message ?? 'The detection scan failed on the daemon.';
        return;
      }
      st.candidates = sortCandidatesByConfidence(final.candidates);
      st.phase = 'done';
      st.selected = st.candidates.length ? 0 : null;
    } catch (e: any) {
      if (e instanceof DetectionNotAvailableError) {
        st.phase = 'unavailable';
        st.error = e.message;
      } else {
        st.phase = 'failed';
        st.error = e?.message ?? 'Detection scan failed.';
      }
    }
  }

  async function confirmCandidate(kind: DetectionKind) {
    const st = detectFor(kind);
    if (st.selected === null || !st.scanId) return;
    st.confirmBusy = true;
    st.confirmError = null;
    try {
      if (demoMode) {
        const c = st.candidates[st.selected];
        st.confirmed = {
          id: `demo-${kind}-1`,
          name: `Demo ${c.profile_id} (demo data)`,
          profile_id: c.profile_id,
          enabled: true,
          allow_writes: false,
          transport: { type: 'modbus_rtu', port: '/dev/ttyUSB0', baud_rate: 9600, unit_id: 1 }
        };
        st.confirmedVerification = null;
        st.confirmedAgsPrefill = null;
        return;
      }
      const res = await confirmDetectionCandidate(st.scanId, st.selected);
      st.confirmed = res.device;
      st.confirmedVerification = res.map_verified;
      st.confirmedAgsPrefill = res.ags_prefill;
      if (kind === 'inverter' && res.ags_prefill) {
        // Phase 3 #18: this inverter's profile declares a generator
        // dry-contact register, so the generator question on the next
        // step is pre-answered "yes" with the relay pre-filled.
        inverterAgsPrefill = res.ags_prefill;
        if (hasGenerator === null) hasGenerator = true;
      }
    } catch (e: any) {
      st.confirmError = e?.message ?? 'Could not confirm that device.';
    } finally {
      st.confirmBusy = false;
    }
  }

  // Phase 3 #18: apply the inverter's AGS dry-contact pre-fill — relay
  // mode + target only. AGS itself is NOT enabled here; the user turns
  // it on in Settings → Generator when ready. The daemon validates the
  // pre-fill against the profile, so a stale pre-fill is refused.
  async function applyAgsPrefill() {
    const prefill = inverterAgsPrefill;
    if (!prefill) return;
    agsApplyBusy = true;
    agsApplyMsg = null;
    agsApplyError = null;
    try {
      if (demoMode) {
        agsPrefillApplied = true;
        agsApplyMsg = 'Demo: AGS relay would be set to inverter dry contact.';
        return;
      }
      const og = await fetchOffGridStatus();
      await saveOffGridConfig({
        ...og.config,
        ags: {
          ...og.config.ags,
          relay_mode: 'inverter_dry_contact',
          relay_target: prefill.relay_target
        }
      });
      agsPrefillApplied = true;
      hasGenerator = true;
      agsApplyMsg = `AGS generator start set to inverter dry contact (${prefill.relay_target}). AGS itself stays as configured — enable it in Settings → Generator when ready.`;
    } catch (e: any) {
      agsApplyError = e?.message ?? 'Could not apply the AGS pre-fill.';
    } finally {
      agsApplyBusy = false;
    }
  }

  async function loadManualLists() {
    if (profilesLoaded) return;
    try {
      const [ps, ports] = await Promise.all([
        fetchProfiles().catch(() => [] as DeviceProfileSummary[]),
        fetchSerialPorts().catch(() => [])
      ]);
      profiles = ps;
      serialPorts = ports;
      profilesLoaded = true;
      if (!manualPort && ports.length) manualPort = ports[0].path;
    } catch {
      // Lists stay empty; the form still allows a typed port + profile id.
    }
  }

  async function openManual(kind: DetectionKind) {
    const st = detectFor(kind);
    st.showManual = true;
    await loadManualLists();
    const list = profilesForKind(profiles, kind);
    if (!manualProfileId && list.length) manualProfileId = list[0].id;
    if (!manualName) {
      manualName =
        kind === 'inverter' ? 'Inverter' : kind === 'battery' ? 'Battery bank' : 'Generator';
    }
  }

  /** Manual add: same shape Settings → Devices saves (append a
   *  DeviceConfig, PUT /api/v1/config). No guessing — the user picks the
   *  profile and the transport. */
  async function saveManualDevice(kind: DetectionKind) {
    const st = detectFor(kind);
    manualError = null;
    if (!manualProfileId) {
      manualError = 'Pick a hardware profile first.';
      return;
    }
    if (!manualPort.trim()) {
      manualError = 'Enter the serial port (e.g. /dev/ttyUSB0).';
      return;
    }
    manualBusy = true;
    try {
      if (demoMode) {
        st.confirmed = {
          id: `demo-manual-${kind}`,
          name: `${manualName.trim() || kind} (demo data — not saved)`,
          kind,
          profile_id: manualProfileId
        };
        return;
      }
      const cfg = await fetchConfig();
      const id = `${kind}-${Date.now().toString(36)}`;
      const dev: DeviceConfig = {
        id,
        name: manualName.trim() || kind,
        profile_id: manualProfileId,
        enabled: true,
        allow_writes: false,
        transport: {
          type: 'modbus_rtu',
          port: manualPort.trim(),
          baud_rate: Number(manualBaud) || 9600,
          unit_id: Number(manualUnitId) || 1
        }
      };
      await saveConfig({ ...cfg, devices: [...(cfg.devices ?? []), dev] });
      st.confirmed = { id, name: dev.name, kind, profile_id: manualProfileId };
    } catch (e: any) {
      manualError = e?.message ?? 'Could not save the device.';
    } finally {
      manualBusy = false;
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

  // Load the Secure step's auth state lazily, the first time it opens.
  $effect(() => {
    if (step === 'secure') void loadSecureState();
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
  {:else if step === 'secure'}
    <section class="panel">
      <h2>2 · Secure your Pi</h2>
      <p>
        The image ships with well-known passwords. Change them here — no
        terminal, no SSH. Everything on this step is optional; leave a
        field blank to keep its current value.
      </p>
      {#if secureSetupRequired === true}
        <div class="field">
          <label for="wiz-admin-pw">Admin password (the Pi has none yet — set one now)</label>
          <input
            id="wiz-admin-pw"
            class="input"
            type="password"
            placeholder="New admin password (min 8 chars)"
            bind:value={secureAdminPw}
            autocomplete="new-password"
          />
        </div>
        <div class="field">
          <label for="wiz-admin-pw2">Confirm admin password</label>
          <input
            id="wiz-admin-pw2"
            class="input"
            type="password"
            placeholder="••••••••••••"
            bind:value={secureAdminPw2}
            autocomplete="new-password"
          />
        </div>
        {#if adminPwDone}<p class="msg" role="status">✓ Admin password set.</p>{/if}
      {:else}
        {#if secureSetupRequired === false}
          <p class="msg" role="status">✓ An admin password is already set.</p>
        {/if}
        <div class="field">
          <label for="wiz-current-pw">Current admin password (needed to change the passwords below)</label>
          <input
            id="wiz-current-pw"
            class="input"
            type="password"
            placeholder="••••••••••••"
            bind:value={secureCurrentPw}
            autocomplete="current-password"
          />
        </div>
      {/if}
      <div class="field">
        <label for="wiz-os-pw">OS user password (currently the well-known <span class="mono">opensolar</span>)</label>
        <input
          id="wiz-os-pw"
          class="input"
          type="password"
          placeholder="New OS password (min 8 chars) — blank to keep"
          bind:value={secureOsPw}
          autocomplete="new-password"
        />
      </div>
      <div class="field">
        <label for="wiz-os-pw2">Confirm OS password</label>
        <input
          id="wiz-os-pw2"
          class="input"
          type="password"
          placeholder="••••••••••••"
          bind:value={secureOsPw2}
          autocomplete="new-password"
        />
      </div>
      {#if osPwDone}<p class="msg" role="status">✓ OS password changed.</p>{/if}
      <div class="field">
        <label for="wiz-hotspot-pw">Setup hotspot password (currently the well-known <span class="mono">opensolarpi</span>)</label>
        <input
          id="wiz-hotspot-pw"
          class="input"
          type="password"
          placeholder="New hotspot password (8–63 chars) — blank to keep"
          bind:value={secureHotspotPw}
          autocomplete="new-password"
        />
      </div>
      <div class="field">
        <label for="wiz-hotspot-pw2">Confirm hotspot password</label>
        <input
          id="wiz-hotspot-pw2"
          class="input"
          type="password"
          placeholder="••••••••••••"
          bind:value={secureHotspotPw2}
          autocomplete="new-password"
        />
      </div>
      {#if hotspotPwDone}<p class="msg" role="status">✓ Hotspot password changed.</p>{/if}
      {#if secureMsg}<p class="msg" role="status">{secureMsg}</p>{/if}
      {#if secureError}<p class="error" role="alert">{secureError}</p>{/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn" onclick={submitSecure} disabled={secureBusy}>
          {secureBusy ? 'Saving…' : 'Save these passwords'}
        </button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
      <p class="fine">
        The OS password change runs through a root-owned helper that can
        only change the <span class="mono">opensolar</span> account. On
        installs without that helper it says so instead of pretending —
        use <span class="mono">passwd</span> over SSH there.
      </p>
    </section>
  {:else if step === 'wifi'}
    <section class="panel">
      <h2>3 · Home Wi-Fi</h2>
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
    {@const st = detectFor(kind)}
    <section class="panel">
      <h2>
        {kind === 'inverter' ? '4 · Detect inverter' : kind === 'battery' ? '5 · Detect battery packs' : '6 · Generator?'}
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
      <div class="actions">
        <button
          class="btn primary"
          onclick={() => void runDetection(kind)}
          disabled={st.phase === 'scanning' || st.confirmBusy}
        >
          {st.phase === 'scanning' ? 'Scanning…' : st.phase === 'idle' ? 'Start detection' : 'Scan again'}
        </button>
        {#if st.phase !== 'idle' && st.phase !== 'scanning'}
          <button class="btn" onclick={() => void openManual(kind)}>None of these — add manually</button>
        {/if}
      </div>
      {#if st.phase === 'scanning'}
        <p class="notice" role="status">Scanning… the Pi is probing its ports. This usually takes a few seconds.</p>
      {:else if st.phase === 'unavailable'}
        <p class="notice" role="status">
          Detection is not available on this daemon yet — {st.error ?? 'the Phase 2 detection engine is not installed.'}
          Add the device by hand below; the scan will work once the engine lands.
        </p>
      {:else if st.phase === 'failed'}
        <p class="error" role="alert">{st.error ?? 'Detection failed.'}</p>
        <p class="fine">Check the wiring and the daemon log, then try again — or add the device by hand below.</p>
      {:else if st.phase === 'done'}
        {#if st.candidates.length === 0}
          <p class="notice" role="status">
            No {kind === 'generator' ? 'generator' : kind} found on this scan. Check the wiring and try again, or add it by hand below.
          </p>
        {:else}
          <p class="fine">Found {st.candidates.length} candidate{st.candidates.length === 1 ? '' : 's'} — best match first. Pick the right one:</p>
          <div class="cand-list" role="radiogroup" aria-label="Detected candidates">
            {#each st.candidates as c, i}
              <label class="cand" class:selected={st.selected === i}>
                <input type="radio" name="cand-{kind}" checked={st.selected === i} onchange={() => (st.selected = i)} />
                <span class="cand-main">
                  <span class="cand-title">{c.profile_id}</span>
                  <span class="cand-detail mono">{c.port} · {c.baud} baud · unit {c.unit_id}</span>
                  {#if c.evidence}<span class="cand-evidence">{c.evidence}</span>{/if}
                </span>
                <span class="conf {confidenceBand(c)}">{confidencePct(c)}%</span>
              </label>
            {/each}
          </div>
          {#if st.confirmed}
            <p class="msg" role="status">
              ✓ Added <strong>{confirmedLabel(kind)}</strong>{demoMode ? ' (demo — not saved)' : ''}. It will show up in Devices.
              <a href="/?view=devices">View it in Devices →</a>
            </p>
            {#if st.confirmedVerification}
              <p class="msg" role="status">
                ✓ Register map verified by the live scan (confidence {Math.round(
                  st.confirmedVerification.confidence * 100
                )}%) — this device's map is verified, so setting writes are unblocked once you opt into control.
              </p>
            {/if}
          {:else}
            <div class="actions">
              <button
                class="btn primary"
                onclick={() => void confirmCandidate(kind)}
                disabled={st.selected === null || st.confirmBusy}
              >
                {st.confirmBusy ? 'Adding…' : 'Confirm this device'}
              </button>
            </div>
            {#if st.confirmError}<p class="error" role="alert">{st.confirmError}</p>{/if}
          {/if}
        {/if}
      {/if}
      {#if st.showManual && !st.confirmed}
        {@const manualList = profilesForKind(profiles, kind)}
        <div class="manual-box">
          <h3>Add {kind} by hand</h3>
          <p class="fine">
            Pick the hardware profile and the port yourself — this saves the
            same device entry Settings → Devices uses. Nothing is guessed.
          </p>
          <div class="field">
            <label for="manual-profile-{kind}">Hardware profile</label>
            <select id="manual-profile-{kind}" class="select" bind:value={manualProfileId}>
              {#if manualList.length === 0}
                <option value="">No profiles loaded — check the daemon</option>
              {:else}
                {#each manualList as p}
                  <option value={p.id}>{p.vendor} {p.model} ({p.id})</option>
                {/each}
              {/if}
            </select>
          </div>
          <div class="field">
            <label for="manual-port-{kind}">Serial port</label>
            <input
              id="manual-port-{kind}"
              class="input mono"
              list="manual-ports-{kind}"
              bind:value={manualPort}
              placeholder="/dev/ttyUSB0"
              autocomplete="off"
            />
            <datalist id="manual-ports-{kind}">
              {#each serialPorts as sp}
                <option value={sp.path}>{sp.description}</option>
              {/each}
            </datalist>
            {#if serialPorts.length === 0}<p class="fine">No serial ports reported by the daemon — type the port by hand.</p>{/if}
          </div>
          <div class="manual-row">
            <div class="field">
              <label for="manual-baud-{kind}">Baud</label>
              <input id="manual-baud-{kind}" class="input mono" type="number" bind:value={manualBaud} />
            </div>
            <div class="field">
              <label for="manual-unit-{kind}">Unit ID</label>
              <input id="manual-unit-{kind}" class="input mono" type="number" bind:value={manualUnitId} />
            </div>
            <div class="field">
              <label for="manual-name-{kind}">Name</label>
              <input id="manual-name-{kind}" class="input" bind:value={manualName} />
            </div>
          </div>
          {#if manualError}<p class="error" role="alert">{manualError}</p>{/if}
          <div class="actions">
            <button class="btn primary" onclick={() => void saveManualDevice(kind)} disabled={manualBusy}>
              {manualBusy ? 'Saving…' : 'Save device'}
            </button>
          </div>
        </div>
      {/if}
      {#if kind === 'generator'}
        {#if inverterAgsPrefill}
          <div class="notice" role="status">
            <p style="margin:0 0 8px;">
              Your {confirmedLabel('inverter') ?? 'inverter'} supports generator start through its
              dry contact — the AGS relay is pre-filled (inverter dry contact →
              <span class="mono">{inverterAgsPrefill.relay_target}</span>). No register address to
              type, no manual AGS config.
            </p>
            {#if agsPrefillApplied}
              <p class="msg" role="status" style="margin:0;">✓ Applied to the AGS settings.</p>
            {:else}
              <button class="btn primary" onclick={() => void applyAgsPrefill()} disabled={agsApplyBusy}>
                {agsApplyBusy ? 'Applying…' : 'Use inverter dry contact for AGS'}
              </button>
            {/if}
            {#if agsApplyMsg}<p class="msg" role="status">{agsApplyMsg}</p>{/if}
            {#if agsApplyError}<p class="error" role="alert">{agsApplyError}</p>{/if}
          </div>
        {/if}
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
      <h2>7 · Confirm</h2>
      <p>Check what setup found before it goes live:</p>
      <ul class="summary">
        <li>Phone paired: <strong>{claimed ? 'Yes' : 'Not yet'}</strong></li>
        <li>
          Passwords:
          <strong>
            {[
              adminPwDone ? 'admin set' : null,
              osPwDone ? 'OS changed' : null,
              hotspotPwDone ? 'hotspot changed' : null
            ]
              .filter(Boolean)
              .join(', ') || 'Kept as shipped'}
          </strong>
        </li>
        <li>Home Wi-Fi: <strong>{wifiSkipped ? 'Skipped (already connected)' : wifiSsid ? wifiSsid : 'Not entered'}</strong></li>
        <li>
          Inverter:
          <strong>{confirmedLabel('inverter') ?? 'Not added yet'}</strong>
        </li>
        <li>
          Batteries:
          <strong>{confirmedLabel('battery') ?? 'Not added yet'}</strong>
        </li>
        <li>
          Generator:
          <strong>
            {confirmedLabel('generator') ??
              (agsPrefillApplied
                ? 'Yes — inverter dry contact (AGS pre-fill applied)'
                : hasGenerator === true
                  ? 'Yes — not added yet'
                  : hasGenerator === false
                    ? 'No'
                    : 'Not answered')}
          </strong>
        </li>
      </ul>
      <p class="fine">
        Anything marked “not added yet” was not detected or confirmed in
        this run — nothing was guessed. You can finish setup now and add
        devices later from Devices → + Add device or Settings → Devices.
      </p>
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Finish setup →</button>
      </div>
    </section>
  {:else if step === 'live'}
    <section class="panel">
      <h2>8 · Live data</h2>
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
  .cand-list {
    display: grid;
    gap: 10px;
    margin: 12px 0;
  }
  .cand {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    border: 1px solid var(--border, #333);
    border-radius: 10px;
    padding: 10px 12px;
    cursor: pointer;
  }
  .cand.selected {
    border-color: var(--solar, #ffb000);
    background: var(--surface-elevated, #1a1a1a);
  }
  .cand input {
    margin-top: 3px;
    accent-color: var(--solar, #ffb000);
  }
  .cand-main {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 2px;
  }
  .cand-title {
    font-weight: 700;
    font-size: 14px;
    overflow-wrap: anywhere;
  }
  .cand-detail {
    font-size: 12px;
    color: var(--text-muted, #888);
  }
  .cand-evidence {
    font-size: 12.5px;
    color: var(--text-muted, #888);
  }
  .conf {
    flex: 0 0 auto;
    font-size: 12px;
    font-weight: 700;
    padding: 3px 8px;
    border-radius: 99px;
    line-height: 1.5;
    white-space: nowrap;
  }
  .conf.high {
    background: var(--battery-soft, #123524);
    color: var(--battery, #46c98e);
  }
  .conf.medium {
    background: var(--solar-soft, #33270a);
    color: var(--solar, #ffb000);
  }
  .conf.low {
    background: var(--danger-soft, #3a1414);
    color: var(--danger, #e5484d);
  }
  .manual-box {
    border: 1px dashed var(--border, #333);
    border-radius: 10px;
    padding: 12px;
    margin-top: 16px;
    display: grid;
    gap: 6px;
  }
  .manual-box h3 {
    margin: 0;
    font-size: 15px;
  }
  .manual-row {
    display: grid;
    grid-template-columns: 1fr 1fr 2fr;
    gap: 10px;
  }
  @media (max-width: 480px) {
    .manual-row {
      grid-template-columns: 1fr;
    }
  }
  .summary {
    display: grid;
    gap: 8px;
    padding-left: 18px;
  }
</style>
