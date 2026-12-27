<script lang="ts">
  /**
   * First-boot pair screen, served at /setup (Dec 11 2026 redesign).
   *
   * Panel/Pi surface: large onboarding QR (daemon-rendered, EcLevel H
   * + Starfleet-delta emblem), claim code in large type, live state
   * waiting → phone connected → claimed. Phone surface: the scanned
   * plain link auto-reads the claim — no typing, no password.
   *
   * What is deliberately NOT here anymore: the admin-password panel
   * (password is an optional Settings fallback since PR #88; first
   * boot never asks) and the Tailscale panel (remote access is a
   * later, skippable wizard step, after PWA install). After claiming,
   * the phone continues into the guided wizard (Secure → Wi-Fi if
   * SoftAP → install → Tailscale → detection → generator yes/no).
   *
   * Claim code/QR rotate every 10 minutes while unclaimed (daemon
   * enforces); the expiry is shown honestly. `?demo=1` renders with
   * labelled sample data.
   */
  import { onMount, onDestroy } from 'svelte';
  import { claimOnboard, fetchSetupState } from '../api';
  import { saveEdgeToken } from '../connection';
  import { claimExpiryLabel } from '../firstBoot';
  import {
    isPayloadExpired,
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload
  } from '../onboarding';
  import FirstBootShell from './FirstBootShell.svelte';
  import QrScanner from './QrScanner.svelte';
  import type { SetupStateResponse } from '../types';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  const DEMO_STATE: SetupStateResponse = {
    claimed: false,
    site_id: 'demo-site',
    site_name: 'Demo Pi',
    claim_code: 'OSP-7K2Q-9X4M',
    claim_expires_at_unix: Math.floor(Date.now() / 1000) + 600,
    pairing_qr_svg: null,
    host: 'opensolar.local',
    lan_ip: '192.168.1.42',
    softap_active: false,
    onboarding_payload:
      'http://192.168.1.42:8080/setup?v=1&host=opensolar.local&ip=192.168.1.42&site=demo-site&pub=DEMOKEY&claim=OSP-7K2Q-9X4M&exp=1893456000'
  };

  type Phase = 'waiting' | 'connected' | 'done';
  let phase = $state<Phase>('waiting');
  let setupState = $state<SetupStateResponse | null>(null);
  let loadError = $state<string | null>(null);
  let daemonUnreachable = $state(false);
  let nowUnix = $state(Math.floor(Date.now() / 1000));

  let typedCode = $state('');
  let claimBusy = $state(false);
  let claimError = $state<string | null>(null);
  let showScanner = $state(false);
  let scannerNote = $state<string | null>(null);
  let claimedSiteName = $state<string | null>(null);

  let pollTimer: ReturnType<typeof setInterval> | null = null;

  const claimCode = $derived(setupState?.claim_code ?? null);
  const expiryLabel = $derived(claimExpiryLabel(setupState?.claim_expires_at_unix, nowUnix));

  async function refresh() {
    if (demoMode) {
      setupState = DEMO_STATE;
      return;
    }
    try {
      const s = await fetchSetupState();
      setupState = s;
      daemonUnreachable = false;
      loadError = null;
      if (s.claimed) phase = 'done';
    } catch (e: any) {
      daemonUnreachable = true;
      loadError = e?.message ?? 'Could not reach the daemon';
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
        claimError =
          res.error ??
          'Claim failed — the code may have refreshed (it rotates every 10 minutes). Scan the current QR and try again.';
        await refresh();
        return;
      }
      const deviceToken = res.device_token ?? res.owner_token;
      if (deviceToken) saveEdgeToken(deviceToken);
      claimedSiteName = res.site_name ?? setupState?.site_name ?? null;
      phase = 'connected';
      await refresh();
      phase = 'done';
    } catch (e: any) {
      claimError = e?.message ?? 'Claim failed';
    } finally {
      claimBusy = false;
    }
  }

  function handleScan(text: string) {
    showScanner = false;
    const parsed = parseOnboardingPayload(text);
    if (parsed?.claim) {
      void doClaim(parsed.claim);
      return;
    }
    const m = text.match(/claim=([A-Za-z0-9-]+)/i);
    void doClaim(m ? decodeURIComponent(m[1]) : text);
  }

  function goWizard() {
    window.location.href = '/?wizard=1';
  }

  /**
   * The QR is a plain web link to this page carrying the pairing
   * parameters. When the phone camera opens it, claim straight away —
   * that scan was the user's intent, and no code should need typing.
   * The claim is stripped from the URL first so it does not linger in
   * history. Runs once, only while the daemon reports unclaimed.
   */
  async function claimFromScannedLink() {
    if (demoMode || typeof window === 'undefined') return;
    const parsed = parseOnboardingPayload(window.location.href);
    if (!parsed?.claim) return;
    window.history.replaceState(null, '', window.location.pathname);
    if (isPayloadExpired(parsed)) {
      claimError = 'That setup link has expired — scan the fresh QR on the Pi screen.';
      return;
    }
    await refresh();
    if (setupState?.claimed) return;
    typedCode = parsed.claim;
    await doClaim(parsed.claim);
  }

  onMount(() => {
    void refresh();
    void claimFromScannedLink();
    pollTimer = setInterval(() => {
      nowUnix = Math.floor(Date.now() / 1000);
      if (phase === 'waiting') void refresh();
    }, 3000);
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
  });
