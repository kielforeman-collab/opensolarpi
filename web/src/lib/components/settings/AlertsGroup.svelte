<script lang="ts">
  // Settings alerts group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AlertChannelConfig,
    type AppConfig
  } from '../../types';
  import {
    testAlertChannel
  } from '../../api';
  import SettingsPanel from './SettingsPanel.svelte';

  let {
    busy = $bindable(),
    channelIsNew = $bindable(),
    channelTestStatus = $bindable(),
    channelTokenCleared = $bindable(),
    channelTokenInput = $bindable(),
    confirmDeleteId = $bindable(),
    draft = $bindable(),
    editingChannel = $bindable(),
    flash,
    markDirty,
    saveAppSection,
    saveOffGridSection,
  }: {
    busy: boolean;
    channelIsNew: boolean;
    channelTestStatus: string | null;
    channelTokenCleared: boolean;
    channelTokenInput: string;
    confirmDeleteId: string | null;
    draft: AppConfig;
    editingChannel: AlertChannelConfig | null;
    flash: (msg: string, isError?: boolean) => void;
    markDirty: () => void;
    saveAppSection: (label: string) => Promise<void>;
    saveOffGridSection: (label: string) => Promise<void>;
  } = $props();

  function startAddChannel() {
    editingChannel = {
      id: `channel-${Date.now().toString(36)}`,
      name: '',
      kind: 'ntfy',
      endpoint: 'https://ntfy.sh/opensolarpi-alerts',
      token_or_secret: null,
      enabled: true
    };
    channelIsNew = true;
    channelTokenInput = '';
    channelTokenCleared = false;
  }

  function startEditChannel(c: AlertChannelConfig) {
    editingChannel = JSON.parse(JSON.stringify(c));
    channelIsNew = false;
    channelTokenInput = '';
    channelTokenCleared = false;
  }

  function commitChannel() {
    if (!draft || !editingChannel) return;
    const c = editingChannel;
    if (!c.name.trim() || !c.endpoint.trim()) {
      flash('Alert channel needs a name and an endpoint.', true);
      return;
    }
    // Token rule: blank keeps the stored token ("***" sentinel, preserved
    // server-side by channel id); null only when explicitly cleared.
    c.token_or_secret = channelTokenCleared
      ? null
      : channelTokenInput.trim()
        ? channelTokenInput.trim()
        : channelIsNew
          ? null
          : '***';
    const idx = draft.alert_channels.findIndex((x) => x.id === c.id);
    if (idx >= 0) draft.alert_channels[idx] = JSON.parse(JSON.stringify(c));
    else draft.alert_channels.push(JSON.parse(JSON.stringify(c)));
    editingChannel = null;
    markDirty();
    flash('Alert channel staged — press "Save Alert Channels" to persist it.');
  }

  async function handleTestChannel(c: AlertChannelConfig) {
    channelTestStatus = 'Sending test notification...';
    try {
      const res = await testAlertChannel({
        ...c,
        // Test with the typed token when one was entered; otherwise test
        // without a token (the stored token is never sent back to the UI).
        token_or_secret: channelTokenInput.trim() ? channelTokenInput.trim() : null
      });
      channelTestStatus = res.ok ? 'Notification delivered.' : `Error: ${res.error}`;
    } catch (e: any) {
      channelTestStatus = `Error: ${e?.message ?? String(e)}`;
    }
  }
