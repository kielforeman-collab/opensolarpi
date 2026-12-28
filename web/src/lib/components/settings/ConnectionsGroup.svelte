<script lang="ts">
  // Settings connections group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AppConfig
  } from '../../types';
  import {
    type SettingsGroupId
  } from '../../settingsGroups';
  import {
    fetchMqttBridge
  } from '../../api';
  import SettingsPanel from './SettingsPanel.svelte';

  import ResetButton from './ResetButton.svelte';

  let {
    busy = $bindable(),
    dangerArmed = $bindable(),
    draft = $bindable(),
    claimFirstOpen,
    markDirty,
    mqttBridgeConf = $bindable(),
    mqttPasswordCleared = $bindable(),
    mqttPasswordInput = $bindable(),
    onShowView,
    resetPanel,
    saveAppSection,
    selectGroup,
  }: {
    busy: boolean;
    dangerArmed: string | null;
    draft: AppConfig;
    /** True only for this group's first mount; claim inside the initial-fetch effect. */
    claimFirstOpen: () => boolean;
    markDirty: () => void;
    mqttBridgeConf: string;
    mqttPasswordCleared: boolean;
    mqttPasswordInput: string;
    onShowView?: (view: string, section?: string) => void;
    resetPanel: (label: string, apply: (defaults: AppConfig) => void) => Promise<void>;
    saveAppSection: (label: string) => Promise<void>;
    selectGroup: (id: SettingsGroupId) => void;
  } = $props();

  // First-open lazy fetch: claim on mount (not on selection, which
  // precedes the lazy chunk resolving) so the first entry fetches.
  let firstOpenStarted = false;
  $effect(() => {
    if (firstOpenStarted) return;
    firstOpenStarted = true;
    if (!claimFirstOpen()) return;
    fetchMqttBridge().then((t) => (mqttBridgeConf = t)).catch(() => (mqttBridgeConf = ''));
  });
</script>

    <SettingsPanel title="MQTT &amp; Home Assistant">
  {#snippet sub()}
            Broker connection, credentials, and discovery — previously only host, topic prefix, and
            three checkboxes were editable; port, username, and password were missing.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveAppSection('MQTT settings')} disabled={busy}>
          Save MQTT Settings
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.enabled} onchange={markDirty} /> MQTT enabled
          </label>
        </div>
        <div class="field">
          <label for="mq-host">Broker Host</label>
          <input id="mq-host" class="input mono" bind:value={draft.mqtt.host} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-port">Broker Port</label>
          <input id="mq-port" type="number" min="1" max="65535" class="input mono" bind:value={draft.mqtt.port} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-user">Username (optional)</label>
          <input id="mq-user" class="input mono" bind:value={draft.mqtt.username} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-pass">
            Password — {draft.mqtt.password ? 'stored on the Pi' : 'none stored'}
          </label>
          <input
            id="mq-pass"
            type="password"
            class="input mono"
            placeholder="Leave blank to keep the stored password"
            bind:value={mqttPasswordInput}
            oninput={markDirty}
            disabled={mqttPasswordCleared}
          />
        </div>
        <div class="field" style="display:flex; align-items:flex-end;">
          {#if mqttPasswordCleared}
            <button class="btn sm" onclick={() => (mqttPasswordCleared = false)}>Undo Clear</button>
          {:else}
            <button
              class="btn sm"
              style="color:var(--danger);"
              onclick={() => {
                markDirty();
                mqttPasswordCleared = true;
                mqttPasswordInput = '';
              }}
              disabled={!draft.mqtt.password}
            >
              Clear Stored Password
            </button>
          {/if}
        </div>
        <div class="field">
          <label for="mq-prefix">Topic Prefix</label>
          <input id="mq-prefix" class="input mono" bind:value={draft.mqtt.topic_prefix} oninput={markDirty} />
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.ha_discovery} onchange={markDirty} /> Home Assistant discovery
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.allow_setting_writes} onchange={markDirty} /> Allow /set writes via MQTT
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            Still gated by read-only mode and the write-safety gates — MQTT cannot bypass them.
          </div>
        </div>
      </div>
      {#if mqttBridgeConf}
        <div>
          <div class="kpi-label" style="margin-bottom:6px;">Generated Mosquitto Bridge Config</div>
          <pre class="codebox">{mqttBridgeConf}</pre>
        </div>
      {/if}

      <ResetButton label="MQTT" armed={dangerArmed === 'MQTT'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('MQTT', (d) => { cur.mqtt = { ...d.mqtt, password: cur.mqtt.password }; }); }} />