</script>

<FirstBootShell title="Set up your Pi">
  <div class="setup-screen">
    <p class="lede">
      Point your phone at the code below and everything just gets set up —
      no password to type, no terminal, no config files.
    </p>

    {#if daemonUnreachable && !demoMode}
      <div class="notice warn" role="alert">
        Could not reach the daemon ({loadError ?? 'connection failed'}). This
        screen needs the Pi’s daemon on <span class="mono">:8080</span> — check
        the Pi is running, then refresh.
      </div>
    {/if}
    {#if demoMode}
      <div class="notice">Demo preview — sample claim code and placeholder QR. No daemon connected.</div>
    {/if}

    {#if phase === 'done'}
      <section class="panel done-panel">
        <h2>✓ You’re the owner{claimedSiteName ? ` of ${claimedSiteName}` : ''}</h2>
        <p>
          This Pi is claimed. Your phone now holds the owner credential — no
          password was ever typed. Next, guided setup secures the default
          passwords, installs the app, offers remote access, and finds your
          inverter and batteries.
        </p>
        <div class="actions">
          <button class="btn primary" onclick={goWizard}>Continue to guided setup →</button>
        </div>
        <p class="fine">
          The QR and claim code are never shown again without signing in.
          “Add another phone” lives in Settings → Connections.
        </p>
      </section>
    {:else}
      <section class="panel qr-panel" aria-label="Onboarding QR code">
        <div class="phase-line" role="status">
          <span class="phase-dot" class:on={phase === 'connected'}></span>
          {#if phase === 'waiting'}
            <strong>Waiting for your phone…</strong>
          {:else}
            <strong>Phone connected — finishing up…</strong>
          {/if}
        </div>

        {#if setupState?.pairing_qr_svg}
          <div class="qr-box big-qr">
            <img
              src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(setupState.pairing_qr_svg)}`}
              alt="Onboarding QR code — scan with your phone"
            />
          </div>
        {:else}
          <div class="qr-box big-qr placeholder-qr" aria-label="QR code placeholder">
            <div class="qr-grid" aria-hidden="true"></div>
            <span>{demoMode ? 'Demo QR placeholder' : 'QR unavailable — daemon not reachable'}</span>
          </div>
        {/if}

        {#if claimCode}
          <div class="claim-code" aria-label="Claim code">{claimCode}</div>
          <p class="claim-sub">
            No camera? Type this code in the box below.
            {#if expiryLabel}· Code {expiryLabel} (rotates every 10 minutes){/if}
          </p>
        {/if}

        <div class="actions">
          <button class="btn" onclick={() => (showScanner = !showScanner)}>
            {showScanner ? 'Hide scanner' : 'Scan a code with this device’s camera'}
          </button>
        </div>
        {#if showScanner}
          <QrScanner onScan={handleScan} onUnavailable={(reason) => (scannerNote = reason)} />
          {#if scannerNote}<p class="fine">{scannerNote}</p>{/if}
        {/if}

        <form
          class="claim-form"
          onsubmit={(e) => {
            e.preventDefault();
            void doClaim(typedCode);
          }}
        >
          <label for="setup-claim-code">Or type the claim code</label>
          <div class="claim-row">
            <input
              id="setup-claim-code"
              class="input mono claim-input"
              bind:value={typedCode}
              placeholder="OSP-XXXX-XXXX"
              autocomplete="off"
              autocapitalize="characters"
              maxlength="13"
            />
            <button class="btn primary" type="submit" disabled={claimBusy}>
              {claimBusy ? 'Claiming…' : 'Claim this Pi'}
            </button>
          </div>
          {#if claimError}<p class="error" role="alert">{claimError}</p>{/if}
        </form>
      </section>
    {/if}

    <p class="fine">
      No phone and no local network? The bootstrap-token path remains for
      headless / SSH setup (one-time token at
      <span class="mono">/opt/opensolar/data/keys/admin.token</span>, valid
      24 h). The claim happens over LAN / SoftAP only, never over remote
      access, and the code is single-use.
    </p>
  </div>
</FirstBootShell>

<style>
  .setup-screen {
    max-width: 640px;
    margin: 0 auto;
    padding: 24px 16px 48px;
    display: grid;
    gap: 16px;
  }
  .lede {
    color: var(--text-muted, #525b65);
    font-size: 15px;
    margin: 0;
  }
  .notice {
    border: 1px solid var(--border, rgba(17, 19, 21, 0.09));
    padding: 10px 12px;
    font-size: 13px;
  }
  .notice.warn {
    border-color: var(--danger, #e5484d);
  }
  .qr-panel {
    text-align: center;
  }
  .phase-line {
    display: flex;
    gap: 8px;
    align-items: center;
    justify-content: center;
    margin-bottom: 12px;
  }
  .phase-dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--solar, #b45309);
    animation: pulse 1.6s infinite;
  }
  .phase-dot.on {
    background: var(--battery, #46c98e);
    animation: none;
  }
  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.35; }
  }
  .qr-box {
    width: 264px;
    height: 264px;
    padding: 12px;
    background: #ffffff;
    margin: 0 auto;
  }
  .qr-box img {
    width: 100%;
    height: 100%;
    display: block;
  }
  .big-qr {
    width: min(320px, 86vw);
    height: min(320px, 86vw);
  }
  .placeholder-qr {
    display: grid;
    place-items: center;
    color: #555;
    font-size: 13px;
    gap: 8px;
  }
  .qr-grid {
    width: 180px;
    height: 180px;
    background-image:
      linear-gradient(45deg, #ddd 25%, transparent 25%, transparent 75%, #ddd 75%),
      linear-gradient(45deg, #ddd 25%, transparent 25%, transparent 75%, #ddd 75%);
    background-size: 24px 24px;
    background-position: 0 0, 12px 12px;
    border: 2px solid #ccc;
  }
  .claim-code {
    font-family: var(--font-mono, monospace);
    font-size: 34px;
    font-weight: 700;
    letter-spacing: 0.08em;
    margin-top: 16px;
  }
  .claim-sub {
    color: var(--text-muted, #525b65);
    font-size: 13px;
    margin: 4px 0 0;
  }
  .actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    justify-content: center;
    margin-top: 16px;
  }
  .claim-form {
    text-align: left;
    margin-top: 18px;
    display: grid;
    gap: 6px;
  }
  .claim-row {
    display: flex;
    gap: 8px;
  }
  .claim-input {
    flex: 1;
    font-size: 18px;
    text-transform: uppercase;
  }
  .error {
    color: var(--danger, #e5484d);
    font-size: 13px;
    margin: 4px 0 0;
  }
  .fine {
    color: var(--text-muted, #525b65);
    font-size: 12.5px;
  }
  .done-panel h2 {
    margin-top: 0;
  }
</style>
