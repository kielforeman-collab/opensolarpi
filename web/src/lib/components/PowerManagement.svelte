<script lang="ts">
  import { onMount } from 'svelte';
  import {
    fetchSettings,
    fetchSettingsAudit,
    saveConfig,
    writeSetting
  } from '../api';
  import type {
    AppConfig,
    DeviceSettingState,
    SettingsResponse,
    WriteResult
  } from '../types';

  interface Props {
    config: AppConfig;
    onConfigUpdated: (cfg: AppConfig) => void;
  }

  let { config, onConfigUpdated }: Props = $props();

  let settingsResp = $state<SettingsResponse | null>(null);
  let audits = $state<WriteResult[]>([]);
  let loading = $state(false);
  let selectedDevice = $state<string>('all');
  let selectedCategory = $state<string>('all');
  let draftValues = $state<Record<string, number>>({});
  let busyKey = $state<string | null>(null);
  let lastResult = $state<WriteResult | null>(null);
  let policyBanner = $state<string | null>(null);

  function settingUid(s: DeviceSettingState): string {
    return `${s.device_id}:${s.key}`;
  }

  async function refreshAll() {
    loading = true;
    try {
      const [sr, au] = await Promise.all([fetchSettings(), fetchSettingsAudit()]);
      settingsResp = sr;
      audits = au;
      const nextDrafts: Record<string, number> = { ...draftValues };
      for (const s of sr.settings) {
        const uid = settingUid(s);
        if (nextDrafts[uid] === undefined && s.current_value !== null) {
          nextDrafts[uid] = s.current_value;
        }
      }
      draftValues = nextDrafts;
    } finally {
      loading = false;
    }
  }

  async function saveSafetyPolicy() {
    try {
      const saved = await saveConfig(config);
      onConfigUpdated(saved);
      policyBanner = saved.read_only_mode
        ? 'Read-Only Safety Lock enabled — hardware writes blocked.'
        : 'Verified Bidirectional Control enabled with EEPROM wear protection.';
      setTimeout(() => (policyBanner = null), 4000);
      await refreshAll();
    } catch (e: any) {
      policyBanner = `Failed updating safety policy: ${e?.message}`;
    }
  }

  async function handleWrite(s: DeviceSettingState, dryRun: boolean) {
    const uid = settingUid(s);
    const val = Number(draftValues[uid] ?? s.current_value ?? 0);
    busyKey = uid;
    try {
      const res = await writeSetting({
        device_id: s.device_id,
        setting_key: s.key,
        value: val,
        dry_run: dryRun,
        reason: dryRun ? 'UI Dry-Run Preview' : 'Power Management UI'
      });
      lastResult = res;
      await refreshAll();
    } finally {
      busyKey = null;
    }
  }

  function statusColor(status: WriteResult['status']): string {
    switch (status) {
      case 'APPLIED':
        return 'var(--battery)';
      case 'UNCHANGED':
      case 'DRY_RUN':
        return 'var(--grid)';
      case 'COOLDOWN_BLOCKED':
      case 'DAILY_CAP_BLOCKED':
        return 'var(--solar)';
      default:
        return 'var(--danger)';
    }
  }

  const deviceOptions = $derived.by(() => {
    const map = new Map<string, string>();
    for (const s of settingsResp?.settings ?? []) {
      map.set(s.device_id, s.device_name);
    }
    return Array.from(map.entries());
  });

  const categories = ['all', 'mode', 'charging', 'tou', 'generator', 'smart_load'];

  const filteredSettings = $derived(
    (settingsResp?.settings ?? []).filter(
      (s) =>
        (selectedDevice === 'all' || s.device_id === selectedDevice) &&
        (selectedCategory === 'all' || s.category === selectedCategory)
    )
  );

  onMount(() => {
    refreshAll();
  });
</script>

