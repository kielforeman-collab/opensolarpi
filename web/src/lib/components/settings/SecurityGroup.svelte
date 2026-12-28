<script lang="ts">
  // Settings security group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type GoogleConfigInfo,
    type PairedDeviceInfo,
    type TotpRecoveryCodeInfo
  } from '../../types';
  import TotpSetup from '../TotpSetup.svelte';

  import {
    changeHotspotPassword,
    changeOsPassword,
    deleteGoogleConfig,
    disableEdgeTotp,
    enableEdgeTotp,
    fetchGoogleConfig,
    fetchPairedDevices,
    fetchTotpRecoveryCodes,
    regenerateTotpRecoveryCodes,
    revokePairedDevice,
    revokeTotpRecoveryCodes,
    saveGoogleConfig,
    setupEdgeAdmin,
    setupEdgeTotp
  } from '../../api';
  import {
    saveEdgeToken
  } from '../../connection';
  import SettingsPanel from './SettingsPanel.svelte';

  let {
    busy = $bindable(),
    fallbackPassword = $bindable(),
    fallbackPasswordConfirm = $bindable(),
    claimFirstOpen,
    flash,
    googleAllowedEmail = $bindable(),
    googleClientId = $bindable(),
    googleClientSecret = $bindable(),
    googleConfig = $bindable(),
    googleMsg = $bindable(),
    googleRedirectUris = $bindable(),
    hotspotCurrentPw = $bindable(),
    hotspotNewPw = $bindable(),
    hotspotNewPw2 = $bindable(),
    hotspotPwMsg = $bindable(),
    osCurrentPw = $bindable(),
    osNewPw = $bindable(),
    osNewPw2 = $bindable(),
    osPwMsg = $bindable(),
    pairedDevices = $bindable(),
    passwordConfigured = $bindable(),
    recoveryCodes = $bindable(),
    recoveryCopied = $bindable(),
    recoveryMsg = $bindable(),
    recoveryNewCodes = $bindable(),
    recoveryPassword = $bindable(),
    recoveryRemaining = $bindable(),
    securityMsg = $bindable(),
    totpDisablePassword = $bindable(),
    totpEnabled = $bindable(),
    totpKey = $bindable(),
  }: {
    busy: boolean;
    fallbackPassword: string;
    fallbackPasswordConfirm: string;
    /** True only for this group's first mount; claim inside the initial-fetch effect. */
    claimFirstOpen: () => boolean;
    flash: (msg: string, isError?: boolean) => void;
    googleAllowedEmail: string;
    googleClientId: string;
    googleClientSecret: string;
    googleConfig: GoogleConfigInfo | null;
    googleMsg: string | null;
    googleRedirectUris: string;
    hotspotCurrentPw: string;
    hotspotNewPw: string;
    hotspotNewPw2: string;
    hotspotPwMsg: string | null;
    osCurrentPw: string;
    osNewPw: string;
    osNewPw2: string;
    osPwMsg: string | null;
    pairedDevices: PairedDeviceInfo[] | null;
    passwordConfigured: boolean | null;
    recoveryCodes: TotpRecoveryCodeInfo[] | null;
    recoveryCopied: boolean;
    recoveryMsg: string | null;
    recoveryNewCodes: string[] | null;
    recoveryPassword: string;
    recoveryRemaining: number;
    securityMsg: string | null;
    totpDisablePassword: string;
    totpEnabled: boolean | null;
    totpKey: number;
  } = $props();

  // First-open lazy fetch: claim on mount (not on selection, which
  // precedes the lazy chunk resolving) so the first entry fetches.
  let firstOpenStarted = false;
  $effect(() => {
    if (firstOpenStarted) return;
    firstOpenStarted = true;
    if (!claimFirstOpen()) return;
    refreshPairedDevices();
    refreshGoogleConfig();
  });

  // Recovery codes chain off refreshPairedDevices only when TOTP is
  // already known enabled; if App's auth status lands after mount
  // (totpEnabled null -> true), fetch them then instead of never.
  let recoveryFetchAttempted = false;
  $effect(() => {
    if (!totpEnabled) {
      recoveryFetchAttempted = false;
      return;
    }
    if (recoveryCodes === null && !recoveryFetchAttempted) {
      recoveryFetchAttempted = true;
      refreshRecoveryCodes();
    }
  });

  function applyGoogleConfig(info: GoogleConfigInfo) {
    googleConfig = info;
    googleClientId = info.client_id ?? '';
    googleClientSecret = '';
    googleRedirectUris = info.redirect_uris.join('\n');
    googleAllowedEmail = info.allowed_email ?? '';
  }

  async function refreshGoogleConfig() {
    try {
      applyGoogleConfig(await fetchGoogleConfig());
    } catch {
      googleConfig = null;
    }
  }

  /** The redirect URI for the address this UI is open at right now. */
  function currentGoogleRedirectUri(): string {
    return `${location.origin}/api/v1/auth/google/callback`;
  }

  function addCurrentGoogleRedirectUri() {
    const uri = currentGoogleRedirectUri();
    const lines = googleRedirectUris.split('\n').map((l) => l.trim()).filter(Boolean);
    if (!lines.includes(uri)) lines.push(uri);
    googleRedirectUris = lines.join('\n');
  }

  async function handleSaveGoogleConfig() {
    if (busy) return;
    const redirectUris = googleRedirectUris
      .split(/[\n,;]/)
      .map((l) => l.trim())
      .filter(Boolean);
    if (!googleClientId.trim() || redirectUris.length === 0) {
      googleMsg = 'Enter the client ID and at least one redirect URI.';
      return;
    }
    busy = true;
    googleMsg = null;
    try {
      const info = await saveGoogleConfig({
        clientId: googleClientId,
        clientSecret: googleClientSecret,
        redirectUris,
        allowedEmail: googleAllowedEmail
      });
      applyGoogleConfig(info);
      googleMsg =
        'Google sign-in configured — the “Sign in with Google” button is now available. Register every redirect URI above in Google Cloud Console too.';
    } catch (e: any) {
      googleMsg = e?.message ?? 'Could not save the Google config.';
    } finally {
      busy = false;
    }
  }

  async function handleDeleteGoogleConfig() {
    if (busy) return;
    busy = true;
    googleMsg = null;
    try {
      const info = await deleteGoogleConfig();
      applyGoogleConfig(info);
      googleMsg = info.configured
        ? 'Saved config removed — the environment fallback is now in effect.'
        : 'Google sign-in config removed — the sign-in button is hidden again.';
    } catch (e: any) {
      googleMsg = e?.message ?? 'Could not remove the Google config.';
    } finally {
      busy = false;
    }
  }

  async function handleOsPasswordChange() {
    osPwMsg = null;
    if (!osCurrentPw || !osNewPw) return;
    if (osNewPw.length < 8) {
      flash('OS password must be at least 8 characters long.', true);
      return;
    }
    if (osNewPw !== osNewPw2) {
      flash('OS passwords do not match.', true);
      return;
    }
    busy = true;
    try {
      const res = await changeOsPassword({ currentPassword: osCurrentPw, newPassword: osNewPw });
      osPwMsg = res.message;
      osCurrentPw = '';
      osNewPw = '';
      osNewPw2 = '';
      flash('OS user password changed.');
    } catch (e: any) {
      if (e?.unavailable) {
        flash(
          'OS password change is not available on this install — the image helper is missing. Change it with `passwd` over SSH instead.',
          true
        );
      } else {
        flash(e?.message ?? 'Could not change the OS password.', true);
      }
    } finally {
      busy = false;
    }
  }

  async function handleHotspotPasswordChange() {
    hotspotPwMsg = null;
    if (!hotspotCurrentPw || !hotspotNewPw) return;
    if (hotspotNewPw.length < 8 || hotspotNewPw.length > 63) {
      flash('Hotspot password must be 8–63 characters long.', true);
      return;
    }
    if (hotspotNewPw !== hotspotNewPw2) {
      flash('Hotspot passwords do not match.', true);
      return;
    }
    busy = true;
    try {
      const res = await changeHotspotPassword({
        currentPassword: hotspotCurrentPw,
        newPassword: hotspotNewPw
      });
      hotspotPwMsg = res.message;
      hotspotCurrentPw = '';
      hotspotNewPw = '';
      hotspotNewPw2 = '';
      flash('Setup hotspot password changed.');
    } catch (e: any) {
      flash(e?.message ?? 'Could not change the hotspot password.', true);
    } finally {
      busy = false;
    }
  }

  async function refreshPairedDevices() {
    try {
      pairedDevices = await fetchPairedDevices();
    } catch {
      pairedDevices = null;
    }
    if (totpEnabled) await refreshRecoveryCodes();
  }

  async function handleRevokePairedDevice(id: string, name: string) {
    if (busy) return;
    busy = true;
    securityMsg = null;
    try {
      await revokePairedDevice(id);
      pairedDevices = await fetchPairedDevices();
      securityMsg = `Revoked ${name}. That device can no longer administer this Pi; re-pair it from the Remote settings QR if needed.`;
    } catch (e: any) {
      securityMsg = e?.message ?? 'Could not revoke that device.';
    } finally {
      busy = false;
    }
  }

  async function handleSetFallbackPassword() {
    if (busy) return;
    if (fallbackPassword.length < 8) {
      securityMsg = 'Password must be at least 8 characters long.';
      return;
    }
    if (fallbackPassword !== fallbackPasswordConfirm) {
      securityMsg = 'Passwords do not match.';
      return;
    }
    busy = true;
    securityMsg = null;
    try {
      await setupEdgeAdmin(fallbackPassword);
      fallbackPassword = '';
      fallbackPasswordConfirm = '';
      passwordConfigured = true;
      securityMsg = 'Optional admin password saved. Paired devices keep working as before.';
    } catch (e: any) {
      securityMsg = e?.message ?? 'Could not save the password.';
    } finally {
      busy = false;
    }
  }

  function fmtTs(ts: number | null | undefined): string {
    return ts ? new Date(ts * 1000).toLocaleString() : 'never';
  }

  async function refreshRecoveryCodes() {
    try {
      const res = await fetchTotpRecoveryCodes();
      recoveryCodes = res.codes;
      recoveryRemaining = res.remaining;
    } catch {
      recoveryCodes = null;
    }
  }

  async function handleRegenerateRecoveryCodes() {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      const res = await regenerateTotpRecoveryCodes(recoveryPassword);
      recoveryNewCodes = res.codes;
      recoveryCopied = false;
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg =
        'Fresh recovery codes generated — the old set no longer works. Save these now; they are shown once.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not regenerate recovery codes.';
    } finally {
      busy = false;
    }
  }

  async function handleRevokeRecoveryCode(id: string) {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      await revokeTotpRecoveryCodes(recoveryPassword, id);
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg = 'Recovery code revoked.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not revoke the recovery code.';
    } finally {
      busy = false;
    }
  }

  async function handleRevokeAllRecoveryCodes() {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      await revokeTotpRecoveryCodes(recoveryPassword);
      recoveryNewCodes = null;
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg =
        'All recovery codes revoked. Generate a fresh set below, or you will have no way back in if the authenticator app is lost.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not revoke the recovery codes.';
    } finally {
      busy = false;
    }
  }

  async function copyFreshRecoveryCodes() {
    if (!recoveryNewCodes) return;
    try {
      await navigator.clipboard.writeText(recoveryNewCodes.join('\n'));
      recoveryCopied = true;
    } catch {
      recoveryMsg = 'Copy failed — write the codes down by hand.';
    }
  }

  function handleTotpEnabled(freshToken?: string) {
    if (freshToken) saveEdgeToken(freshToken);
    totpEnabled = true;
    totpKey += 1;
    refreshRecoveryCodes();
    flash('Two-factor sign-in enabled for the Edge admin.');
  }

  async function handleTotpDisable() {
    if (!totpDisablePassword || busy) return;
    busy = true;
    try {
      const res = await disableEdgeTotp(totpDisablePassword);
      if (res.token) saveEdgeToken(res.token);
      totpEnabled = false;
      totpDisablePassword = '';
      flash('Two-factor sign-in disabled.');
    } catch (e: any) {
      flash(e?.message ?? 'Could not disable two-factor sign-in', true);
    } finally {
      busy = false;
    }
  }
