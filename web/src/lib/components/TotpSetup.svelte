<script lang="ts">
  import { onMount } from 'svelte';
  import type { TotpSetupData } from '../types';

  let {
    setup,
    enable,
    onEnabled,
    onCancel,
    accountLabel = 'OpenSolarPi admin'
  }: {
    /** Step 1: returns the fresh secret, otpauth URI and QR SVG. */
    setup: () => Promise<TotpSetupData>;
    /** Step 2: verify a 6-digit code; resolves with an optional fresh session token. */
    enable: (code: string) => Promise<{ token?: string }>;
    onEnabled: (freshToken?: string) => void;
    onCancel?: () => void;
    accountLabel?: string;
  } = $props();

  let data = $state<TotpSetupData | null>(null);
  let code = $state('');
  let busy = $state(false);
  let loading = $state(true);
  let msg = $state<string | null>(null);
  let msgError = $state(false);

  onMount(async () => {
    try {
      data = await setup();
    } catch (e: any) {
      msg = e?.message ?? 'Could not start authenticator setup';
      msgError = true;
    } finally {
      loading = false;
    }
  });

  async function verify() {
    if (!code.trim() || busy) return;
    busy = true;
    msg = null;
    try {
      const res = await enable(code.trim());
      msg = 'Authenticator app linked — two-factor sign-in is now on.';
      msgError = false;
      onEnabled(res?.token);
    } catch (e: any) {
      msg = e?.message ?? 'Could not verify code';
      msgError = true;
    } finally {
      busy = false;
    }
  }
</script>

<div class="subbox" style="margin-bottom:14px;">
  <div class="panel-title" style="margin-bottom:6px;">Set Up Authenticator App</div>
  <p class="kpi-meta" style="margin-bottom:10px;">
    Scan the code with Google Authenticator (or any TOTP app), then enter the
    6-digit code it shows. Two-factor sign-in only turns on after a correct
    code — until then, nothing changes.
  </p>
  {#if loading}
    <p class="kpi-meta">Generating your authenticator code…</p>
  {:else if data}
    {#if data.qr_svg}
      <div class="totp-qr">
        <img
          src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(data.qr_svg)}`}
          alt="Authenticator QR code"
        />
      </div>
    {/if}
    <div class="kpi-meta mono" style="margin-bottom:4px;">
      Account: <strong>{accountLabel}</strong>
    </div>
    <div class="kpi-meta mono" style="margin-bottom:10px;">
      Can't scan? Enter this secret manually: <strong>{data.secret}</strong>
    </div>
    <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
      <input
        class="input mono"
        style="width:140px;"
        bind:value={code}
        placeholder="6-digit code"
        inputmode="numeric"
        maxlength="6"
        onkeydown={(e) => e.key === 'Enter' && verify()}
      />
      <button class="btn sm primary" onclick={verify} disabled={busy || !code.trim()}>
        {busy ? 'Verifying…' : 'Verify & Enable 2FA'}
      </button>
      {#if onCancel}
        <button class="btn sm" onclick={onCancel}>Cancel</button>
      {/if}
    </div>
  {/if}
  {#if msg}
    <p
      class="kpi-meta mono"
      style="color:{msgError ? 'var(--danger)' : 'var(--battery)'}; margin-top:10px; margin-bottom:0;"
    >
      {msg}
    </p>
  {/if}
</div>

<style>
  .totp-qr {
    background: #fff;
    border-radius: 8px;
    padding: 10px;
    width: fit-content;
    margin-bottom: 10px;
  }
  .totp-qr img {
    display: block;
    width: 180px;
    height: 180px;
  }
</style>
