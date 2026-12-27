<script lang="ts">
  // Settings safety group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AppConfig
  } from '../../types';
  import SettingsPanel from './SettingsPanel.svelte';

  import ResetButton from './ResetButton.svelte';

  let {
    busy = $bindable(),
    dangerArmed = $bindable(),
    draft = $bindable(),
    markDirty,
    resetPanel,
    safetyAck = $bindable(),
    safetyUnsafe,
    saveAppSection,
    saveOffGridSection,
  }: {
    busy: boolean;
    dangerArmed: string | null;
    draft: AppConfig;
    markDirty: () => void;
    resetPanel: (label: string, apply: (defaults: AppConfig) => void) => Promise<void>;
    safetyAck: boolean;
    safetyUnsafe: boolean;
    saveAppSection: (label: string) => Promise<void>;
    saveOffGridSection: (label: string) => Promise<void>;
  } = $props();
</script>

    <SettingsPanel title="Safety &amp; Writes">
  {#snippet sub()}
            The master gates for anything that touches hardware. Read-only is the default and the
            safe state — the daemon ships with it on.
          {/snippet}
  {#snippet actions()}
        <button
          class="btn sm primary"
          onclick={() => saveAppSection('Write safety')}
          disabled={busy || (safetyUnsafe && !safetyAck)}
        >
          Save Write Safety
        </button>{/snippet}

      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field" style="grid-column: 1 / -1;">
          <label style="display:flex; align-items:center; gap:8px; font-size:14px;">
            <input type="checkbox" bind:checked={draft.read_only_mode} onchange={markDirty} />
            <strong>Read-only mode {draft.read_only_mode ? 'ON — no hardware writes' : 'OFF — writes enabled'}</strong>
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            With read-only on, the UI, the REST API, and automations can only observe. Turning it
            off is what lets the app write inverter settings, start the generator, and shed loads.
          </div>
        </div>
      </div>

      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_ui_writes} onchange={markDirty} /> Allow UI writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_rest_writes} onchange={markDirty} /> Allow REST API writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_automation_writes} onchange={markDirty} /> Allow automation writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.global_dry_run} onchange={markDirty} /> Global dry-run (log writes, don't send them)
          </label>
        </div>
        <div class="field">
          <label for="set-writecap">Daily write cap per device (server clamps 1–500)</label>
          <input id="set-writecap" type="number" min="1" max="500" class="input mono" bind:value={draft.control.default_daily_write_cap} oninput={markDirty} />
          <div class="kpi-meta">EEPROM wear guard — the daemon refuses writes past this cap.</div>
        </div>
        <div class="field" style="grid-column: 1 / -1;">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_unverified_register_writes} onchange={markDirty} />
            <strong>Allow writes to unverified register maps</strong>
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            All 19 shipped profiles are unverified — their register addresses have not been
            bench-checked against the real inverter firmware. Enabling this lets the daemon write
            to addresses that may be wrong. Only enable after a live read-only Modbus scan
            confirms the map against your hardware.
          </div>
        </div>
      </div>

      {#if safetyUnsafe}
        <div class="kpi-card" style="border-color:var(--danger); padding:12px 14px;">
          <strong style="color:var(--danger);">This enables hardware writes.</strong>
          <div class="kpi-meta" style="margin:6px 0 10px;">
            With read-only off (or unverified-map writes allowed), the app can change inverter
            settings and start the generator. Make sure the register maps have been verified
            against your RX-12K first, and that the battery bank settings in the Power group
            match your real bank.
          </div>
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={safetyAck} />
            I understand this enables hardware writes to my inverter and generator
          </label>
        </div>
      {/if}

      <ResetButton label="Write safety" armed={dangerArmed === 'Write safety'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Write safety', (d) => { cur.read_only_mode = d.read_only_mode; cur.control = d.control; safetyAck = false; }); }} />
</SettingsPanel>
    <SettingsPanel title="Hardware Guard">
  {#snippet sub()}Watchdog and low-voltage safe shutdown — safety gates, grouped with write safety.{/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Hardware guard settings')} disabled={busy}>
          Save
        </button>{/snippet}
      <div style="border-top:1px solid var(--border); padding-top:14px; margin-bottom:14px;">
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.socketcan_tx_enabled} onchange={markDirty} /> SocketCAN TX enabled
            </label>
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.watchdog_enabled} onchange={markDirty} /> Hardware watchdog enabled
            </label>
          </div>
          <div class="field">
            <label for="hg-wd">Watchdog Timeout (s)</label>
            <input id="hg-wd" type="number" min="5" max="120" class="input mono" bind:value={draft.offgrid.hardware_guard.watchdog_timeout_seconds} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.low_voltage_shutdown_enabled} onchange={markDirty} /> Low-voltage safe shutdown enabled
            </label>
            <div class="kpi-meta" style="margin-top:4px;">
              Off by default on purpose — when on, the Pi checkpoints SQLite and powers itself off
              below the critical voltage.
            </div>
          </div>
          <div class="field">
            <label for="hg-lvd">Critical Shutdown Voltage (V)</label>
            <input id="hg-lvd" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.hardware_guard.critical_shutdown_voltage_v} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="hg-dwell">Shutdown Dwell (s)</label>
            <input id="hg-dwell" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.hardware_guard.shutdown_dwell_seconds} oninput={markDirty} />
            <div class="kpi-meta">Voltage must stay below the threshold this long before shutdown.</div>
          </div>
        </div>
      </div>

      <ResetButton label="Hardware guard" armed={dangerArmed === 'Hardware guard'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Hardware guard', (d) => { cur.offgrid.hardware_guard = d.offgrid.hardware_guard; }); }} />
</SettingsPanel>
