<script lang="ts">
  /**
   * Phase 1 #9 — web first-run screen, served at /setup
   * (http://opensolar.local:8080/setup). Same content as the egui
   * first-run screen: big onboarding QR, claim code in large type, live
   * state waiting → connected → done, and a typed-claim-code fallback.
   *
   * The QR is rendered by the DAEMON (GET /api/v1/setup/onboarding-qr.svg,
   * EcLevel H + emblem variant) — this screen never re-implements QR
   * rendering for the onboarding payload. The Tailscale login URL is the
   * one exception: the plan (Phase 1b #3) calls for a QR rendered in the
   * UI, so that one is drawn client-side with `qrcode`.
   *
   * Shows only when the daemon reports unclaimed (GET /api/v1/setup/state).
   * `?demo=1` renders the same screen with sample data so the layout can
   * be previewed / screenshotted without a daemon.
   */
  import { onMount, onDestroy } from 'svelte';
  import {
    claimOnboard,
    fetchEdgeAuthStatus,
    fetchSetupState,
    fetchTailscaleLoginStatus,
    setupEdgeAdmin,
    startTailscaleLogin
  } from '../api';
  import { saveEdgeToken } from '../connection';
  import {
    isPayloadExpired,
    isValidClaimCode,
    normaliseClaimCode,
    parseOnboardingPayload,
    tailnetDashboardUrl,
    type TailnetInfo
  } from '../onboarding';
  import QrScanner from './QrScanner.svelte';
  import type { SetupStateResponse, TailscaleLoginStatus } from '../types';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  const DEMO_STATE: SetupStateResponse = {
    claimed: false,
    site_id: 'demo-site',
    site_name: 'Demo Pi',
    claim_code: 'OSP-7K2Q-9X4M',
    claim_expires_at_unix: Math.floor(Date.now() / 1000) + 3600,
    pairing_qr_svg: null,
    host: 'opensolar.local',
    lan_ip: '192.168.1.42',
    softap_active: false,
    onboarding_payload:
      'http://192.168.1.42:8080/setup?v=1&host=opensolar.local&ip=192.168.1.42&site=demo-site&pub=DEMOKEY&claim=OSP-7K2Q-9X4M&exp=1893456000'
  };

  type Phase = 'waiting' | 'connected' | 'done';
  let phase = $state<Phase>('waiting');
  let state = $state<SetupStateResponse | null>(null);
  let loadError = $state<string | null>(null);
  let daemonUnreachable = $state(false);

  let typedCode = $state('');
  let claimBusy = $state(false);
  let claimError = $state<string | null>(null);
  let showScanner = $state(false);
  let scannerNote = $state<string | null>(null);
  let claimedSiteName = $state<string | null>(null);

  // Phase 2 #14 — token-free first-boot admin setup on this screen.
  // The daemon already accepts a password with no bootstrap token from
  // the local network inside the 24h first-boot window; this panel is
  // the UI for it, so a headless user on a laptop never has to read the
  // token file (or open a terminal) to set the admin password.
  let authSetupRequired = $state<boolean | null>(null);
  let authLocalAvailable = $state(false);
  let adminPw = $state('');
  let adminPw2 = $state('');
  let adminSetupBusy = $state(false);
  let adminSetupError = $state<string | null>(null);
  let adminSetupDone = $state(false);

  async function refreshAuthStatus() {
    if (demoMode) {
      authSetupRequired = true;
      authLocalAvailable = true;
      return;
    }
    try {
      const st = await fetchEdgeAuthStatus();
      authSetupRequired = st.setup_required;
      authLocalAvailable = st.local_setup_available;
    } catch {
      // Auth status is best-effort here — the claim flow still works
      // without it; the panel just stays hidden.
      authSetupRequired = null;
    }
  }

  async function doAdminSetup() {
    if (adminPw.length < 8) {
      adminSetupError = 'Password must be at least 8 characters long.';
      return;
    }
    if (adminPw !== adminPw2) {
      adminSetupError = 'Passwords do not match.';
      return;
    }
    adminSetupBusy = true;
    adminSetupError = null;
    try {
      if (demoMode) {
        adminSetupDone = true;
        return;
      }
      const res = await setupEdgeAdmin(adminPw);
      if (res.token) saveEdgeToken(res.token);
      adminSetupDone = true;
      authSetupRequired = false;
    } catch (e: any) {
      adminSetupError = e?.message ?? 'Could not set the admin password.';
    } finally {
      adminSetupBusy = false;
    }
  }

  // Tailscale interactive login (Phase 1b #2/#3)
  let tsLogin = $state<TailscaleLoginStatus | null>(null);
  let tsLoginQr = $state<string | null>(null);
  let tsBusy = $state(false);
  let tsError = $state<string | null>(null);

  let pollTimer: ReturnType<typeof setInterval> | null = null;

  const claimCode = $derived(state?.claim_code ?? null);
  const claimExpiresIn = $derived.by(() => {
    if (!state?.claim_expires_at_unix) return null;
    const mins = Math.max(0, Math.round((state.claim_expires_at_unix - Date.now() / 1000) / 60));
    return mins >= 60 ? `expires in ${Math.floor(mins / 60)}h ${mins % 60}m` : `expires in ${mins}m`;
  });

  async function refresh() {
    if (demoMode) {
      state = DEMO_STATE;
      return;
    }
    try {
      const s = await fetchSetupState();
      state = s;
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
        claimError = res.error ?? 'Claim failed — check the code and try again.';
        return;
      }
      const deviceToken = res.device_token ?? res.owner_token;
      if (deviceToken) saveEdgeToken(deviceToken);
      claimedSiteName = res.site_name ?? state?.site_name ?? null;
      phase = 'connected';
      // The code is single-use; confirm the daemon now reports claimed,
      // then move to done.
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
    // A scan of our own QR carries the claim in the setup-link payload;
    // a bare code scan works too.
    const m = text.match(/claim=([A-Za-z0-9-]+)/i);
    void doClaim(m ? decodeURIComponent(m[1]) : text);
  }

  async function handleTailscaleStart() {
    tsBusy = true;
    tsError = null;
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
          width: 264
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
        const info: TailnetInfo = {
          dnsName: tsLogin.dns_name,
          ipAddresses: tsLogin.ip_addresses,
          tailnet: tsLogin.tailnet
        };
        try {
          localStorage.setItem('opensolarpi_tailnet_v1', JSON.stringify(info));
        } catch {
          // ignore storage errors
        }
      }
    } catch {
      // keep polling; a transient failure is not a login failure
    }
  }

  function goWizard() {
    window.location.href = '/?wizard=1';
  }

  function goTailnet() {
    window.location.href = '/?tailnet=1';
  }

  /**
   * The QR is a plain web link to this page carrying the pairing
   * parameters (`/setup?v=1&…&claim=OSP-XXXX-XXXX&exp=…`). When the
   * phone camera opens it, claim straight away — that scan was the
   * user's intent, and no code should need typing. The claim is
   * stripped from the URL first so it does not linger in history.
   * Runs once, only while the daemon still reports unclaimed.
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
    if (state?.claimed) return;
    typedCode = parsed.claim;
    await doClaim(parsed.claim);
  }

  onMount(() => {
    void refresh();
    void claimFromScannedLink();
    void refreshAuthStatus();
    pollTimer = setInterval(() => {
      if (phase === 'waiting') void refresh();
      void pollTailscale();
    }, 3000);
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
  });

  const tailnetUrl = $derived(
    tsLogin && tsLogin.state === 'connected'
      ? tailnetDashboardUrl({ dnsName: tsLogin.dns_name, ipAddresses: tsLogin.ip_addresses })
      : null
  );
</script>

<div class="setup-screen">
  <header class="setup-head">
    <div class="brand">OpenSolarPi</div>
    <h1>Set up your Pi</h1>
    <p class="lede">
      Point your phone at the code below and everything just gets set up —
      no password to type, no terminal, no config files.
    </p>
  </header>

  {#if daemonUnreachable && !demoMode}
    <div class="notice warn" role="alert">
      Could not reach the daemon ({loadError ?? 'connection failed'}). This
      screen needs the Pi’s daemon on <span class="mono">:8080</span> — check
      the Pi is running, then refresh. The layout below is still shown so
      you can see what first boot looks like.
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
        password was ever typed. Next: connect it to your home Wi-Fi and let
        it find your inverter, batteries and generator.
      </p>
      <div class="actions">
        <button class="btn primary big" onclick={goWizard}>Continue to guided setup →</button>
        <button class="btn big" onclick={goTailnet}>Remote access (Tailscale)</button>
      </div>
      <p class="fine">
        The QR and claim code are never shown again without signing in.
        “Add another phone” lives in Settings → Remote &amp; Sites.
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

      {#if state?.pairing_qr_svg}
        <div class="qr-box big-qr">
          <img
            src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(state.pairing_qr_svg)}`}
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
          No camera? Type this 8-character code in the box below.
          {#if claimExpiresIn}· {claimExpiresIn}{/if}
        </p>
      {/if}

      <div class="actions">
        <button class="btn" onclick={() => (showScanner = !showScanner)}>
          {showScanner ? 'Hide scanner' : 'Scan a code with this device’s camera'}
        </button>
      </div>
      {#if showScanner}
        <QrScanner
          onScan={handleScan}
          onUnavailable={(reason) => (scannerNote = reason)}
        />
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

      {#if state?.onboarding_payload}
        <details class="fine">
          <summary>Payload details (for debugging)</summary>
          <code class="mono payload">{state.onboarding_payload}</code>
        </details>
      {/if}
    </section>

    <section class="panel" aria-label="Set the admin password">
      <h2>No phone? Set the admin password here</h2>
      {#if adminSetupDone}
        <p>
          ✓ Admin password set and you’re signed in. The claim code above
          still pairs your phone whenever you’re ready.
        </p>
        <div class="actions">
          <button class="btn primary big" onclick={goWizard}>Continue to guided setup →</button>
        </div>
      {:else if authSetupRequired === null}
        <p class="fine">Checking whether this Pi still needs an admin password…</p>
      {:else if !authSetupRequired}
        <p>An admin password is already set — sign in from the dashboard to manage this Pi.</p>
        <div class="actions">
          <a class="btn primary big" href="/">Open the dashboard →</a>
        </div>
      {:else if !authLocalAvailable}
        <p>
          This Pi has no admin password yet, but password setup from this
          device isn’t available right now — open this page from a device
          on your home network within 24 hours of first boot, and the
          password form appears here. (The QR claim above works from
          anywhere on the local network in the meantime.)
        </p>
      {:else}
        <p>
          You’re on the local network, so you can set the admin password
          right here — no token file, no terminal, no copying keys. This is
          the same password the dashboard asks for when you sign in.
        </p>
        <form
          onsubmit={(e) => {
            e.preventDefault();
            void doAdminSetup();
          }}
        >
          <div class="claim-row" style="margin-bottom:8px;">
            <input
              class="input"
              type="password"
              placeholder="New admin password (min 8 chars)"
              bind:value={adminPw}
              autocomplete="new-password"
            />
          </div>
          <div class="claim-row">
            <input
              class="input"
              type="password"
              placeholder="Confirm admin password"
              bind:value={adminPw2}
              autocomplete="new-password"
            />
            <button class="btn primary" type="submit" disabled={adminSetupBusy}>
              {adminSetupBusy ? 'Setting…' : 'Set admin password'}
            </button>
          </div>
          {#if adminSetupError}<p class="error" role="alert">{adminSetupError}</p>{/if}
        </form>
      {/if}
    </section>

    <section class="panel" aria-label="Remote access with Tailscale">
      <h2>Remote access — no extra steps</h2>
      <p>
        The same scan sets up remote access. Sign in with Google once and
        this Pi joins your private Tailscale network; your phone joins the
        same one and reaches the Pi at home and away over direct WireGuard.
        No key to paste, no account form — one Google tap creates your free
        private network.
      </p>
      {#if !tsLogin}
        <button class="btn primary" onclick={handleTailscaleStart} disabled={tsBusy}>
          {tsBusy ? 'Starting…' : 'Sign in with Google — join my tailnet'}
        </button>
        {#if tsError}<p class="error" role="alert">{tsError}</p>{/if}
      {:else if tsLogin.state === 'waiting' || tsLogin.state === 'waiting_for_approval'}
        <div class="ts-wait">
          {#if tsLoginQr}
            <div class="qr-box">
              <img src={tsLoginQr} alt="Tailscale login QR code — scan with your phone" />
            </div>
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
                (or scan the QR). It expires shortly — use Refresh if it lapses.
              </p>
            {/if}
            <button class="btn sm" onclick={handleTailscaleStart}>Refresh login QR</button>
          </div>
        </div>
      {:else if tsLogin.state === 'connected'}
        <p>
          ✓ This Pi joined <strong>{tsLogin.tailnet ?? 'your tailnet'}</strong>
          {#if tailnetUrl}
            — reach it at <a href={tailnetUrl}>{tailnetUrl}</a>
          {/if}
        </p>
        <button class="btn primary" onclick={goTailnet}>Set up remote access on your phone →</button>
      {:else if tsLogin.state === 'expired'}
        <p class="error">That sign-in link expired. Generate a fresh one:</p>
        <button class="btn primary" onclick={handleTailscaleStart}>Generate a new login QR</button>
      {:else}
        <p class="error">{tsLogin.detail ?? 'Tailscale login failed.'}</p>
        <button class="btn" onclick={handleTailscaleStart}>Try again</button>
      {/if}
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

<style>
  .setup-screen {
    max-width: 640px;
    margin: 0 auto;
    padding: 24px 16px 48px;
    display: grid;
    gap: 16px;
  }
  .setup-head .brand {
    font-weight: 700;
    letter-spacing: 0.04em;
    color: var(--solar, #ffb000);
  }
  .setup-head h1 {
    font-size: 30px;
    margin: 6px 0 4px;
  }
  .lede {
    color: var(--text-muted, #888);
    font-size: 15px;
    margin: 0;
  }
  .notice {
    border: 1px solid var(--border, #333);
    border-radius: 10px;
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
    background: var(--solar, #ffb000);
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
    border-radius: 12px;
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
    border-radius: 6px;
  }
  .claim-code {
    font-family: var(--font-mono, monospace);
    font-size: 34px;
    font-weight: 700;
    letter-spacing: 0.08em;
    margin-top: 16px;
  }
  .claim-sub {
    color: var(--text-muted, #888);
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
    color: var(--text-muted, #888);
    font-size: 12.5px;
  }
  .payload {
    word-break: break-all;
    font-size: 11px;
  }
  .ts-wait {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    flex-wrap: wrap;
    text-align: left;
  }
  .ts-wait .qr-box {
    width: 180px;
    height: 180px;
    margin: 0;
  }
  .done-panel h2 {
    margin-top: 0;
  }
  .btn.big {
    padding: 12px 18px;
    font-size: 15px;
  }
</style>