<!-- Safety Gate & EEPROM Policy Card -->
<section class="panel" style="border-color: {config.read_only_mode ? 'var(--border-strong)' : 'var(--battery)'};">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Verified Settings Write Pipeline & Safety Gate</h2>
      <div class="panel-sub">
        Opt-in safety lock · Quiet-line RS485 bus lock · Write-only-on-change diffing · EEPROM cooldown & daily caps · Verified read-back
      </div>
    </div>
    <span class="status-chip">
      <span
        class="status-dot"
        class:live={!config.read_only_mode}
        style="background: {config.read_only_mode ? 'var(--solar)' : 'var(--battery)'};"
      ></span>
      {config.read_only_mode ? 'Read-Only Safety Lock' : config.control.global_dry_run ? 'Control Active (Global Dry-Run)' : 'Verified Control Active'}
    </span>
  </div>

  <div class="policy-row">
    <label class="toggle-pill">
      <input type="checkbox" checked={!config.read_only_mode} onchange={(e) => (config.read_only_mode = !(e.currentTarget as HTMLInputElement).checked)} />
      <span><strong>Enable Bidirectional Writes</strong> (unlock Read-Only mode)</span>
    </label>
    <label class="toggle-pill">
      <input type="checkbox" bind:checked={config.control.allow_ui_writes} />
      <span>UI Writes</span>
    </label>
    <label class="toggle-pill">
      <input type="checkbox" bind:checked={config.control.allow_rest_writes} />
      <span>REST / WS / CLI</span>
    </label>
    <label class="toggle-pill">
      <input type="checkbox" bind:checked={config.control.allow_automation_writes} />
      <span>Automation Engine</span>
    </label>
    <label class="toggle-pill">
      <input type="checkbox" bind:checked={config.mqtt.allow_setting_writes} />
      <span>MQTT /set</span>
    </label>
    <label class="toggle-pill">
      <input type="checkbox" bind:checked={config.control.global_dry_run} />
      <span>Global Dry-Run Simulation</span>
    </label>
    <label
      class="toggle-pill"
      style="border-color: {config.control.allow_unverified_register_writes ? 'var(--danger)' : 'var(--border)'};"
      title="Profiles without register_map_verified: true are write-blocked by default until verified against the OEM Modbus manual."
    >
      <input type="checkbox" bind:checked={config.control.allow_unverified_register_writes} />
      <span>Allow Unverified Register Maps (Expert)</span>
    </label>
  </div>

  <div style="display:flex; align-items:center; gap:12px; margin-top:14px; flex-wrap:wrap;">
    <div class="field" style="width:180px;">
      <label for="daily-cap">Daily Device EEPROM Cap</label>
      <input id="daily-cap" class="input mono" type="number" min="1" max="500" bind:value={config.control.default_daily_write_cap} />
    </div>
    <button class="btn primary" style="margin-top:18px;" onclick={saveSafetyPolicy}>
      Save Control Policy
    </button>
    <button class="btn" style="margin-top:18px;" onclick={refreshAll} disabled={loading}>
      {loading ? 'Reading Registers...' : 'Refresh Live Registers'}
    </button>
    {#if policyBanner}
      <span class="kpi-meta mono" style="margin-top:18px; color:var(--battery);">{policyBanner}</span>
    {/if}
  </div>
</section>

{#if lastResult}
  <section class="panel" style="border-color: {statusColor(lastResult.status)};">
    <div class="panel-header" style="margin-bottom:6px;">
      <div class="mono" style="font-size:13px;">
        <strong style="color:{statusColor(lastResult.status)};">[{lastResult.status}]</strong>
        {lastResult.device_id}.{lastResult.setting_key} (reg 0x{lastResult.address.toString(16).toUpperCase().padStart(4, '0')})
      </div>
      <span class="kpi-meta mono">
        prev: {lastResult.previous_value ?? '—'} → req: {lastResult.requested_value} → verified: {lastResult.verified_value ?? '—'} · {lastResult.latency_ms}ms
      </span>
    </div>
    <div class="panel-sub">{lastResult.message}</div>
  </section>
{/if}

<!-- Inverter Settings Editor -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Inverter Settings Editor (RUiXU RX-12K & EG4 12000XP)</h2>
      <div class="panel-sub">Work modes, grid/solar charge limits, TOU timer schedules, generator & smart-load thresholds</div>
    </div>
    <div style="display:flex; gap:8px; flex-wrap:wrap; align-items:center;">
      <select class="select" bind:value={selectedDevice}>
        <option value="all">All Inverters</option>
        {#each deviceOptions as [id, name]}
          <option value={id}>{name} ({id})</option>
        {/each}
      </select>
      <div class="btn-group">
        {#each categories as cat}
          <button
            class="btn sm"
            class:primary={selectedCategory === cat}
            onclick={() => (selectedCategory = cat)}
          >
            {cat === 'all' ? 'All' : cat.replace('_', ' ')}
          </button>
        {/each}
      </div>
    </div>
  </div>

  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th>Device / Setting</th>
          <th>Current Verified</th>
          <th>Target Value</th>
          <th>EEPROM Guard</th>
          <th>Action</th>
        </tr>
      </thead>
      <tbody>
        {#each filteredSettings as s (settingUid(s))}
          {@const uid = settingUid(s)}
          {@const enumEntries = Object.entries(s.enum_values).sort((a, b) => Number(a[0]) - Number(b[0]))}
          <tr>
            <td>
              <div style="font-weight:600;">{s.label}</div>
              <div class="panel-sub mono">
                {s.device_name} · {s.key} · reg {s.address} (0x{s.address.toString(16).toUpperCase()})
              </div>
              {#if s.description}
                <div class="panel-sub" style="margin-top:2px;">{s.description}</div>
              {/if}
            </td>
            <td class="mono">
              {#if s.current_value !== null}
                <span style="font-weight:600;">
                  {s.current_label ? `${s.current_label} (${s.current_value})` : `${s.current_value}${s.unit ? ` ${s.unit}` : ''}`}
                </span>
              {:else}
                <span class="c-danger">Unreadable</span>
              {/if}
            </td>
            <td>
              {#if enumEntries.length > 0}
                <select
                  class="select mono"
                  value={String(draftValues[uid] ?? s.current_value ?? 0)}
                  onchange={(e) => (draftValues[uid] = Number((e.currentTarget as HTMLSelectElement).value))}
                >
                  {#each enumEntries as [raw, lbl]}
                    <option value={raw}>{lbl} ({raw})</option>
                  {/each}
                </select>
              {:else}
                <div style="display:flex; align-items:center; gap:6px;">
                  <input
                    class="input mono"
                    style="width:105px;"
                    type="number"
                    min={s.min ?? undefined}
                    max={s.max ?? undefined}
                    step={s.scale}
                    value={draftValues[uid] ?? s.current_value ?? 0}
                    oninput={(e) => (draftValues[uid] = Number((e.currentTarget as HTMLInputElement).value))}
                  />
                  {#if s.unit}
                    <span class="mono panel-sub">{s.unit}</span>
                  {/if}
                  {#if s.min !== null && s.max !== null}
                    <span class="mono panel-sub">({s.min}–{s.max})</span>
                  {/if}
                </div>
              {/if}
            </td>
            <td class="mono" style="font-size:12px;">
              <div>{s.writes_today}/{s.daily_write_limit} today</div>
              <div class="panel-sub">
                {s.cooldown_remaining_s > 0 ? `cooldown ${s.cooldown_remaining_s}s` : `${s.eeprom_cooldown_s}s guard`}
              </div>
            </td>
            <td>
              <div style="display:flex; gap:6px;">
                <button
                  class="btn sm"
                  onclick={() => handleWrite(s, true)}
                  disabled={busyKey === uid}
                  title="Validate bounds and diff against inverter register without writing EEPROM"
                >
                  Dry-Run
                </button>
                <button
                  class="btn sm primary"
                  onclick={() => handleWrite(s, false)}
                  disabled={busyKey === uid || config.read_only_mode}
                  title={config.read_only_mode ? 'Unlock Read-Only mode above to write' : 'Write holding register and verify read-back'}
                >
                  {busyKey === uid ? 'Verifying...' : 'Apply'}
                </button>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<!-- Verified Write Audit Log -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Verified Settings Write Audit Log</h2>
      <div class="panel-sub">Every UI, Automation, MQTT /set, REST, WebSocket, and CLI write attempt persisted in SQLite WAL</div>
    </div>
  </div>
  {#if audits.length === 0}
    <p class="panel-sub">No setting writes recorded yet. Try clicking Dry-Run on any setting above to test the verified diff pipeline.</p>
  {:else}
    <div class="table-wrap" style="max-height:300px; overflow-y:auto;">
      <table>
        <thead>
          <tr>
            <th>Time</th>
            <th>Status</th>
            <th>Source</th>
            <th>Device / Setting</th>
            <th>Change (Verified)</th>
            <th>Details</th>
          </tr>
        </thead>
        <tbody class="mono" style="font-size:12px;">
          {#each audits as a}
            <tr>
              <td>{new Date(a.timestamp).toLocaleTimeString()}</td>
              <td style="color:{statusColor(a.status)}; font-weight:600;">{a.status}</td>
              <td>{a.source}</td>
              <td>{a.device_id}.{a.setting_key}</td>
              <td>{a.previous_value ?? '—'} → {a.requested_value} ({a.verified_value ?? '—'})</td>
              <td style="font-family:var(--font-sans); color:var(--text-muted);">{a.message}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .policy-row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  .toggle-pill {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 6px 11px;
    border-radius: var(--radius-sm);
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    font-size: 13px;
    cursor: pointer;
  }
</style>
