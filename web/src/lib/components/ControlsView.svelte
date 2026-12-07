<script lang="ts">
  import PowerManagement from './PowerManagement.svelte';
  import AutomationBuilder from './AutomationBuilder.svelte';
  import OffGridAutonomy from './OffGridAutonomy.svelte';
  import {
    applyOtaUpdate,
    checkOtaUpdates,
    downloadBackup,
    saveConfig,
    sendAgsCommand,
    type OtaCheckResult
  } from '../api';
  import type { AppConfig, OffGridDashboardResponse, SiteSnapshot } from '../types';

  /**
   * Controls view — the mockup's daily-use operate layer on top, the
   * app's engineering panels as detail sections below:
   * automation toggles → thresholds → generator card → backup & updates,
   * then Power & Control / Automations / Off-Grid detail (Profile Studio
   * lives inside Off-Grid detail).
   *
   * Toggles and thresholds write the Pi's config (saveConfig); Start/Stop
   * fire real AGS commands. Nothing here is a mock toggle.
   */
  export type ControlsNavTarget = 'settings';

  let {
    config,
    offgrid,
    snap,
    onConfigUpdated,
    onNavigate
  }: {
    config: AppConfig | null;
    offgrid: OffGridDashboardResponse | null;
    snap: SiteSnapshot | null;
    onConfigUpdated: (cfg: AppConfig) => void;
    onNavigate: (view: ControlsNavTarget, detail?: string) => void;
  } = $props();

  type Detail = 'power' | 'automations' | 'offgrid';
  let detail = $state<Detail | null>(null);
  let toggleBusy = $state(false);
  let toggleMsg = $state<string | null>(null);
  let agsMsg = $state<string | null>(null);
  let agsBusy = $state(false);
  let saveMsg = $state<string | null>(null);
  let saveBusy = $state(false);

  // Threshold draft, initialised once from the loaded config.
  let draft = $state<{
    startSoc: number;
    stopSoc: number;
    maxRunH: number;
    chargeA: number;
  } | null>(null);
  $effect(() => {
    if (config && !draft) {
      draft = {
        startSoc: config.offgrid.ags.start_soc_pct,
        stopSoc: config.offgrid.ags.stop_soc_pct,
        maxRunH: config.offgrid.ags.max_run_minutes / 60,
        chargeA: config.offgrid.can_bms.max_charge_current_a
      };
    }
  });

  async function toggleConfig(mut: (c: AppConfig) => void, label: string) {
    if (!config || toggleBusy) return;
    toggleBusy = true;
    toggleMsg = null;
    try {
      const next: AppConfig = JSON.parse(JSON.stringify(config));
      mut(next);
      const saved = await saveConfig(next);
      onConfigUpdated(saved);
      toggleMsg = `${label} saved.`;
    } catch (e: any) {
      toggleMsg = `Save failed: ${e?.message ?? String(e)}`;
    } finally {
      toggleBusy = false;
    }
  }

  async function handleSaveThresholds() {
    if (!config || !draft || saveBusy) return;
    saveBusy = true;
    saveMsg = null;
    try {
      const next: AppConfig = JSON.parse(JSON.stringify(config));
      next.offgrid.ags.start_soc_pct = draft.startSoc;
      next.offgrid.ags.stop_soc_pct = draft.stopSoc;
      next.offgrid.ags.max_run_minutes = Math.round(draft.maxRunH * 60);
      next.offgrid.can_bms.max_charge_current_a = draft.chargeA;
      const saved = await saveConfig(next);
      onConfigUpdated(saved);
      saveMsg = 'Thresholds saved to the Pi config.';
    } catch (e: any) {
      saveMsg = `Save failed: ${e?.message ?? String(e)}`;
    } finally {
      saveBusy = false;
    }
  }

  async function handleAgs(cmd: 'start' | 'stop') {
    if (agsBusy) return;
    if (cmd === 'start' && !window.confirm('Start the generator now? This fires the AGS relay.')) return;
    agsBusy = true;
    agsMsg = null;
    try {
      const res = await sendAgsCommand(cmd);
      agsMsg = res.message;
    } catch (e: any) {
      agsMsg = `AGS ${cmd} failed: ${e?.message ?? String(e)}`;
    } finally {
      agsBusy = false;
    }
  }

  const ags = $derived(offgrid?.ags ?? null);
  const fuelPct = $derived(offgrid?.homestead.fuel_tank_pct ?? null);
  const lastBackup = $derived(offgrid?.backups.backups[0] ?? null);

  // Backup & updates (real behavior, not the mockup's toasts): Download
  // backup streams a fresh encrypted .ospbak straight to the browser —
  // no passphrase prompt, restores later with a blank passphrase.
  // Check for updates asks the daemon for the signed manifest; Apply
  // posts that manifest to the signed-OTA apply endpoint. Two separate
  // buttons — never one combined "backup and update" action.
  let backupBusy = $state(false);
  let backupMsg = $state<string | null>(null);
  let otaBusy = $state(false);
  let otaCheck = $state<OtaCheckResult | null>(null);
  let otaMsg = $state<string | null>(null);
  let otaApplyBusy = $state(false);

  async function handleDownloadBackup() {
    if (backupBusy) return;
    backupBusy = true;
    backupMsg = null;
    try {
      const res = await downloadBackup();
      backupMsg = `✓ Backup downloaded — ${res.filename}${res.sha256 ? ` · SHA-256 ${res.sha256.slice(0, 12)}…` : ''}. It restores with a blank passphrase.`;
    } catch (e: any) {
      backupMsg = `Backup download failed: ${e?.message ?? String(e)}`;
    } finally {
      backupBusy = false;
    }
  }

  async function handleCheckUpdates() {
    if (otaBusy) return;
    otaBusy = true;
    otaMsg = null;
    otaCheck = null;
    try {
      otaCheck = await checkOtaUpdates();
      otaMsg = otaCheck.update_available
        ? `Update available: v${otaCheck.current_version} → v${otaCheck.latest_version} (${otaCheck.channel}${otaCheck.released_at ? `, released ${new Date(otaCheck.released_at).toLocaleDateString()}` : ''}).`
        : `Up to date — v${otaCheck.current_version} is the latest ${otaCheck.channel} release.`;
      if (!otaCheck.key_configured) {
        otaMsg += ' No OTA signing key is configured — apply will fail until a key is set (Settings → OTA & Appliance).';
      } else if (!otaCheck.signature_verified) {
        otaMsg += ' The manifest signature did not verify — apply is refused.';
      }
    } catch (e: any) {
      otaMsg = `Update check failed: ${e?.message ?? String(e)}`;
    } finally {
      otaBusy = false;
    }
  }

  async function handleApplyUpdate() {
    if (!otaCheck?.manifest || otaApplyBusy) return;
    if (
      !window.confirm(
        `Apply update to v${otaCheck.latest_version}? The Pi installs the signed release and restarts into it. The previous version stays available for rollback.`
      )
    )
      return;
    otaApplyBusy = true;
    otaMsg = null;
    try {
      const res = await applyOtaUpdate(otaCheck.manifest);
      otaMsg = res.message;
      otaCheck = null;
    } catch (e: any) {
      otaMsg = `Update apply failed: ${e?.message ?? String(e)}`;
    } finally {
      otaApplyBusy = false;
    }
  }
  const quietHours = $derived(
    config
      ? `${String(config.offgrid.ags.quiet_hours_start).padStart(2, '0')}:00 – ${String(config.offgrid.ags.quiet_hours_end).padStart(2, '0')}:00`
      : '—'
  );
