<script lang="ts">
  // Setup wizard SecureStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import {
    changeHotspotPassword,
    changeOsPassword
  } from '../../api';
  let {
    back,
    demoMode,
    hotspotPwDone = $bindable(),
    next,
    osPwDone = $bindable(),
    secureBusy = $bindable(),
    secureCurrentPw = $bindable(),
    secureError = $bindable(),
    secureHotspotPw = $bindable(),
    secureHotspotPw2 = $bindable(),
    secureMsg = $bindable(),
    secureOsPw = $bindable(),
    secureOsPw2 = $bindable(),
  }: {
    back: () => void;
    demoMode: boolean;
    hotspotPwDone: boolean;
    next: () => void;
    osPwDone: boolean;
    secureBusy: boolean;
    secureCurrentPw: string;
    secureError: string | null;
    secureHotspotPw: string;
    secureHotspotPw2: string;
    secureMsg: string | null;
    secureOsPw: string;
    secureOsPw2: string;
  } = $props();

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
</script>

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
