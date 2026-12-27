<script lang="ts">
  // Setup wizard TailscaleStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import { type TailscaleLoginStatus } from '../../types';
  import { startTailscaleLogin } from '../../api';
  let {
    back,
    demoMode,
    next,
    tsBusy = $bindable(),
    tsDashboardUrl,
    tsError = $bindable(),
    tsLogin = $bindable(),
    tsLoginQr = $bindable(),
    tsSkipped = $bindable(),
  }: {
    back: () => void;
    demoMode: boolean;
    next: () => void;
    tsBusy: boolean;
    tsDashboardUrl: any;
    tsError: string | null;
    tsLogin: TailscaleLoginStatus | null;
    tsLoginQr: string | null;
    tsSkipped: boolean;
  } = $props();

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
</script>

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