</script>

<div class="pagehead">
  <div>
    <h1>Controls</h1>
    <p>Every change here writes to the inverter or a relay — toggles and thresholds save to the Pi's config</p>
  </div>
  <div style="margin-left:auto; display:flex; gap:8px; flex-wrap:wrap;">
    <div class="btn-group" role="group" aria-label="Detail sections">
      <button class="btn sm" class:primary={detail === 'power'} onclick={() => (detail = detail === 'power' ? null : 'power')}>Power &amp; Control</button>
      <button class="btn sm" class:primary={detail === 'automations'} onclick={() => (detail = detail === 'automations' ? null : 'automations')}>Automations</button>
      <button class="btn sm" class:primary={detail === 'offgrid'} onclick={() => (detail = detail === 'offgrid' ? null : 'offgrid')}>Off-Grid detail</button>
    </div>
  </div>
</div>

<div class="grid-2b">
  <!-- Operate layer: automation toggles + thresholds -->
  <section class="panel">
    <div class="ctl">
      <h3>Automation</h3>
      {#if !config}
        <p class="panel-sub">Sign in as Edge Admin to change automation settings.</p>
      {:else}
        <label class="toggle-row">
          <span class="tx"><b>Generator auto-start (AGS)</b><span>Start at low SoC, stop at target SoC</span></span>
          <span class="switch">
            <input
              type="checkbox"
              disabled={toggleBusy}
              checked={config.offgrid.ags.enabled}
              onchange={(e) => toggleConfig((c) => (c.offgrid.ags.enabled = e.currentTarget.checked), 'Generator auto-start')}
            />
          </span>
        </label>
        <label class="toggle-row">
          <span class="tx"><b>Load shedding</b><span>Shed non-critical loads as the battery falls</span></span>
          <span class="switch">
            <input
              type="checkbox"
              disabled={toggleBusy}
              checked={config.offgrid.load_shedding.enabled}
              onchange={(e) => toggleConfig((c) => (c.offgrid.load_shedding.enabled = e.currentTarget.checked), 'Load shedding')}
            />
          </span>
        </label>
        {#if config.plugins?.ev_charger}
          <label class="toggle-row">
            <span class="tx"><b>Solar-surplus EV charging</b><span>Only charge the car from excess solar</span></span>
            <span class="switch">
              <input
                type="checkbox"
                disabled={toggleBusy}
                checked={config.plugins.ev_charger.excess_solar_mode}
                onchange={(e) =>
                  toggleConfig(
                    (c) => {
                      if (c.plugins) c.plugins.ev_charger.excess_solar_mode = e.currentTarget.checked;
                    },
                    'Solar-surplus EV charging'
                  )}
              />
            </span>
          </label>
        {:else}
          <div class="toggle-row">
            <span class="tx"><b>Solar-surplus EV charging</b><span>EV charger not configured — see Settings → Plugins</span></span>
            <span class="switch"><input type="checkbox" disabled /></span>
          </div>
        {/if}
        <label class="toggle-row">
          <span class="tx"><b>Remote (Tailscale) access</b><span>Allow viewing away from the home network</span></span>
          <span class="switch">
            <input
              type="checkbox"
              disabled={toggleBusy}
              checked={config.remote.mode !== 'local_only'}
              onchange={(e) =>
                toggleConfig((c) => (c.remote.mode = e.currentTarget.checked ? 'tailscale' : 'local_only'), 'Remote (Tailscale) access')}
            />
          </span>
        </label>
        {#if toggleMsg}<p class="panel-sub" style="margin:8px 0 0;">{toggleMsg}</p>{/if}

        <h3>Thresholds</h3>
        {#if draft}
          <div class="slider-row">
            <div class="lab"><span>AGS start — battery SoC</span><output class="mono">{draft.startSoc}%</output></div>
            <input type="range" min="10" max="50" bind:value={draft.startSoc} />
          </div>
          <div class="slider-row">
            <div class="lab"><span>AGS stop — battery SoC</span><output class="mono">{draft.stopSoc}%</output></div>
            <input type="range" min="50" max="100" bind:value={draft.stopSoc} />
          </div>
          <div class="slider-row">
            <div class="lab"><span>Max generator run</span><output class="mono">{draft.maxRunH} h</output></div>
            <input type="range" min="1" max="12" bind:value={draft.maxRunH} />
          </div>
          <div class="slider-row">
            <div class="lab"><span>Grid / gen charge rate</span><output class="mono">{draft.chargeA} A</output></div>
            <input type="range" min="0" max="120" step="5" bind:value={draft.chargeA} />
          </div>
          <div style="display:flex; gap:8px; align-items:center; margin-top:12px; flex-wrap:wrap;">
            <button class="btn primary" onclick={handleSaveThresholds} disabled={saveBusy}>
              {saveBusy ? 'Saving…' : 'Save thresholds'}
            </button>
            {#if saveMsg}<span class="panel-sub">{saveMsg}</span>{/if}
          </div>
          <p class="mock-note">
            {#if config.read_only_mode}
              Read-Only mode is on: inverter register writes stay blocked. These thresholds save to the Pi's config.
            {:else}
              Saving writes these thresholds to the Pi's config; the off-grid controller applies them.
            {/if}
          </p>
        {:else}
          <p class="panel-sub">Loading thresholds…</p>
        {/if}
      {/if}
    </div>
  </section>

  <!-- Generator + backup cards -->
  <div>
    <section class="panel mini" style="margin-bottom:14px;">
      <div class="top">
        <div class="mini-ic" aria-hidden="true">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 22h18M5 22V10l7-6 7 6v12" /><path d="M12 8v4l2.5 2.5" /></svg>
        </div>
        <div style="flex:1;">
          <h3>Generator</h3>
          <div class="sub">
            {#if ags}
              {ags.state} · AGS {ags.enabled ? 'armed' : 'off'}{fuelPct !== null ? ` · fuel ${fuelPct.toFixed(0)}%` : ''}
            {:else}Sign in to see generator status{/if}
          </div>
        </div>
        <span class="chip {ags?.state === 'running' ? 'ok' : 'off'}">{ags?.state ?? '—'}</span>
      </div>
      <div style="display:flex; gap:8px; margin-top:14px; flex-wrap:wrap;">
        <button class="btn primary" disabled={!ags || agsBusy} onclick={() => handleAgs('start')}>Start generator</button>
        <button class="btn" disabled={!ags || agsBusy} onclick={() => handleAgs('stop')}>Stop</button>
        <button class="btn" onclick={() => (detail = 'offgrid')}>Exercise schedule</button>
      </div>
      {#if agsMsg}<p class="panel-sub" style="margin:10px 0 0;">{agsMsg}</p>{/if}
      <div class="rows">
        <div class="r">
          <span>Interlocks</span>
          <b>
            {#if config}
              Fuel ≥ {config.offgrid.ags.min_fuel_cutoff_pct}% · temp OK · max-run {(config.offgrid.ags.max_run_minutes / 60).toFixed(0)} h
            {:else}—{/if}
          </b>
        </div>
        <div class="r"><span>Quiet hours</span><b>{quietHours} (emergencies only)</b></div>
        {#if ags}
          <div class="r"><span>Total runtime</span><b class="mono">{ags.stats.total_runtime_hours.toFixed(0)} h · {ags.stats.total_starts} starts</b></div>
        {/if}
      </div>
    </section>

    <section class="panel mini">
      <div class="top">
        <div class="mini-ic" aria-hidden="true">
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.6-6.3" /><path d="M21 3v6h-6" /></svg>
        </div>
        <div style="flex:1;">
          <h3>Backup &amp; updates</h3>
          <div class="sub">Encrypted .ospbak · signed OTA</div>
        </div>
        <span class="chip ok">v{snap?.system.version ?? '—'}</span>
      </div>
      <div style="display:flex; gap:8px; margin-top:14px; flex-wrap:wrap;">
        <button class="btn" disabled={backupBusy} onclick={handleDownloadBackup}>
          {backupBusy ? 'Creating backup…' : 'Download backup'}
        </button>
        <button class="btn" disabled={otaBusy} onclick={handleCheckUpdates}>
          {otaBusy ? 'Checking…' : 'Check for updates'}
        </button>
        {#if otaCheck?.update_available && otaCheck.signature_verified}
          <button class="btn primary" disabled={otaApplyBusy} onclick={handleApplyUpdate}>
            {otaApplyBusy ? 'Applying…' : `Apply update to v${otaCheck.latest_version}`}
          </button>
        {/if}
      </div>
      {#if backupMsg}<p class="panel-sub" style="margin:10px 0 0;">{backupMsg}</p>{/if}
      {#if otaMsg}<p class="panel-sub" style="margin:10px 0 0;">{otaMsg}</p>{/if}
      {#if otaCheck?.release_notes}
        <p class="panel-sub" style="margin:10px 0 0;">{otaCheck.release_notes}</p>
      {/if}
      <div class="rows">
        <div class="r">
          <span>Last backup</span>
          <b>{lastBackup ? `${new Date(lastBackup.created_at).toLocaleString()} · verified` : 'No backup recorded yet'}</b>
        </div>
        <div class="r">
          <span>Auto-rollback</span>
          <b>{offgrid?.hardware_guard.watchdog_enabled ? 'On — boot watchdog armed' : 'Off'}</b>
        </div>
      </div>
    </section>
  </div>
</div>

<!-- Detail sections: the existing engineering panels, reachable not removed -->
{#if detail}
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">
          {detail === 'power' ? 'Power & Control' : detail === 'automations' ? 'Automations' : 'Off-Grid Detail'}
        </h2>
        <div class="panel-sub">
          {detail === 'offgrid' ? 'AGS, CAN-BMS, load shedding, diagnostics, backups, Profile Studio' : 'Full engineering panel — the operate layer above stays the daily-use view.'}
        </div>
      </div>
      <button class="btn sm" onclick={() => (detail = null)}>Close detail</button>
    </div>
    {#if detail === 'power'}
      {#if config}
        <PowerManagement {config} onConfigUpdated={(c) => onConfigUpdated(c)} />
      {:else}
        <p class="panel-sub">Sign in as Edge Admin to open Power &amp; Control.</p>
      {/if}
    {:else if detail === 'automations'}
      <AutomationBuilder />
    {:else}
      <OffGridAutonomy />
    {/if}
  </section>
{/if}

<style>
  .ctl {
    padding: 6px 18px 16px;
  }
  .ctl h3 {
    font-size: 13px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-muted);
    margin: 16px 0 2px;
  }
  .switch {
    position: relative;
    width: 46px;
    height: 27px;
    flex: 0 0 46px;
    display: inline-block;
  }
  .switch input {
    -webkit-appearance: none;
    appearance: none;
    width: 46px;
    height: 27px;
    min-height: 27px;
    margin: 0;
    cursor: pointer;
    background: var(--border-strong);
    border-radius: 99px;
    transition: background 0.18s;
    position: relative;
    display: block;
    outline-offset: 2px;
    border: none;
    padding: 0;
  }
  .switch input::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 21px;
    height: 21px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.25);
    transition: transform 0.18s;
  }
  .switch input:checked {
    background: var(--battery);
  }
  .switch input:checked::after {
    transform: translateX(19px);
  }
  .switch input:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .toggle-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 0;
    border-top: 1px solid var(--border);
  }
  .toggle-row:first-of-type {
    border-top: 0;
  }
  .toggle-row .tx {
    flex: 1;
    min-width: 0;
  }
  .toggle-row .tx b {
    display: block;
    font-size: 13.5px;
    font-weight: 600;
  }
  .toggle-row .tx span {
    font-size: 12px;
    color: var(--text-muted);
  }
  .slider-row {
    padding: 12px 0;
    border-top: 1px solid var(--border);
  }
  .slider-row:first-of-type {
    border-top: 0;
  }
  .slider-row .lab {
    display: flex;
    justify-content: space-between;
    font-size: 13.5px;
    font-weight: 600;
    margin-bottom: 8px;
  }
  .slider-row .lab output {
    font-weight: 600;
  }
  input[type='range'] {
    width: 100%;
    accent-color: var(--solar);
    height: 28px;
  }
  .mock-note {
    font-size: 12px;
    color: var(--text-muted);
    margin-top: 14px;
  }
  .mini {
    padding: 15px 17px 16px;
  }
  .mini .top {
    display: flex;
    align-items: flex-start;
    gap: 11px;
  }
  .mini-ic {
    width: 40px;
    height: 40px;
    border-radius: 11px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    display: grid;
    place-items: center;
    flex: 0 0 40px;
    color: var(--text-muted);
  }
  .mini h3 {
    margin: 0;
    font-size: 14.5px;
    font-weight: 600;
  }
  .mini .sub {
    font-size: 12px;
    color: var(--text-muted);
  }
  .mini .rows {
    margin-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12.5px;
  }
  .mini .rows .r {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    color: var(--text-muted);
  }
  .mini .rows .r b {
    color: var(--text);
    font-weight: 600;
    text-align: right;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    font-weight: 700;
    padding: 3px 8px;
    border-radius: 99px;
    line-height: 1.5;
    white-space: nowrap;
  }
  .chip.ok {
    background: var(--battery-soft);
    color: var(--battery);
  }
  .chip.off {
    background: var(--surface-elevated);
    color: var(--text-muted);
  }
</style>
