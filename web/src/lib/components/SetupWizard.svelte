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
    changeHotspotPassword,
    changeOsPassword,
    claimOnboard,
    confirmDetectionCandidate,
    DetectionNotAvailableError,
    fetchConfig,
    fetchProfiles,
    fetchSerialPorts,
    fetchSetupState,
    fetchTailscaleLoginStatus,
    pollDetectionScan,
    provisionWifi,
    saveConfig,
    startDetectionScan,
    startTailscaleLogin
  } from '../api';
  import { saveEdgeToken } from '../connection';
  import { confidenceBand, confidencePct, profilesForKind, sortCandidatesByConfidence } from '../detection';
  import {
    entryFirstBootStep,
    firstBootSteps,
    nextFirstBootStep,
    prevFirstBootStep,
    type FirstBootStepId
  } from '../firstBoot';
  import {
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload,
    tailnetDashboardUrl
  } from '../onboarding';
  import FirstBootShell from './FirstBootShell.svelte';
  import QrScanner from './QrScanner.svelte';
  import type {
    DetectionCandidate,
    DetectionKind,
    DeviceConfig,
    DeviceProfileSummary,
    ProfileVerificationRecord,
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
  type DetectPhase = 'idle' | 'scanning' | 'done' | 'failed' | 'unavailable';
  interface DetectState {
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
  function freshDetectState(): DetectState {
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

  async function submitSecure() {
    secureMsg = null;
    secureError = null;
    const wantOs = secureOsPw.length > 0;
    const wantHotspot = secureHotspotPw.length > 0;
    if (!wantOs && !wantHotspot) {
      secureMsg = 'Nothing to change — keeping the current passwords.';
      return;
    }
    if (wantOs && secureOsPw.length < 8) {
      secureError = 'OS password must be at least 8 characters long.';
      return;
    }
    if (wantOs && secureOsPw !== secureOsPw2) {
      secureError = 'OS passwords do not match.';
      return;
    }
    if (wantHotspot && secureHotspotPw !== secureHotspotPw2) {
      secureError = 'Hotspot passwords do not match.';
      return;
    }
    secureBusy = true;
    try {
      if (demoMode) {
        if (wantOs) osPwDone = true;
        if (wantHotspot) hotspotPwDone = true;
        secureMsg = 'Demo: passwords not changed. The Pi would apply the filled-in ones.';
        return;
      }
      const done: string[] = [];
      if (wantOs) {
        try {
          await changeOsPassword({
            currentPassword: secureCurrentPw || undefined,
            newPassword: secureOsPw
          });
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
          currentPassword: secureCurrentPw || undefined,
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

  type DetectKind = Exclude<DetectionKind, 'generator'>;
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

  async function runDetection(kind: DetectKind) {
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
            : [
                  {
                    port: '/dev/ttyUSB1',
                    profile_id: 'ruixu_rx_lfp48100_bms',
                    kind: 'battery',
                    baud: 9600,
                    unit_id: 1,
                    confidence: 0.93,
                    evidence: 'Demo — not a real scan'
                  }
                ];
        st.scanId = 'demo-scan';
        st.phase = 'done';
        st.selected = st.candidates.length ? 0 : null;
        return;
      }
      const { scan_id } = await startDetectionScan();
      st.scanId = scan_id;
      const final = await pollDetectionScan(scan_id, {
        onUpdate: (s) => {
          st.candidates = sortCandidatesByConfidence(s.candidates.filter((c) => c.kind === kind));
        }
      });
      if (final.status === 'failed') {
        st.phase = 'failed';
        st.error = final.error ?? final.message ?? 'The detection scan failed on the daemon.';
        return;
      }
      st.candidates = sortCandidatesByConfidence(final.candidates.filter((c) => c.kind === kind));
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

  async function confirmCandidate(kind: DetectKind) {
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
        return;
      }
      const res = await confirmDetectionCandidate(st.scanId, st.selected);
      st.confirmed = res.device;
      st.confirmedVerification = res.map_verified;
      // AGS/dry-contact detail is deferred to Settings → Power →
      // Generator (Dec 11 decision); setup asks generator yes/no only.
    } catch (e: any) {
      st.confirmError = e?.message ?? 'Could not confirm that device.';
    } finally {
      st.confirmBusy = false;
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

  async function openManual(kind: DetectKind) {
    const st = detectFor(kind);
    st.showManual = true;
    await loadManualLists();
    const list = profilesForKind(profiles, kind);
    if (!manualProfileId && list.length) manualProfileId = list[0].id;
    if (!manualName) {
      manualName = kind === 'inverter' ? 'Inverter' : 'Battery bank';
    }
  }

  /** Manual add: same shape Settings → Devices saves (append a
   *  DeviceConfig, PUT /api/v1/config). No guessing — the user picks the
   *  profile and the transport. */
  async function saveManualDevice(kind: DetectKind) {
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
      st.confirmed = dev;
    } catch (e: any) {
      manualError = e?.message ?? 'Could not save the device.';
    } finally {
      manualBusy = false;
    }
  }

  // Tailscale step — after PWA install, skippable. Honest copy: one
  // Google tap creates a free Tailscale account in the user's name.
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

  async function startTailscale() {
    tsBusy = true;
    tsError = null;
    tsSkipped = false;
    try {
      if (demoMode) {
        tsLogin = {
          state: 'waiting',
          login_url: 'https://login.tailscale.com/a/demo-code',
          expires_at_unix: Math.floor(Date.now() / 1000) + 600,
          tailnet: null,
          dns_name: null,
          ip_addresses: [],
          key_expires_at_unix: null,
          detail: 'Demo login URL — no real tailnet.'
        };
      } else {
        const started = await startTailscaleLogin();
        if (!started.ok) {
          tsError = started.error ?? 'Could not start Tailscale login.';
          return;
        }
        tsLogin = {
          state: 'waiting',
          login_url: started.login_url,
          expires_at_unix: started.expires_at_unix,
          tailnet: null,
          dns_name: null,
          ip_addresses: [],
          key_expires_at_unix: null,
          detail: null
        };
      }
      if (tsLogin?.login_url) {
        const QRCode = (await import('qrcode')).default;
        tsLoginQr = await QRCode.toDataURL(tsLogin.login_url, {
          errorCorrectionLevel: 'H',
          margin: 2,
          width: 220
        });
      }
    } catch (e: any) {
      tsError = e?.message ?? 'Could not start Tailscale login.';
    } finally {
      tsBusy = false;
    }
  }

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
  {:else if step === 'secure'}
    <section class="panel">
      <h2>Secure your Pi</h2>
      <p>
        The image ships with well-known OS and hotspot passwords — a Pi
        with a default password on your network is the one thing setup
        must not skip. Change them here; your paired phone authorises
        it, no admin password needed. Leave a field blank to keep its
        current value.
      </p>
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
      <details class="fine">
        <summary>Already set an admin password on this Pi?</summary>
        <div class="field" style="margin-top:8px;">
          <label for="wiz-current-pw">Current admin password (only needed if this phone is not the paired owner)</label>
          <input
            id="wiz-current-pw"
            class="input"
            type="password"
            placeholder="••••••••••••"
            bind:value={secureCurrentPw}
            autocomplete="current-password"
          />
        </div>
      </details>
      <p class="fine">
        The OS password change runs through a root-owned helper that can
        only change the <span class="mono">opensolar</span> account. On
        installs without that helper it says so instead of pretending —
        use <span class="mono">passwd</span> over SSH there.
      </p>
    </section>
  {:else if step === 'wifi'}
    <section class="panel">
      <h2>Home Wi-Fi</h2>
      <p>
        The Pi has no network yet — it is broadcasting its setup hotspot.
        Give it your home Wi-Fi credentials and it will join your network
        (the phone passes them over the hotspot — no BLE app needed).
        This step only appears when the Pi has no network.
      </p>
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
          <button class="btn" type="button" onclick={() => { wifiSkipped = true; next(); }}>Skip for now</button>
          <button class="btn primary" type="submit" disabled={wifiBusy}>{wifiBusy ? 'Saving…' : 'Connect Pi to Wi-Fi'}</button>
        </div>
      </form>
      <p class="fine">BLE provisioning (same GATT service the app uses) is an alternative path — the SoftAP form above is the PWA path.</p>
      <div class="actions"><button class="btn" onclick={back}>← Back</button></div>
    </section>
  {:else if step === 'install'}
    <section class="panel">
      <h2>Install the app</h2>
      {#if isStandalone || installDone}
        <p>✓ Installed — you are running the app.</p>
      {:else if installPromptEvent}
        <p>
          Install OpenSolarPi on this phone so setup (and live data) is
          one tap away. This comes before remote access — the phone gets
          the app first.
        </p>
        <div class="actions">
          <button class="btn primary" onclick={promptInstall}>Install app</button>
        </div>
      {:else if isIos}
        <p>
          On iPhone: tap <strong>Share</strong> in Safari, then
          <strong>Add to Home Screen</strong>. That installs the app —
          no App Store, no account.
        </p>
      {:else}
        <p>
          Use your browser’s menu → <strong>Install app</strong> /
          <strong>Add to Home screen</strong>. That installs the app —
          no app store, no account.
        </p>
      {/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
    </section>
  {:else if step === 'tailscale'}
    <section class="panel">
      <h2>Remote access (optional)</h2>
      <p>
        Reach this Pi away from home over Tailscale. Sign in with Google
        once — that <strong>creates a free Tailscale account in your
        name</strong> (one tap, no registration form, no Tailscale
        password), and this Pi joins your private network.
      </p>
      <p>
        Remote access is optional. Skip it and everything still works on
        your home network; you can set it up later in Settings →
        Connections.
      </p>
      {#if !tsLogin}
        <div class="actions">
          <button class="btn primary" onclick={startTailscale} disabled={tsBusy}>
            {tsBusy ? 'Starting…' : 'Sign in with Google'}
          </button>
          <button class="btn" onclick={() => { tsSkipped = true; next(); }}>
            Skip — local only for now
          </button>
        </div>
        {#if tsError}<p class="error" role="alert">{tsError}</p>{/if}
      {:else if tsLogin.state === 'waiting' || tsLogin.state === 'waiting_for_approval'}
        <div class="ts-wait">
          {#if tsLoginQr}
            <img class="ts-qr" src={tsLoginQr} alt="Tailscale login QR code" />
          {/if}
          <div>
            <p>
              <strong>
                {tsLogin.state === 'waiting_for_approval'
                  ? 'Waiting for approval in your tailnet…'
                  : 'Waiting for you to sign in…'}
              </strong>
            </p>
            {#if tsLogin.login_url}
              <p>
                <a href={tsLogin.login_url} target="_blank" rel="noreferrer">Open the Tailscale sign-in link</a>
                on this phone, or scan the QR from another device. The link
                expires shortly — refresh if it lapses.
              </p>
            {/if}
            <button class="btn" onclick={startTailscale}>Refresh login link</button>
          </div>
        </div>
      {:else if tsLogin.state === 'connected'}
        <p>
          ✓ This Pi joined <strong>{tsLogin.tailnet ?? 'your tailnet'}</strong>
          {#if tsDashboardUrl}
            — reach it at <a href={tsDashboardUrl}>{tsDashboardUrl}</a>
          {/if}
        </p>
        <p class="fine">
          Install Tailscale on this phone and sign in with the same
          Google account to reach the Pi away from home.
        </p>
      {:else if tsLogin.state === 'expired'}
        <p class="error">That sign-in link expired.</p>
        <button class="btn primary" onclick={startTailscale}>Generate a fresh link</button>
      {:else}
        <p class="error">{tsLogin.detail ?? 'Tailscale login failed.'}</p>
        <button class="btn" onclick={startTailscale}>Try again</button>
      {/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        {#if tsLogin}
          <button class="btn" onclick={() => { tsSkipped = tsLogin?.state !== 'connected'; next(); }}>
            {tsLogin.state === 'connected' ? 'Continue →' : 'Skip — local only for now'}
          </button>
        {/if}
      </div>
    </section>
  {:else if step === 'inverter' || step === 'battery'}
    {@const kind = step}
    {@const st = detectFor(kind)}
    <section class="panel">
      <h2>
        {kind === 'inverter' ? 'Detect inverter' : 'Detect battery packs'}
      </h2>
      <p>
        {#if kind === 'inverter'}
          The Pi probes its serial / network ports and proposes the matching
          inverter (e.g. RUiXU RX-12K). Confirm it — nothing is configured
          until you do.
        {:else}
          Battery packs are found over the BMS (CAN / RS485). The wizard
          lists only what actually answered, so you can confirm the bank.
          Nothing found means nothing is invented — add it by hand or
          finish and add it later.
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
            No {kind} found on this scan — nothing answered. Check the wiring and try again, or add it by hand below.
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
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
    </section>
  {:else if step === 'generator'}
    <section class="panel">
      <h2>Generator?</h2>
      <p>Do you have a generator connected to this system?</p>
      <div class="actions gen-actions">
        <button class="btn" class:primary={hasGenerator === true} onclick={() => (hasGenerator = true)}>Yes</button>
        <button class="btn" class:primary={hasGenerator === false} onclick={() => (hasGenerator = false)}>No generator</button>
      </div>
      <p class="fine">
        That is all setup asks. Auto-start (AGS) and dry-contact detail
        live in Settings → Power → Generator, and generator control
        stays locked/read-only until the wiring is verified on real
        hardware.
      </p>
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next} disabled={hasGenerator === null}>Continue →</button>
      </div>
    </section>
  {:else if step === 'confirm'}
    <section class="panel">
      <h2>Confirm</h2>
      <p>Check what setup found before it goes live:</p>
      <ul class="summary">
        <li>Phone paired: <strong>{claimed ? 'Yes' : 'Not yet'}</strong></li>
        <li>
          Passwords:
          <strong>
            {[
              osPwDone ? 'OS changed' : null,
              hotspotPwDone ? 'hotspot changed' : null
            ]
              .filter(Boolean)
              .join(', ') || 'Kept as shipped'}
          </strong>
        </li>
        {#if softapActive || wifiSsid}
          <li>Home Wi-Fi: <strong>{wifiSkipped ? 'Skipped for now' : wifiSsid ? wifiSsid : 'Not entered'}</strong></li>
        {/if}
        <li>App installed: <strong>{isStandalone || installDone ? 'Yes' : 'Not yet — browser menu → Install app'}</strong></li>
        <li>
          Remote access:
          <strong>
            {tsLogin?.state === 'connected'
              ? `Tailscale (${tsLogin.tailnet ?? 'joined'})`
              : tsSkipped
                ? 'Skipped — local only, set up later in Settings'
                : 'Not set up'}
          </strong>
        </li>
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
            {hasGenerator === true
              ? 'Yes — AGS detail in Settings → Power'
              : hasGenerator === false
                ? 'No'
                : 'Not answered'}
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
      <h2>Live data</h2>
      <p>
        Setup is done{claimedSite ? ` for ${claimedSite}` : ''}. Your dashboard
        now shows live solar, battery and load data — updated every 2 seconds
        over the local connection.
      </p>
      <div class="actions">
        <a class="btn primary" href="/">Open the live dashboard →</a>
        {#if tsLogin?.state !== 'connected'}
          <a class="btn" href="/?tailnet=1">Set up remote access</a>
        {/if}
      </div>
      <p class="fine">
        If the dashboard shows “Connecting…”, the Pi may still be joining
        your Wi-Fi — give it a minute, then refresh.
      </p>
    </section>
  {/if}
</div>
</FirstBootShell>

<style>
  .wizard {
    max-width: 640px;
    margin: 0 auto;
    padding: 24px 16px 48px;
    display: grid;
    gap: 16px;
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
    border-radius: 0;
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
  .ts-wait {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    flex-wrap: wrap;
  }
  .ts-qr {
    width: 180px;
    height: 180px;
    background: #fff;
    padding: 8px;
  }
  .gen-actions {
    justify-content: flex-start;
  }
  .gen-actions .btn {
    min-width: 140px;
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
    border-radius: 0;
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
    border-radius: 0;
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
