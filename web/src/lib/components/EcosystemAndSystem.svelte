<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import {
    fetchEvCharger,
    fetchSmartMeter,
    fetchSpotTariffs,
    fetchSysStatus,
    provisionWifi,
    refreshSpotTariffs,
    rollbackOtaVersion,
    savePluginsConfig,
    sendEvControl,
    switchHdmiMode
  } from '../api';
  import type {
    AppConfig,
    ApplianceSystemStatus,
    EvChargerStatus,
    HdmiMode,
    PluginsConfig,
    SmartMeterReading,
    SpotTariffSchedule
  } from '../types';

  let {
    config,
    onConfigUpdated
  }: {
    config: AppConfig | null;
    onConfigUpdated: () => void;
  } = $props();

  let sysStatus = $state<ApplianceSystemStatus | null>(null);
  let spotSchedule = $state<SpotTariffSchedule | null>(null);
  let smartMeter = $state<SmartMeterReading | null>(null);
  let evStatus = $state<EvChargerStatus | null>(null);
  let banner = $state<string | null>(null);
  let busy = $state(false);

  // Wi-Fi provisioning form
  let wifiSsid = $state('');
  let wifiPass = $state('');
  let wifiCountry = $state('US');

  // Manual EV amps slider
  let manualEvAmps = $state(16);

  // Plugin API tokens: the server only ever returns the redacted sentinel
  // "***" for a stored token, and PUT /api/v1/plugins/config now preserves
  // "***" (see preserve_redacted_plugin_tokens). These inputs therefore mean:
  //   ""      -> keep the stored token (sent as "***")
  //   typed   -> replace the stored token with the typed value
  //   cleared -> explicitly clear the stored token (sent as null)
  // A draft `null` must NEVER be sent over a stored token — that is how a
  // stored Amber token used to get wiped on save.
  let spotTokenInput = $state('');
  let meterTokenInput = $state('');
  let spotTokenCleared = $state(false);
  let meterTokenCleared = $state(false);
  // True once the draft has been synced from a real GET /config. Saving
  // before this point would send the hardcoded draft defaults (null tokens)
  // over the stored config, so every Save button stays disabled until then.
  let pluginsLoaded = $state(false);

  // Editable plugins draft synced from config
  let pluginsDraft = $state<PluginsConfig>({
    spot_tariff: {
      enabled: false,
      provider: 'epex_spot',
      zone: 'DE-LU',
      currency: 'EUR',
      api_token: null,
      surcharge_per_kwh: 0.08
    },
    smart_meter: {
      enabled: false,
      kind: 'shelly_pro3_em',
      endpoint: 'http://192.168.1.55',
      api_token: null
    },
    ev_charger: {
      enabled: false,
      kind: 'open_evse',
      endpoint: 'http://openevse.local',
      excess_solar_mode: true,
      min_battery_soc_pct: 60,
      min_charge_amps: 6,
      max_charge_amps: 32,
      line_voltage_v: 240,
      export_buffer_w: 250
    }
  });

  // Draft-clobber guard (Phase 1.4): a background config refresh
  // must never overwrite unsaved plugin edits or typed tokens.
  // Dirtiness is detected by comparing the draft to the last synced
  // server copy, so every input is covered without per-field flags.
  let syncedPluginsJson: string | null = null;
  function pluginsDirty(): boolean {
    if (syncedPluginsJson === null) return false;
    return (
      JSON.stringify(pluginsDraft) !== syncedPluginsJson ||
      spotTokenInput !== '' ||
      meterTokenInput !== '' ||
      spotTokenCleared ||
      meterTokenCleared
    );
  }
  $effect(() => {
    const plugins = config?.plugins;
    if (!plugins) return;
    // Untracked: reading/writing the draft here must not make this
    // effect re-run on its own sync (or on every keystroke).
    untrack(() => {
      if (pluginsDirty()) return;
      pluginsDraft = JSON.parse(JSON.stringify(plugins));
      syncedPluginsJson = JSON.stringify(plugins);
      // A fresh sync means "keep whatever is stored" until the user types.
      spotTokenInput = '';
      meterTokenInput = '';
      spotTokenCleared = false;
      meterTokenCleared = false;
      pluginsLoaded = true;
    });
  });

  function showBanner(msg: string) {
    banner = msg;
    setTimeout(() => {
      if (banner === msg) banner = null;
    }, 5000);
  }

  async function refreshAll() {
    try {
      const [sys, spot, meter, ev] = await Promise.all([
        fetchSysStatus(),
        fetchSpotTariffs(),
        fetchSmartMeter(),
        fetchEvCharger()
      ]);
      sysStatus = sys;
      spotSchedule = spot;
      smartMeter = meter;
      evStatus = ev;
    } catch (e: any) {
      showBanner(`Refresh error: ${e?.message ?? String(e)}`);
    }
  }

  async function handleSwitchHdmi(mode: HdmiMode) {
    busy = true;
    try {
      const res = await switchHdmiMode(mode);
      showBanner(res.message);
      await refreshAll();
      onConfigUpdated();
    } catch (e: any) {
      showBanner(`HDMI switch failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleWifiProvision() {
    if (!wifiSsid.trim()) {
      showBanner('Enter a Wi-Fi SSID first.');
      return;
    }
    busy = true;
    try {
      const res = await provisionWifi({
        ssid: wifiSsid.trim(),
        password: wifiPass,
        country: wifiCountry
      });
      wifiPass = '';
      showBanner(res.message);
      await refreshAll();
    } catch (e: any) {
      showBanner(`Wi-Fi provisioning failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleOtaRollback() {
    busy = true;
    try {
      const res = await rollbackOtaVersion();
      showBanner(res.message);
      await refreshAll();
    } catch (e: any) {
      showBanner(`Rollback: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleSavePlugins() {
    if (!pluginsLoaded) {
      showBanner('Plugin settings are still loading — wait a moment, then save again.');
      return;
    }
    busy = true;
    try {
      const payload: PluginsConfig = JSON.parse(JSON.stringify(pluginsDraft));
      // Token rule (see the comment above the token inputs): blank input
      // keeps the stored token via the "***" sentinel the server preserves;
      // null is sent only when the user explicitly clicked "Clear token".
      payload.spot_tariff.api_token = spotTokenCleared
        ? null
        : spotTokenInput.trim()
          ? spotTokenInput.trim()
          : '***';
      payload.smart_meter.api_token = meterTokenCleared
        ? null
        : meterTokenInput.trim()
          ? meterTokenInput.trim()
          : '***';
      await savePluginsConfig(payload);
      syncedPluginsJson = JSON.stringify(pluginsDraft);
      spotTokenInput = '';
      meterTokenInput = '';
      spotTokenCleared = false;
      meterTokenCleared = false;
      showBanner('Ecosystem plugin configuration saved.');
      await refreshAll();
      onConfigUpdated();
    } catch (e: any) {
      showBanner(`Save failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleRefreshSpot() {
    busy = true;
    try {
      spotSchedule = await refreshSpotTariffs();
      showBanner(
        spotSchedule.fallback_active
          ? `Spot refresh: live ${spotSchedule.provider} feed unreachable — showing the offline duck-curve estimate.`
          : `Refreshed ${spotSchedule.provider} (${spotSchedule.zone}) from ${spotSchedule.source}.`
      );
    } catch (e: any) {
      showBanner(`Spot refresh failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleEvCommand(mode: 'auto_solar' | 'charge' | 'pause') {
    busy = true;
    try {
      const res = await sendEvControl({
        mode,
        amps: mode === 'charge' ? Number(manualEvAmps) : undefined
      });
      showBanner(res.message);
      evStatus = await fetchEvCharger();
    } catch (e: any) {
      showBanner(`EV command failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    refreshAll();
  });
</script>

{#if banner}
  <div class="panel" style="margin-bottom:14px; border-color:var(--solar); padding:10px 14px;">
    <span class="mono" style="font-size:12.5px;">{banner}</span>
  </div>
{/if}

<div class="grid-2" style="margin-bottom:16px;">
  <!-- Raspberry Pi Appliance: HDMI & Signed OTA -->
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Raspberry Pi Appliance Control</h2>
        <div class="panel-sub">Headless HDMI power management, ML-DSA-87-signed OTA updates &amp; 60s auto-rollback</div>
      </div>
      <button class="btn sm" onclick={refreshAll} disabled={busy}>Refresh</button>
    </div>

    {#if sysStatus}
      <div style="margin-bottom:14px;">
        <div class="kpi-label" style="margin-bottom:6px;">HDMI Display Output Mode</div>
        <div style="display:flex; gap:8px; flex-wrap:wrap; margin-bottom:8px;">
          <button
            class="btn sm"
            class:primary={sysStatus.hdmi.active_mode === 'disabled'}
            onclick={() => handleSwitchHdmi('disabled')}
            disabled={busy}
          >
            Disabled (Headless)
          </button>
          <button
            class="btn sm"
            class:primary={sysStatus.hdmi.active_mode === 'console'}
            onclick={() => handleSwitchHdmi('console')}
            disabled={busy}
          >
            TTY Console
          </button>
          <button
            class="btn sm"
            class:primary={sysStatus.hdmi.active_mode === 'kiosk'}
            onclick={() => handleSwitchHdmi('kiosk')}
            disabled={busy}
          >
            Touchscreen Kiosk
          </button>
        </div>
        <div class="kpi-meta">
          {sysStatus.hdmi.note}
          {#if sysStatus.hdmi.estimated_power_savings_mw > 0}
            · Saves ~{sysStatus.hdmi.estimated_power_savings_mw}mW &amp; ~{sysStatus.hdmi.estimated_ram_savings_mb}MB RAM
          {/if}
        </div>
      </div>

      <div style="border-top:1px solid var(--border); padding-top:12px;">
        <div class="kpi-label" style="margin-bottom:6px;">ML-DSA-87-Signed Atomic OTA Releases</div>
        <div style="display:flex; justify-content:space-between; align-items:center; gap:10px; flex-wrap:wrap;">
          <div>
            <div class="mono" style="font-size:13px;">
              Active: <strong>v{sysStatus.ota.active_version}</strong>
              {#if sysStatus.ota.previous_version}
                · Previous: v{sysStatus.ota.previous_version}
              {/if}
            </div>
            <div class="kpi-meta" style="margin-top:3px;">
              Watchdog: {sysStatus.ota.watchdog_seconds}s · {sysStatus.ota.last_event}
            </div>
          </div>
          <button
            class="btn sm"
            onclick={handleOtaRollback}
            disabled={busy || !sysStatus.ota.previous_version}
          >
            Restore Previous Version
          </button>
        </div>
      </div>
    {:else}
      <p class="kpi-meta">Loading appliance status…</p>
    {/if}
  </section>

  <!-- SoftAP + BLE Wi-Fi Onboarding & SD-Safe Diagnostics -->
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Wi-Fi Provisioning &amp; Appliance Health</h2>
        <div class="panel-sub">Zero-SSH SoftAP fallback, BLE GATT onboarding &amp; volatile RAM journald</div>
      </div>
    </div>

    {#if sysStatus}
      <div class="grid-2" style="gap:10px; margin-bottom:12px;">
        <div class="field">
          <span class="kpi-label">SoftAP Fallback SSID</span>
          <div class="mono" style="font-size:13px;">{sysStatus.wifi.softap_ssid}</div>
        </div>
        <div class="field">
          <span class="kpi-label">Setup Hotspot Password</span>
          <div class="mono" style="font-size:13px;">
            {sysStatus.wifi.hotspot_password_is_default
              ? 'Default (opensolarpi) — change in Settings → Security'
              : 'Changed ✓'}
          </div>
        </div>
        <div class="field">
          <span class="kpi-label">mDNS Discovery</span>
          <div class="mono" style="font-size:12px;">{sysStatus.wifi.mdns_service}</div>
        </div>
        <div class="field">
          <span class="kpi-label">Active Wi-Fi / LAN IP</span>
          <div class="mono" style="font-size:12.5px;">
            {sysStatus.wifi.active_ssid ?? 'Ethernet / Host'} · {sysStatus.wifi.lan_ip ?? '—'}
          </div>
        </div>
        <div class="field">
          <span class="kpi-label">SD Card Protection</span>
          <div class="mono" style="font-size:12px;">
            {sysStatus.wifi.volatile_journald ? 'Volatile RAM journald (Active)' : 'Standard host journald'}
          </div>
        </div>
      </div>

      <div class="grid-3" style="gap:8px; margin-bottom:10px;">
        <div class="field">
          <label for="wifi-ssid">Wi-Fi SSID</label>
          <input id="wifi-ssid" class="input" placeholder="HomeSolarWiFi" bind:value={wifiSsid} />
        </div>
        <div class="field">
          <label for="wifi-pass">Password</label>
          <input id="wifi-pass" type="password" class="input" placeholder="••••••••" bind:value={wifiPass} />
        </div>
        <div class="field">
          <label for="wifi-cc">Country</label>
          <input id="wifi-cc" class="input mono" bind:value={wifiCountry} />
        </div>
      </div>
      <button class="btn sm primary" onclick={handleWifiProvision} disabled={busy}>
        Apply Wi-Fi Credentials
      </button>
    {/if}
  </section>
</div>

<!-- Dynamic EU/UK/AU Spot Tariffs -->
<section class="panel" style="margin-bottom:16px;">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Dynamic Spot Tariffs (EU / UK / AU)</h2>
      <div class="panel-sub">NordPool, EPEX Spot, Octopus Agile &amp; Amber Electric hourly pricing with offline fallback</div>
    </div>
    <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
      <label style="display:flex; align-items:center; gap:6px; font-size:12px;">
        <input type="checkbox" bind:checked={pluginsDraft.spot_tariff.enabled} />
        Enabled
      </label>
      <button class="btn sm" onclick={handleRefreshSpot} disabled={busy}>Refresh Spot Rates</button>
      <button class="btn sm primary" onclick={handleSavePlugins} disabled={busy || !pluginsLoaded}>
        Save Plugin Settings
      </button>
    </div>
  </div>

  <div class="grid-4" style="gap:10px; margin-bottom:14px;">
    <div class="field">
      <label for="spot-provider">Market Provider</label>
      <select id="spot-provider" class="select" bind:value={pluginsDraft.spot_tariff.provider}>
        <option value="nord_pool">NordPool (SE/NO/DK/FI)</option>
        <option value="epex_spot">EPEX Spot (DE-LU/FR/NL/AT)</option>
        <option value="octopus_agile">Octopus Agile (UK)</option>
        <option value="amber_electric">Amber Electric (AU)</option>
      </select>
    </div>
    <div class="field">
      <label for="spot-zone">Bidding Zone / Region</label>
      <input id="spot-zone" class="input mono" bind:value={pluginsDraft.spot_tariff.zone} />
    </div>
    <div class="field">
      <label for="spot-currency">Currency</label>
      <input id="spot-currency" class="input mono" bind:value={pluginsDraft.spot_tariff.currency} />
    </div>
    <div class="field">
      <label for="spot-surcharge">Grid/VAT Surcharge (/kWh)</label>
      <input
        id="spot-surcharge"
        type="number"
        step="0.01"
        class="input mono"
        bind:value={pluginsDraft.spot_tariff.surcharge_per_kwh}
      />
    </div>
    <div class="field" style="grid-column: span 2;">
      <label for="spot-token">
        API Token (Amber / paid feeds) — {config?.plugins?.spot_tariff.api_token
          ? 'stored on the Pi'
          : 'none stored'}
      </label>
      <input
        id="spot-token"
        type="password"
        class="input mono"
        placeholder="Leave blank to keep the stored token"
        bind:value={spotTokenInput}
        disabled={spotTokenCleared}
      />
    </div>
    <div class="field" style="display:flex; align-items:flex-end;">
      {#if spotTokenCleared}
        <button
          class="btn sm"
          onclick={() => {
            spotTokenCleared = false;
          }}
        >
          Undo Clear
        </button>
      {:else}
        <button
          class="btn sm"
          style="color:var(--danger);"
          onclick={() => {
            spotTokenCleared = true;
            spotTokenInput = '';
          }}
          disabled={!config?.plugins?.spot_tariff.api_token}
        >
          Clear Stored Token
        </button>
      {/if}
    </div>
  </div>

  {#if spotSchedule}
    {#if spotSchedule.fallback_active}
      <div
        class="kpi-card"
        style="margin-bottom:14px; border-color:var(--danger);"
        role="alert"
      >
        <div class="mono" style="font-size:12px;">
          <strong>OFFLINE ESTIMATE — not live market prices.</strong>
          The {spotSchedule.provider} feed ({spotSchedule.zone}) could not be reached, so these
          rates come from the built-in offline duck-curve model. Automations using them are
          running on estimates. Check the connection and press Refresh Spot Rates to retry the
          live feed.
        </div>
      </div>
    {/if}
    <div class="grid-4" style="gap:10px; margin-bottom:14px;">
      <div class="kpi-card">
        <div class="kpi-label">Current Spot Rate</div>
        <div class="kpi-value mono">{spotSchedule.current_price_per_kwh.toFixed(3)} {spotSchedule.currency}</div>
        <div class="kpi-meta">
          {#if spotSchedule.fallback_active}
            Estimated (offline model) · {spotSchedule.source}
          {:else}
            Live · {spotSchedule.source}
          {/if}
        </div>
      </div>
      <div class="kpi-card">
        <div class="kpi-label">24h Min / Max</div>
        <div class="kpi-value mono">
          {spotSchedule.min_price_per_kwh.toFixed(3)} / {spotSchedule.max_price_per_kwh.toFixed(3)}
        </div>
        <div class="kpi-meta">Avg: {spotSchedule.avg_price_per_kwh.toFixed(3)} {spotSchedule.currency}/kWh</div>
      </div>
      <div class="kpi-card" style="grid-column: span 2;">
        <div class="kpi-label">Cheapest Charging Windows</div>
        <div class="kpi-value mono" style="font-size:17px;">
          {spotSchedule.cheapest_hours.join(' · ')}
        </div>
        <div class="kpi-meta">Use in Automations to pre-charge battery or EV during negative/low spot windows</div>
      </div>
    </div>

    <div style="display:grid; grid-template-columns: repeat(auto-fit, minmax(56px, 1fr)); gap:4px; align-items:end; height:96px; padding-top:10px;">
      {#each spotSchedule.slots.slice(0, 24) as slot}
        {@const maxVal = Math.max(spotSchedule.max_price_per_kwh, 0.05)}
        {@const pct = Math.max(8, Math.round((Math.max(0, slot.all_in_per_kwh) / maxVal) * 100))}
        {@const isCheap = spotSchedule.cheapest_hours.includes(slot.hour_label)}
        <div
          title="{slot.hour_label}: {slot.all_in_per_kwh.toFixed(3)} {spotSchedule.currency}/kWh"
          style="display:flex; flex-direction:column; align-items:center; gap:3px; height:100%; justify-content:flex-end;"
        >
          <div
            style="width:100%; height:{pct}%; border-radius:3px 3px 0 0; background:{isCheap ? 'var(--battery)' : slot.all_in_per_kwh > spotSchedule.avg_price_per_kwh * 1.15 ? 'var(--danger)' : 'var(--grid)'};"
          ></div>
          <span class="mono" style="font-size:9px; color:var(--text-muted);">{slot.hour_label.slice(0, 2)}</span>
        </div>
      {/each}
    </div>
  {/if}
</section>

<!-- Smart Meters + Excess Solar EV Charging -->
<div class="grid-2">
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Smart Meter Plugin</h2>
        <div class="panel-sub">Shelly Pro 3EM, Shelly EM &amp; Emporia Vue local HTTP/ESPHome polling</div>
      </div>
      <label style="display:flex; align-items:center; gap:6px; font-size:12px;">
        <input type="checkbox" bind:checked={pluginsDraft.smart_meter.enabled} />
        Enabled
      </label>
    </div>

    <div class="grid-2" style="gap:10px; margin-bottom:12px;">
      <div class="field">
        <label for="meter-kind">Meter Model</label>
        <select id="meter-kind" class="select" bind:value={pluginsDraft.smart_meter.kind}>
          <option value="shelly_pro3_em">Shelly Pro 3EM (Gen2 RPC)</option>
          <option value="shelly_em">Shelly EM (Gen1 HTTP)</option>
          <option value="emporia_vue">Emporia Vue (Local ESPHome)</option>
        </select>
      </div>
      <div class="field">
        <label for="meter-url">Local Endpoint</label>
        <input id="meter-url" class="input mono" bind:value={pluginsDraft.smart_meter.endpoint} />
      </div>
      <div class="field">
        <label for="meter-token">
          API Token — {config?.plugins?.smart_meter.api_token ? 'stored on the Pi' : 'none stored'}
        </label>
        <input
          id="meter-token"
          type="password"
          class="input mono"
          placeholder="Leave blank to keep the stored token"
          bind:value={meterTokenInput}
          disabled={meterTokenCleared}
        />
      </div>
      <div class="field" style="display:flex; align-items:flex-end;">
        {#if meterTokenCleared}
          <button
            class="btn sm"
            onclick={() => {
              meterTokenCleared = false;
            }}
          >
            Undo Clear
          </button>
        {:else}
          <button
            class="btn sm"
            style="color:var(--danger);"
            onclick={() => {
              meterTokenCleared = true;
              meterTokenInput = '';
            }}
            disabled={!config?.plugins?.smart_meter.api_token}
          >
            Clear Stored Token
          </button>
        {/if}
      </div>
    </div>

    {#if smartMeter}
      <div class="kpi-card" style="margin-bottom:10px;">
        <div class="kpi-label">Grid CT Reading ({smartMeter.online ? 'ONLINE' : 'STANDBY'})</div>
        <div class="kpi-value mono">{Math.round(smartMeter.total_power_w)} W</div>
        <div class="kpi-meta">
          L1: {Math.round(smartMeter.phase_l1_w)}W · L2: {Math.round(smartMeter.phase_l2_w)}W · L3: {Math.round(smartMeter.phase_l3_w)}W · {smartMeter.note}
        </div>
      </div>
    {/if}

    <button class="btn sm primary" onclick={handleSavePlugins} disabled={busy || !pluginsLoaded}>
      Save Meter Config
    </button>
  </section>

  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Excess Solar EV Charging</h2>
        <div class="panel-sub">OpenEVSE, OCPP 1.6J &amp; V2C Trydan dynamic current control (6A–32A)</div>
      </div>
      <label style="display:flex; align-items:center; gap:6px; font-size:12px;">
        <input type="checkbox" bind:checked={pluginsDraft.ev_charger.enabled} />
        Enabled
      </label>
    </div>

    <div class="grid-2" style="gap:10px; margin-bottom:10px;">
      <div class="field">
        <label for="ev-kind">EVSE Protocol</label>
        <select id="ev-kind" class="select" bind:value={pluginsDraft.ev_charger.kind}>
          <option value="open_evse">OpenEVSE (Local HTTP)</option>
          <option value="ocpp16j">OCPP 1.6J Smart Charging</option>
          <option value="v2c_trydan">V2C Trydan (Local API)</option>
        </select>
      </div>
      <div class="field">
        <label for="ev-url">Endpoint / ChargePoint ID</label>
        <input id="ev-url" class="input mono" bind:value={pluginsDraft.ev_charger.endpoint} />
      </div>
      <div class="field">
        <label for="ev-soc">Min Battery SOC Reserve (%)</label>
        <input id="ev-soc" type="number" min="10" max="100" class="input mono" bind:value={pluginsDraft.ev_charger.min_battery_soc_pct} />
      </div>
      <div class="field">
        <label for="ev-maxa">Max EV Current (A)</label>
        <input id="ev-maxa" type="number" min="6" max="48" class="input mono" bind:value={pluginsDraft.ev_charger.max_charge_amps} />
      </div>
      <div class="field">
        <label for="ev-mina">Min EV Current (A)</label>
        <input id="ev-mina" type="number" min="6" max="48" class="input mono" bind:value={pluginsDraft.ev_charger.min_charge_amps} />
      </div>
      <div class="field">
        <label for="ev-volt">Line Voltage (V)</label>
        <input id="ev-volt" type="number" min="120" max="480" class="input mono" bind:value={pluginsDraft.ev_charger.line_voltage_v} />
      </div>
      <div class="field">
        <label for="ev-buffer">Export Buffer (W held back)</label>
        <input id="ev-buffer" type="number" min="0" step="50" class="input mono" bind:value={pluginsDraft.ev_charger.export_buffer_w} />
      </div>
      <div class="field" style="display:flex; align-items:flex-end; padding-bottom:10px;">
        <label style="display:flex; align-items:center; gap:6px; font-size:13px;">
          <input type="checkbox" bind:checked={pluginsDraft.ev_charger.excess_solar_mode} />
          Excess-solar mode
        </label>
      </div>
    </div>

    {#if evStatus}
      <div class="kpi-card" style="margin-bottom:10px;">
        <div class="kpi-label">
          Solar Surplus Controller · {evStatus.recommendation.should_charge ? `RECOMMEND ${evStatus.recommendation.target_amps}A` : 'STANDBY (0A)'}
        </div>
        <div class="kpi-value mono">
          {evStatus.recommendation.target_amps} A ({Math.round(evStatus.recommendation.estimated_power_w)} W)
        </div>
        <div class="kpi-meta">{evStatus.recommendation.reason}</div>
      </div>
    {/if}

    <div style="display:flex; gap:8px; flex-wrap:wrap; align-items:center;">
      <button class="btn sm primary" onclick={() => handleEvCommand('auto_solar')} disabled={busy}>
        Apply Solar Surplus
      </button>
      <input
        type="number"
        min="6"
        max="48"
        class="input mono"
        style="width:74px;"
        bind:value={manualEvAmps}
        aria-label="Manual EV Amps"
      />
      <button class="btn sm" onclick={() => handleEvCommand('charge')} disabled={busy}>
        Force {manualEvAmps}A
      </button>
      <button class="btn sm" onclick={() => handleEvCommand('pause')} disabled={busy}>
        Pause EV
      </button>
      <button class="btn sm" onclick={handleSavePlugins} disabled={busy || !pluginsLoaded}>
        Save EV Config
      </button>
    </div>
  </section>
</div>