</SettingsPanel>
    <SettingsPanel title="Ecosystem Plugins">
  {#snippet sub()}
            Spot tariffs, smart meter, and EV charging. Editing lives in the Ecosystem &amp; Pi tab
            (one editor per setting, so two drafts can never clobber each other) — this is the
            overview, including whether each API token is stored.
          {/snippet}
      {#if draft.plugins}
        <div class="table-wrap">
          <table>
            <thead>
              <tr><th>Plugin</th><th>Enabled</th><th>Details</th><th>Token</th></tr>
            </thead>
            <tbody style="font-size:13px;">
              <tr>
                <td><strong>Spot Tariffs</strong></td>
                <td>{draft.plugins.spot_tariff.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">{draft.plugins.spot_tariff.provider} · {draft.plugins.spot_tariff.zone} · {draft.plugins.spot_tariff.currency} · +{draft.plugins.spot_tariff.surcharge_per_kwh}/kWh</td>
                <td>{draft.plugins.spot_tariff.api_token ? 'stored •••' : '—'}</td>
              </tr>
              <tr>
                <td><strong>Smart Meter</strong></td>
                <td>{draft.plugins.smart_meter.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">{draft.plugins.smart_meter.kind} · {draft.plugins.smart_meter.endpoint}</td>
                <td>{draft.plugins.smart_meter.api_token ? 'stored •••' : '—'}</td>
              </tr>
              <tr>
                <td><strong>EV Charger</strong></td>
                <td>{draft.plugins.ev_charger.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">
                  {draft.plugins.ev_charger.kind} · {draft.plugins.ev_charger.endpoint} ·
                  {draft.plugins.ev_charger.min_charge_amps}–{draft.plugins.ev_charger.max_charge_amps} A @
                  {draft.plugins.ev_charger.line_voltage_v} V · min SOC {draft.plugins.ev_charger.min_battery_soc_pct}% ·
                  {draft.plugins.ev_charger.excess_solar_mode ? 'excess-solar' : 'manual'} · buffer {draft.plugins.ev_charger.export_buffer_w} W
                </td>
                <td>—</td>
              </tr>
            </tbody>
          </table>
        </div>
        <p class="kpi-meta" style="margin-top:12px;">
          Tokens are never shown back and never sent as blank over a stored value — the Ecosystem
          editor and the server both preserve them.
        </p>
        <div class="settings-link-rows">
          <button class="settings-link-row" onclick={() => onShowView?.('settings', 'ecosystem')}>
            <span>Edit plugin tokens &amp; HDMI apply</span><span class="kpi-meta">Ecosystem &amp; Pi ›</span>
          </button>
        </div>
      {:else}
        <p class="kpi-meta">No plugin configuration on this daemon yet.</p>
      {/if}
    </SettingsPanel>
    <SettingsPanel title="Remote Access">
  {#snippet sub()}
            Tailscale remote access and site members live in Remote &amp; Sites —
            paired-device credentials are under Security.
          {/snippet}
      <div class="settings-link-rows">
        <button class="settings-link-row" onclick={() => onShowView?.('settings', 'remote')}>
          <span>Tailscale &amp; site members</span><span class="kpi-meta">Remote &amp; Sites ›</span>
        </button>
        <button class="settings-link-row" onclick={() => selectGroup('security')}>
          <span>Paired-device credentials</span><span class="kpi-meta">Security ›</span>
        </button>
      </div>
    </SettingsPanel>