</script>

    <SettingsPanel title="Paired Devices — Owner Credentials">
  {#snippet sub()}
            No password is needed day to day: each paired phone holds a
            device token that <em>is</em> the owner credential (stored on
            the Pi only as a SHA-512 hash). Revoke a lost phone here;
            re-pair from the QR in Remote settings — physical access to
            the Pi is the recovery path.
          {/snippet}
      {#if pairedDevices === null}
        <p class="kpi-meta">Loading paired devices…</p>
      {:else if pairedDevices.length === 0}
        <p class="kpi-meta">No paired devices yet — scan the first-run QR to pair your phone.</p>
      {:else}
        <div style="display:grid; gap:8px; margin-bottom:14px;">
          {#each pairedDevices as d}
            <div style="display:flex; gap:10px; align-items:center; flex-wrap:wrap;">
              <strong>{d.name}</strong>
              <span class="kpi-meta mono">credential v{d.credential_version} · {d.hash_alg}</span>
              <span class="kpi-meta">paired {fmtTs(d.created_at)} · last used {fmtTs(d.last_used_at)}</span>
              <button class="btn sm" onclick={() => handleRevokePairedDevice(d.id, d.name)} disabled={busy}>
                Revoke
              </button>
            </div>
          {/each}
        </div>
      {/if}
      <h3 style="margin:0 0 8px; font-size:14px;">Optional Admin Password (fallback)</h3>
      <p class="kpi-meta" style="margin-bottom:10px;">
        {#if passwordConfigured}
          A fallback password is set. Replace it below; paired devices are unaffected.
        {:else}
          No fallback password is set — paired devices are the only credential.
          Setting one is optional and never required at first boot.
        {/if}
      </p>
      <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
        <div class="field" style="flex:1; min-width:200px;">
          <label for="fallback-pw">Admin password (min 8 chars)</label>
          <input id="fallback-pw" class="input" type="password" placeholder="••••••••••••" bind:value={fallbackPassword} />
        </div>
        <div class="field" style="flex:1; min-width:200px;">
          <label for="fallback-pw2">Confirm password</label>
          <input id="fallback-pw2" class="input" type="password" placeholder="••••••••••••" bind:value={fallbackPasswordConfirm} />
        </div>
        <button class="btn" onclick={handleSetFallbackPassword} disabled={busy || !fallbackPassword}>
          {passwordConfigured ? 'Replace Password' : 'Set Optional Password'}
        </button>
      </div>
      {#if securityMsg}
        <p class="kpi-meta" style="margin-top:10px; margin-bottom:0;">{securityMsg}</p>
      {/if}
    </SettingsPanel>

    <SettingsPanel title="Google Sign-In">
  {#snippet sub()}
            Optional online sign-in with your Google account (the Gmail
            address is the username; offline, the local password still
            works). Create an OAuth <em>Web application</em> client in
            Google Cloud Console, register each redirect URI below there,
            then enter the client ID and secret here. The secret is stored
            encrypted on this device and is never shown again.
            <span class="mono">OPENSOLAR_GOOGLE_*</span> environment
            variables still work as a fallback when nothing is saved here.
          {/snippet}
      {#if googleConfig === null}
        <p class="kpi-meta">Loading Google sign-in config…</p>
      {:else}
        <p class="kpi-meta" style="margin-bottom:10px;">
          {#if googleConfig.configured && googleConfig.source === 'stored'}
            Google sign-in is <strong style="color:var(--battery);">configured</strong>
            from Settings — the sign-in button is shown.
          {:else if googleConfig.configured}
            Google sign-in is <strong style="color:var(--battery);">configured</strong>
            via environment variables. Saving here takes precedence.
          {:else}
            Google sign-in is <strong>not configured</strong> — the sign-in
            button stays hidden until you save a client below.
          {/if}
        </p>
        <div style="display:grid; gap:10px;">
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-client-id">Google client ID</label>
              <input
                id="google-client-id"
                class="input mono"
                type="text"
                autocomplete="off"
                placeholder="…apps.googleusercontent.com"
                bind:value={googleClientId}
              />
            </div>
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-client-secret">Google client secret</label>
              <input
                id="google-client-secret"
                class="input"
                type="password"
                autocomplete="new-password"
                placeholder={googleConfig.source === 'stored' && googleConfig.client_secret_configured
                  ? 'Saved — leave blank to keep it'
                  : '••••••••••••'}
                bind:value={googleClientSecret}
              />
            </div>
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-allowed-email">Allowed Gmail (optional)</label>
              <input
                id="google-allowed-email"
                class="input"
                type="email"
                autocomplete="off"
                placeholder="you@gmail.com"
                bind:value={googleAllowedEmail}
              />
            </div>
          </div>
          <div class="field">
            <label for="google-redirect-uris">
              Redirect URIs — one per line (tailnet, localhost, LAN…)
            </label>
            <textarea
              id="google-redirect-uris"
              class="input mono"
              rows="3"
              style="width:100%; resize:vertical; box-sizing:border-box;"
              placeholder="https://your-pi.your-tailnet.ts.net/api/v1/auth/google/callback"
              bind:value={googleRedirectUris}
            ></textarea>
          </div>
          <p class="kpi-meta" style="margin:0;">
            Sign-in uses the URI matching the address you open this UI at,
            so add one per address (each must also be registered in Google
            Cloud Console). This address:
            <span class="mono">{currentGoogleRedirectUri()}</span>
          </p>
          <div style="display:flex; gap:8px; flex-wrap:wrap;">
            <button class="btn" onclick={handleSaveGoogleConfig} disabled={busy || !googleClientId.trim()}>
              Save Google Sign-In
            </button>
            <button class="btn" onclick={addCurrentGoogleRedirectUri} disabled={busy}>
              Add This Address
            </button>
            {#if googleConfig.source === 'stored'}
              <button class="btn" onclick={handleDeleteGoogleConfig} disabled={busy}>
                Remove Saved Config
              </button>
            {/if}
          </div>
          {#if googleMsg}
            <p class="kpi-meta" style="margin:0;">{googleMsg}</p>
          {/if}
        </div>
      {/if}
    </SettingsPanel>

    <SettingsPanel title="Security &amp; Two-Factor Sign-In">
  {#snippet sub()}
            Two-factor applies to the optional admin password. Add an authenticator app
            (Google Authenticator or any TOTP app) as a second factor: sign-in then
            needs the password plus a 6-digit code. Read-only data stays public —
            only writes and settings need a sign-in.
          {/snippet}
      {#if totpEnabled === null}
        <p class="kpi-meta">Loading two-factor status…</p>
      {:else if totpEnabled}
        <p class="kpi-meta" style="margin-bottom:10px;">
          Two-factor sign-in is <strong style="color:var(--battery);">on</strong> for the
          Edge admin. Every sign-in needs a code from your authenticator app.
        </p>
        <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap; margin-bottom:18px;">
          <div class="field" style="flex:1; min-width:220px;">
            <label for="totp-disable-pw">Admin password (to turn 2FA off)</label>
            <input
              id="totp-disable-pw"
              class="input"
              type="password"
              placeholder="••••••••••••"
              bind:value={totpDisablePassword}
            />
          </div>
          <button
            class="btn"
            onclick={handleTotpDisable}
            disabled={busy || !totpDisablePassword}
          >
            Disable Two-Factor Sign-In
          </button>
        </div>

        <h3 style="margin:0 0 8px; font-size:14px;">Recovery Codes</h3>
        <p class="kpi-meta" style="margin-bottom:10px;">
          If the authenticator app is lost, a recovery code signs in instead of
          a 6-digit code — each works once, then it is spent. Keep at least one
          unused code somewhere safe.
          {#if recoveryCodes !== null}
            <strong>{recoveryRemaining} of {recoveryCodes.length} unused.</strong>
          {/if}
        </p>
        {#if recoveryNewCodes}
          <div
            style="border:1px solid var(--danger); border-radius:8px; padding:12px; margin-bottom:10px;"
          >
            <div style="font-weight:600; margin-bottom:6px;">Your new recovery codes — shown once</div>
            <div class="mono" style="display:grid; grid-template-columns:1fr 1fr; gap:4px 16px; margin-bottom:10px;">
              {#each recoveryNewCodes as rc}
                <div>{rc}</div>
              {/each}
            </div>
            <div style="display:flex; gap:8px; flex-wrap:wrap;">
              <button class="btn sm" onclick={copyFreshRecoveryCodes}>
                {recoveryCopied ? 'Copied ✓' : 'Copy All Codes'}
              </button>
              <button class="btn sm" onclick={() => (recoveryNewCodes = null)}>
                I've Saved Them
              </button>
            </div>
          </div>
        {/if}
        {#if recoveryCodes !== null && recoveryCodes.length > 0}
          <div class="mono" style="display:grid; gap:4px; margin-bottom:10px;">
            {#each recoveryCodes as rc}
              <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
                <span>••••-••••-{rc.suffix}</span>
                <span style="color:{rc.used_at ? 'var(--danger)' : 'var(--battery)'};">
                  {rc.used_at ? 'used' : 'unused'}
                </span>
                {#if !rc.used_at}
                  <button
                    class="btn sm"
                    onclick={() => handleRevokeRecoveryCode(rc.id)}
                    disabled={busy || !recoveryPassword}
                    title="Revoke this code (needs the admin password below)"
                  >
                    Revoke
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        {:else if recoveryCodes !== null}
          <p class="kpi-meta" style="margin-bottom:10px;">
            No recovery codes — generate a set below, or a lost authenticator app
            locks the admin out.
          </p>
        {/if}
        <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
          <div class="field" style="flex:1; min-width:220px;">
            <label for="recovery-pw">Admin password (for recovery-code actions)</label>
            <input
              id="recovery-pw"
              class="input"
              type="password"
              placeholder="••••••••••••"
              bind:value={recoveryPassword}
            />
          </div>
          <button
            class="btn"
            onclick={handleRegenerateRecoveryCodes}
            disabled={busy || !recoveryPassword}
          >
            Generate Fresh Codes
          </button>
          <button
            class="btn"
            onclick={handleRevokeAllRecoveryCodes}
            disabled={busy || !recoveryPassword || recoveryRemaining === 0}
          >
            Revoke All Codes
          </button>
        </div>
        {#if recoveryMsg}
          <p class="kpi-meta mono" style="margin-top:10px; margin-bottom:0;">{recoveryMsg}</p>
        {/if}
      {:else}
        <p class="kpi-meta" style="margin-bottom:10px;">
          Two-factor sign-in is <strong>off</strong>. Set it up below — it only turns
          on after you scan the code and enter a correct 6-digit code.
        </p>
        {#key totpKey}
          <TotpSetup
            setup={setupEdgeTotp}
            enable={enableEdgeTotp}
            onEnabled={handleTotpEnabled}
          />
        {/key}
      {/if}
    </SettingsPanel>

    <SettingsPanel title="Device Passwords">
  {#snippet sub()}
            The image ships with well-known passwords — the OS user
            <span class="mono">opensolar</span> / <span class="mono">opensolar</span>
            and the setup hotspot <span class="mono">opensolarpi</span>. Change
            them here instead of opening a terminal. Both ask for the current
            admin password first, like OTA key rotation.
          {/snippet}
      <div style="display:grid; gap:18px;">
        <div>
          <h3 style="margin:0 0 8px; font-size:14px;">OS user password</h3>
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-current-pw">Current admin password</label>
              <input
                id="os-current-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osCurrentPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-new-pw">New OS password (min 8 chars)</label>
              <input
                id="os-new-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osNewPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-new-pw2">Confirm new OS password</label>
              <input
                id="os-new-pw2"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osNewPw2}
              />
            </div>
            <button
              class="btn"
              onclick={handleOsPasswordChange}
              disabled={busy || !osCurrentPw || !osNewPw}
            >
              Change OS Password
            </button>
          </div>
          {#if osPwMsg}<p class="kpi-meta" style="margin-top:8px;">{osPwMsg}</p>{/if}
          <p class="kpi-meta">
            Runs through a root-owned helper that can only change the
            <span class="mono">opensolar</span> account. On installs without
            that helper the change is refused with an explanation — use
            <span class="mono">passwd</span> over SSH there.
          </p>
        </div>
        <div>
          <h3 style="margin:0 0 8px; font-size:14px;">Setup hotspot password</h3>
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-current-pw">Current admin password</label>
              <input
                id="hotspot-current-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotCurrentPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-new-pw">New hotspot password (8–63 chars)</label>
              <input
                id="hotspot-new-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotNewPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-new-pw2">Confirm new hotspot password</label>
              <input
                id="hotspot-new-pw2"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotNewPw2}
              />
            </div>
            <button
              class="btn"
              onclick={handleHotspotPasswordChange}
              disabled={busy || !hotspotCurrentPw || !hotspotNewPw}
            >
              Change Hotspot Password
            </button>
          </div>
          {#if hotspotPwMsg}<p class="kpi-meta" style="margin-top:8px;">{hotspotPwMsg}</p>{/if}
          <p class="kpi-meta">
            Applies live to the setup hotspot when it is running; otherwise
            it takes effect the next time the hotspot starts.
          </p>
        </div>
      </div>
    </SettingsPanel>