</script>

    <SettingsPanel title="Alert Channels">
  {#snippet sub()}
            Internet alert channels (ntfy, Gotify, Telegram, Discord, webhook). The old quick-test
            form never saved anything — channels here are real config: add one, test it, save it.
            Tokens are stored on the Pi and never shown back; leave the token blank to keep the
            stored one.
          {/snippet}
  {#snippet actions()}
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm primary" onclick={startAddChannel} disabled={busy}>+ Add Channel</button>
          <button class="btn sm primary" onclick={() => saveAppSection('Alert channels')} disabled={busy}>
            Save Alert Channels
          </button>
        </div>{/snippet}

      {#if draft.alert_channels.length === 0}
        <p class="kpi-meta" style="margin-bottom:12px;">No alert channels configured — nothing will notify you.</p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>Name</th><th>Kind</th><th>Endpoint</th><th>Token</th><th>Enabled</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each draft.alert_channels as c}
                <tr>
                  <td>{c.name}</td>
                  <td>{c.kind}</td>
                  <td>{c.endpoint}</td>
                  <td>{c.token_or_secret ? 'stored •••' : '—'}</td>
                  <td>{c.enabled ? 'Yes' : 'No'}</td>
                  <td style="white-space:nowrap;">
                    <button class="btn sm" onclick={() => startEditChannel(c)}>Edit</button>
                    <button class="btn sm" onclick={() => handleTestChannel(c)}>Test</button>
                    {#if confirmDeleteId === c.id}
                      <button
                        class="btn sm"
                        style="color:var(--danger);"
                        onclick={() => {
                          if (!draft) return;
                          draft.alert_channels = draft.alert_channels.filter((x) => x.id !== c.id);
                          confirmDeleteId = null;
                          markDirty();
                        }}
                      >
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmDeleteId = c.id)}>
                        Delete
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if channelTestStatus}
        <p class="kpi-meta mono" style="margin-bottom:12px;">{channelTestStatus}</p>
      {/if}

      {#if editingChannel}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {channelIsNew ? 'Add Alert Channel' : `Edit Channel · ${editingChannel.name || editingChannel.id}`}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="ch-name">Name</label>
              <input id="ch-name" class="input" bind:value={editingChannel.name} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="ch-kind">Channel Type</label>
              <select id="ch-kind" class="select" bind:value={editingChannel.kind} onchange={markDirty}>
                <option value="ntfy">ntfy</option>
                <option value="gotify">Gotify</option>
                <option value="telegram">Telegram Bot</option>
                <option value="discord">Discord Webhook</option>
                <option value="webhook">Generic Webhook</option>
              </select>
            </div>
            <div class="field">
              <label for="ch-ep">Endpoint URL</label>
              <input id="ch-ep" class="input mono" bind:value={editingChannel.endpoint} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="ch-tok">
                Token / Chat ID — {editingChannel.token_or_secret ? 'stored on the Pi' : 'none stored'}
              </label>
              <input
                id="ch-tok"
                type="password"
                class="input mono"
                placeholder="Leave blank to keep the stored token"
                bind:value={channelTokenInput}
                oninput={markDirty}
                disabled={channelTokenCleared}
              />
            </div>
          </div>
          <div style="display:flex; gap:16px; margin-bottom:12px; font-size:13px; flex-wrap:wrap; align-items:center;">
            <label><input type="checkbox" bind:checked={editingChannel.enabled} onchange={markDirty} /> Enabled</label>
            {#if channelTokenCleared}
              <button class="btn sm" onclick={() => (channelTokenCleared = false)}>Undo Clear Token</button>
            {:else}
              <button
                class="btn sm"
                style="color:var(--danger);"
                onclick={() => {
                  markDirty();
                  channelTokenCleared = true;
                  channelTokenInput = '';
                }}
                disabled={!editingChannel.token_or_secret}
              >
                Clear Stored Token
              </button>
            {/if}
          </div>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitChannel}>Stage Channel</button>
            <button class="btn sm" onclick={() => handleTestChannel(editingChannel!)}>Test This Channel</button>
            <button class="btn sm" onclick={() => (editingChannel = null)}>Cancel</button>
          </div>
        </div>
      {/if}

      <div style="border-top:1px solid var(--border); padding-top:14px; margin-top:14px;">
        <h3 class="panel-title" style="margin-bottom:10px;">Zero-Internet Local Alerts (LoRa / SMS / Beacon)</h3>
        <div class="field-grid" style="margin-bottom:12px;">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.meshtastic_enabled} onchange={markDirty} /> Meshtastic / LoRa enabled
            </label>
          </div>
          <div class="field">
            <label for="la-mesh-ep">Meshtastic Endpoint</label>
            <input id="la-mesh-ep" class="input mono" bind:value={draft.offgrid.local_alerts.meshtastic_endpoint} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="la-mesh-ch">Meshtastic Channel</label>
            <input id="la-mesh-ch" type="number" min="0" max="255" class="input mono" bind:value={draft.offgrid.local_alerts.meshtastic_channel} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.sms_modem_enabled} onchange={markDirty} /> USB GSM SMS modem enabled
            </label>
          </div>
          <div class="field">
            <label for="la-sms-port">SMS Modem Port</label>
            <input id="la-sms-port" class="input mono" bind:value={draft.offgrid.local_alerts.sms_modem_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="la-sms-to">SMS Recipient (E.164)</label>
            <input id="la-sms-to" class="input mono" placeholder="+16041234567" bind:value={draft.offgrid.local_alerts.sms_recipient_e164} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.cabin_beacon_enabled} onchange={markDirty} /> Cabin beacon / buzzer enabled
            </label>
          </div>
          <div class="field">
            <label for="la-beacon-pin">Cabin Beacon GPIO Pin</label>
            <input id="la-beacon-pin" type="number" min="0" max="27" class="input mono" bind:value={draft.offgrid.local_alerts.cabin_beacon_gpio_pin} oninput={markDirty} />
          </div>
        </div>
        <p class="kpi-meta" style="margin-bottom:12px;">
          SMS and the cabin beacon only report delivery when the hardware actually sends — a
          dispatch that never reaches the modem is reported as undelivered, not as sent.
        </p>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Local alert settings')} disabled={busy}>
          Save Local Alert Settings
        </button>
      </div>
    </SettingsPanel>
