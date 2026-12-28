<script lang="ts">
  // Settings system group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AppConfig,
    type ApplianceSystemStatus,
    type SiteSnapshot
  } from '../../types';
  import {
    type OtaCheckResult,
    applyOtaUpdate,
    checkOtaUpdates,
    fetchSysStatus,
    rollbackOtaVersion,
    rotateOtaKey
  } from '../../api';
  import {
    type SettingsGroupId
  } from '../../settingsGroups';
  import SettingsPanel from './SettingsPanel.svelte';

  import ResetButton from './ResetButton.svelte';

  let {
    busy = $bindable(),
    dangerArmed = $bindable(),
    draft = $bindable(),
    claimFirstOpen,
    flash,
    markDirty,
    onConfigUpdated,
    onShowView,
    otaKeyArmed = $bindable(),
    otaKeyInput = $bindable(),
    otaKeyPassword = $bindable(),
    otaKeyTotp = $bindable(),
    resetPanel,
    saveAppSection,
    saveOffGridSection,
    selectGroup,
    snap,
    sysStatus = $bindable(),
    totpEnabled = $bindable(),
  }: {
    busy: boolean;
    dangerArmed: string | null;
    draft: AppConfig;
    /** True only for this group's first mount; claim inside the initial-fetch effect. */
    claimFirstOpen: () => boolean;
    flash: (msg: string, isError?: boolean) => void;
    markDirty: () => void;
    onConfigUpdated: () => void;
    onShowView?: (view: string, section?: string) => void;
    otaKeyArmed: boolean;
    otaKeyInput: string;
    otaKeyPassword: string;
    otaKeyTotp: string;
    resetPanel: (label: string, apply: (defaults: AppConfig) => void) => Promise<void>;
    saveAppSection: (label: string) => Promise<void>;
    saveOffGridSection: (label: string) => Promise<void>;
    selectGroup: (id: SettingsGroupId) => void;
    snap: SiteSnapshot | null;
    sysStatus: ApplianceSystemStatus | null;
    totpEnabled: boolean | null;
  } = $props();

  // First-open lazy fetch: claim on mount (not on selection, which
  // precedes the lazy chunk resolving) so the first entry fetches.
  let firstOpenStarted = false;
  $effect(() => {
    if (firstOpenStarted) return;
    firstOpenStarted = true;
    if (!claimFirstOpen()) return;
    if (!sysStatus) refreshSysStatus();
  });

  async function refreshSysStatus() {
    try {
      sysStatus = await fetchSysStatus();
    } catch {
      // shown as unavailable in the OTA panel
    }
  }

  async function handleRotateOtaKey() {
    if (!otaKeyArmed) {
      otaKeyArmed = true;
      return;
    }
    if (!otaKeyPassword.trim()) {
      flash('Enter your current admin password to confirm OTA key rotation.', true);
      return;
    }
    busy = true;
    try {
      const res = await rotateOtaKey(
        otaKeyInput.trim(),
        otaKeyPassword,
        otaKeyTotp.trim() || undefined
      );
      otaKeyInput = '';
      otaKeyPassword = '';
      otaKeyTotp = '';
      otaKeyArmed = false;
      flash(res.message);
      onConfigUpdated();
      await refreshSysStatus();
    } catch (e: any) {
      flash(`OTA key rotation failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  async function handleOtaRollback() {
    busy = true;
    try {
      const res = await rollbackOtaVersion();
      flash(res.message);
      await refreshSysStatus();
    } catch (e: any) {
      flash(`Rollback failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  // --- OTA update check + apply (real behavior) -------------------------
  // Check asks the daemon for the signed manifest; Apply posts that
  // manifest to the signed-OTA apply endpoint. Separate buttons —
  // never one combined "backup and update" action.
  let otaCheck = $state<OtaCheckResult | null>(null);
  let otaCheckBusy = $state(false);

  async function handleCheckUpdates() {
    if (otaCheckBusy) return;
    otaCheckBusy = true;
    otaCheck = null;
    try {
      otaCheck = await checkOtaUpdates();
      if (otaCheck.update_available) {
        flash(
          `Update available: v${otaCheck.current_version} → v${otaCheck.latest_version} (${otaCheck.channel}).`
        );
      } else {
        flash(`Up to date — v${otaCheck.current_version} is the latest ${otaCheck.channel} release.`);
      }
      if (!otaCheck.key_configured) {
        flash('No OTA signing key is configured — apply will fail until a key is set below.', true);
      } else if (!otaCheck.signature_verified) {
        flash('The manifest signature did not verify — apply is refused.', true);
      }
    } catch (e: any) {
      flash(`Update check failed: ${e?.message ?? String(e)}`, true);
    } finally {
      otaCheckBusy = false;
    }
  }

  async function handleApplyUpdate() {
    if (!otaCheck?.manifest || busy) return;
    if (
      !window.confirm(
        `Apply update to v${otaCheck.latest_version}? The Pi installs the signed release and restarts into it. The previous version stays available for rollback.`
      )
    )
      return;
    busy = true;
    try {
      const res = await applyOtaUpdate(otaCheck.manifest);
      flash(res.message);
      otaCheck = null;
      await refreshSysStatus();
    } catch (e: any) {
      flash(`Update apply failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }
</script>

    <SettingsPanel title="Site &amp; Polling">
  {#snippet sub()}Identity, timezone, and how often the Pi polls hardware and flushes to disk{/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveAppSection('Site settings')} disabled={busy}>
          Save Site Settings
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label for="set-site-name">Site Name</label>
          <input id="set-site-name" class="input" bind:value={draft.site_name} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="set-site-id">Site ID (read-only)</label>
          <input id="set-site-id" class="input mono" value={draft.site_id} disabled />
        </div>
        <div class="field">
          <label for="set-tz">Timezone Offset (hours from UTC)</label>
          <input id="set-tz" type="number" step="1" min="-12" max="14" class="input mono" bind:value={draft.tz_offset_hours} oninput={markDirty} />
          <div class="kpi-meta">Pacific Time is UTC−8 (UTC−7 during daylight saving).</div>
        </div>
        <div class="field">
          <label for="set-poll">Poll Interval (ms, server clamps 500–30,000)</label>
          <input id="set-poll" type="number" step="100" min="500" max="30000" class="input mono" bind:value={draft.poll_interval_ms} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="set-flush">Storage Flush Interval (s, server clamps 5–300)</label>
          <input id="set-flush" type="number" step="5" min="5" max="300" class="input mono" bind:value={draft.storage_flush_interval_s} oninput={markDirty} />
          <div class="kpi-meta">Longer flushes mean fewer SD-card writes.</div>
        </div>
      </div>
      {#if snap}
        <div class="table-wrap">
          <table class="mono">
            <tbody>
              <tr><td>Hostname / Arch</td><td>{snap.system.hostname} ({snap.system.arch})</td></tr>
              <tr><td>RAM Usage</td><td>{snap.system.ram_used_mb} / {snap.system.ram_total_mb} MB</td></tr>
              <tr><td>CPU Temp / Use / Load</td><td>{snap.system.cpu_temp_c ?? '—'}°C · {snap.system.cpu_usage_pct ?? '—'}% · {snap.system.load_avg_1m.toFixed(2)}</td></tr>
              <tr><td>SD Writes Recorded</td><td>{snap.system.sd_writes_mb_total} MB</td></tr>
              <tr><td>Uptime</td><td>{Math.floor(snap.system.uptime_seconds / 3600)}h {Math.floor((snap.system.uptime_seconds % 3600) / 60)}m</td></tr>
            </tbody>
          </table>
        </div>
      {/if}
      <div class="settings-link-rows">
        <button class="settings-link-row" onclick={() => selectGroup('power')}>
          <span>Grid-tied tariffs</span><span class="kpi-meta">Power → Grid-Tied ›</span>
        </button>
        <button class="settings-link-row" onclick={() => onShowView?.('energy')}>
          <span>Solar forecast &amp; tariffs totals</span><span class="kpi-meta">Energy → Totals &amp; Forecast ›</span>
        </button>
        <button class="settings-link-row" onclick={() => onShowView?.('settings', 'remote')}>
          <span>Remote access &amp; site members</span><span class="kpi-meta">Remote &amp; Sites ›</span>
        </button>
      </div>
      <ResetButton label="Site & polling" armed={dangerArmed === 'Site & polling'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Site & polling', (d) => { cur.tz_offset_hours = d.tz_offset_hours; cur.poll_interval_ms = d.poll_interval_ms; cur.storage_flush_interval_s = d.storage_flush_interval_s; }); }} />
    </SettingsPanel>
    <SettingsPanel title="Updates &amp; Backup">
  {#snippet sub()}
            Signed OTA channel, watchdog, SoftAP/BLE onboarding, and the signing-key rotation that
            used to have no GUI path at all.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveAppSection('OTA & appliance settings')} disabled={busy}>
          Save OTA &amp; Appliance Settings
        </button>{/snippet}
      {#if sysStatus}
        <div class="kpi-meta mono" style="margin-bottom:12px;">
          Active: <strong>v{sysStatus.ota.active_version}</strong>
          {#if sysStatus.ota.previous_version} · Previous: v{sysStatus.ota.previous_version}{/if}
          · Watchdog: {sysStatus.ota.watchdog_seconds}s · {sysStatus.ota.last_event}
          {#if sysStatus.ota.installed_versions.length > 0}
            · Installed: {sysStatus.ota.installed_versions.join(', ')}
          {/if}
        </div>
      {/if}
      {#if draft.appliance}
        <div class="field-grid" style="margin-bottom:12px;">
          <div class="field">
            <label for="ota-channel">OTA Channel</label>
            <input id="ota-channel" class="input mono" bind:value={draft.appliance.ota_channel} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-manifest">OTA Manifest URL</label>
            <input id="ota-manifest" class="input mono" bind:value={draft.appliance.ota_manifest_url} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-wd">OTA Watchdog (s, server clamps 15–600)</label>
            <input id="ota-wd" type="number" min="15" max="600" class="input mono" bind:value={draft.appliance.ota_watchdog_seconds} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-hdmi">HDMI Mode (stored; apply live from Ecosystem &amp; Pi)</label>
            <select id="ota-hdmi" class="select" bind:value={draft.appliance.hdmi_mode} onchange={markDirty}>
              <option value="disabled">Disabled (headless)</option>
              <option value="console">TTY Console</option>
              <option value="kiosk">Touchscreen Kiosk</option>
            </select>
          </div>
          <div class="field">
            <label for="ota-softap">SoftAP SSID Prefix</label>
            <input id="ota-softap" class="input mono" bind:value={draft.appliance.softap_ssid_prefix} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.appliance.ble_onboarding_enabled} onchange={markDirty} /> BLE onboarding enabled
            </label>
          </div>
        </div>
        <div class="danger-zone">
          <h3 class="panel-title" style="margin-bottom:8px;">Danger zone — OTA Signing Key</h3>
          <p class="kpi-meta" style="margin-bottom:10px;">
            Current key fingerprint:
            <strong class="mono">
              {draft.appliance.ota_mldsa87_public_key_hex
                ? `${draft.appliance.ota_mldsa87_public_key_hex.slice(0, 8)}…`
                : 'not set — OTA apply will fail closed until a key is set'}
            </strong>
            · The key itself is never displayed. Rotating it means future releases must be signed
            with the new key; releases signed with the old key will be rejected.
          </p>
          <div style="display:flex; gap:8px; flex-wrap:wrap; align-items:flex-end;">
            <div class="field" style="flex:1; min-width:260px;">
              <label for="ota-newkey">New Public Key (5,184 hex chars — ML-DSA-87)</label>
              <input
                id="ota-newkey"
                class="input mono"
                placeholder="ab12… (5,184 hex characters)"
                bind:value={otaKeyInput}
                oninput={() => (otaKeyArmed = false)}
              />
            </div>
            {#if otaKeyArmed}
              <div class="field" style="min-width:180px;">
                <label for="ota-confirm-pw">Admin Password</label>
                <input
                  id="ota-confirm-pw"
                  type="password"
                  class="input"
                  placeholder="Current password"
                  bind:value={otaKeyPassword}
                />
              </div>
              {#if totpEnabled}
                <div class="field" style="width:130px;">
                  <label for="ota-confirm-totp">2FA Code</label>
                  <input
                    id="ota-confirm-totp"
                    class="input mono"
                    placeholder="6 digits"
                    inputmode="numeric"
                    maxlength="6"
                    bind:value={otaKeyTotp}
                  />
                </div>
              {/if}
              <button
                class="btn sm primary"
                style="border-color:var(--danger); color:var(--danger);"
                onclick={handleRotateOtaKey}
                disabled={busy || otaKeyInput.trim().length !== 5184 || !otaKeyPassword.trim()}
              >
                Confirm Rotation — Old Key Stops Working
              </button>
              <button
                class="btn sm"
                onclick={() => {
                  otaKeyArmed = false;
                  otaKeyPassword = '';
                  otaKeyTotp = '';
                }}>Cancel</button
              >
            {:else}
              <button
                class="btn sm primary"
                onclick={handleRotateOtaKey}
                disabled={busy || otaKeyInput.trim().length !== 5184}
              >
                Rotate OTA Key…
              </button>
            {/if}
          </div>
        </div>
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm" onclick={handleCheckUpdates} disabled={busy || otaCheckBusy}>
            {otaCheckBusy ? 'Checking…' : 'Check for updates'}
          </button>
          {#if otaCheck?.update_available && otaCheck.signature_verified}
            <button class="btn sm primary" onclick={handleApplyUpdate} disabled={busy}>
              Apply update to v{otaCheck.latest_version}
            </button>
          {/if}
          <button class="btn sm" onclick={handleOtaRollback} disabled={busy || !sysStatus?.ota.previous_version}>
            Restore Previous Version
          </button>
          <button class="btn sm" onclick={refreshSysStatus} disabled={busy}>Refresh OTA Status</button>
        </div>
        {#if otaCheck}
          <p class="kpi-meta" style="margin-top:12px;">
            {#if otaCheck.update_available}
              v{otaCheck.latest_version} ({otaCheck.channel}
              {#if otaCheck.released_at}· released {new Date(otaCheck.released_at).toLocaleDateString()}{/if})
              is available — current version is v{otaCheck.current_version}.
              {#if otaCheck.release_notes}<br />{otaCheck.release_notes}{/if}
            {:else}
              Up to date — v{otaCheck.current_version} is the latest {otaCheck.channel} release.
            {/if}
            {#if !otaCheck.key_configured}
              <br />No OTA signing key is configured — apply will fail until a key is set below.
            {:else if !otaCheck.signature_verified}
              <br />The manifest signature did not verify — apply is refused.
            {/if}
          </p>
        {/if}
        <p class="kpi-meta" style="margin-top:12px;">
          Checking asks the daemon for the signed release manifest; applying installs
          that manifest's release into a new slot and restarts into it. Backup and
          update are separate actions — check the Controls view for the backup download.
        </p>
      {:else}
        <p class="kpi-meta">No appliance configuration on this daemon yet.</p>
      {/if}
    </SettingsPanel>
    <SettingsPanel title="Offline Backup Schedule">
  {#snippet sub()}Scheduled offline backups — with updates, under System.{/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Backup schedule settings')} disabled={busy}>
          Save
        </button>{/snippet}
      <div style="border-top:1px solid var(--border); padding-top:14px;">
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.backup.enabled} onchange={markDirty} /> Scheduled backups enabled
            </label>
          </div>
          <div class="field">
            <label for="bk-dir">Backup Target Dir (blank = data dir)</label>
            <input id="bk-dir" class="input mono" placeholder="/mnt/usb-backup" bind:value={draft.offgrid.backup.target_dir} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="bk-keep">Keep Last (backups)</label>
            <input id="bk-keep" type="number" min="1" max="1000" class="input mono" bind:value={draft.offgrid.backup.keep_last} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="bk-int">Interval (hours)</label>
            <input id="bk-int" type="number" min="1" max="8760" class="input mono" bind:value={draft.offgrid.backup.interval_hours} oninput={markDirty} />
          </div>
        </div>
        <p class="kpi-meta">Run / verify / restore a backup now from the Off-Grid tab.</p>
      </div>

      <ResetButton label="Backup schedule" armed={dangerArmed === 'Backup schedule'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Backup schedule', (d) => { cur.offgrid.backup = d.offgrid.backup; }); }} />
</SettingsPanel>
