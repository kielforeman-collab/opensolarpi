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
    /** Step 2: verify a 6-digit code; resolves with an optional fresh session token
     *  plus the single-use recovery codes, shown exactly once. */
    enable: (code: string) => Promise<{ token?: string; recovery_codes?: string[] }>;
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
  /** Recovery codes from a successful enable — shown once, never again. */
  let recoveryCodes = $state<string[] | null>(null);
  let pendingToken = $state<string | undefined>(undefined);
  let copied = $state(false);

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
      if (res?.recovery_codes?.length) {
        // Don't finish yet: the admin must see and save the recovery codes
        // first — they are the only way back in if the authenticator app is
        // lost, and the server will never show them again.
        recoveryCodes = res.recovery_codes;
        pendingToken = res?.token;
        msg = 'Authenticator app linked — two-factor sign-in is now on. Save these recovery codes first.';
        msgError = false;
      } else {
        msg = 'Authenticator app linked — two-factor sign-in is now on.';
        msgError = false;
        onEnabled(res?.token);
      }
    } catch (e: any) {
      msg = e?.message ?? 'Could not verify code';
      msgError = true;
    } finally {
      busy = false;
    }
  }

  async function copyRecoveryCodes() {
    if (!recoveryCodes) return;
    try {
      await navigator.clipboard.writeText(recoveryCodes.join('\n'));
      copied = true;
    } catch {
      msg = 'Copy failed — write the codes down by hand.';
      msgError = true;
    }
  }

  function confirmSaved() {
    onEnabled(pendingToken);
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
  {:else if recoveryCodes}
    <div
      style="border:1px solid var(--danger); border-radius:8px; padding:12px; margin-bottom:10px;"
    >
      <div style="font-weight:600; margin-bottom:6px;">Save your recovery codes</div>
      <p class="kpi-meta" style="margin-bottom:10px;">
        If you lose your authenticator app, these codes are the only way back
        in — each works once, in place of a 6-digit code, at sign-in. They are
        shown <strong>once</strong> and never again. Store them somewhere safe
        (password manager, printed and filed away).
      </p>
      <div class="mono" style="display:grid; grid-template-columns:1fr 1fr; gap:4px 16px; margin-bottom:10px;">
        {#each recoveryCodes as rc}
          <div>{rc}</div>
        {/each}
      </div>
      <div style="display:flex; gap:8px; flex-wrap:wrap;">
        <button class="btn sm" onclick={copyRecoveryCodes}>
          {copied ? 'Copied ✓' : 'Copy All Codes'}
        </button>
        <button class="btn sm primary" onclick={confirmSaved}>
          I've Saved My Recovery Codes
        </button>
      </div>
    </div>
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
