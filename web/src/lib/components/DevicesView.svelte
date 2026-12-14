<script lang="ts">
  import { onMount } from 'svelte';
  import CellChart from './CellChart.svelte';
  import { fetchProfileVerifications, fetchSerialPorts, runModbusScan, sendAgsCommand } from '../api';
  import type {
    ActiveConnectionInfo,
    ApplianceSystemStatus,
    AppConfig,
    DeviceConfig,
    DeviceProfileSummary,
    ModbusScanResult,
    OffGridDashboardResponse,
    ProfileVerificationRecord,
    SiteSnapshot
  } from '../types';

  /**
   * Devices view — the mockup's device-card grid, built from live data:
   * inverters, battery bank (packs), SmartShunt, generator, this Pi, and
   * remote access (Tailscale). The Modbus Scanner (old diagnostics tab) lives here
   * as a second section. "+ Add device" opens the Phase 2 identification
   * wizard (scan → identify → profile) at the inverter step; the wizard
   * confirms the device into config and the grid refreshes on return.
   *
   * Honest gaps (shown, not invented): no firmware version is exposed per
   * inverter, no 24 h error count — the card shows live fault/warning
   * codes instead; no shunt history endpoint — History goes to Energy.
   */
  export type DevicesNavTarget = 'energy' | 'controls' | 'settings';

  let {
    snap,
    config,
    profiles,
    offgrid,
    sysStatus,
    activeConn,
    onNavigate
  }: {
    snap: SiteSnapshot;
    config: AppConfig | null;
    profiles: DeviceProfileSummary[];
    offgrid: OffGridDashboardResponse | null;
    sysStatus: ApplianceSystemStatus | null;
    activeConn: ActiveConnectionInfo;
    onNavigate: (view: DevicesNavTarget, detail?: string) => void;
  } = $props();

  let section = $state<'devices' | 'scanner'>('devices');
  let expandedCells = $state<string | null>(null);
  let expandedProfile = $state<string | null>(null);
  let genMsg = $state<string | null>(null);
  let genBusy = $state(false);

  // Modbus scanner form state (moved here from the old diagnostics tab)
  let scanHost = $state('127.0.0.1');
  let scanPort = $state(15020);
  let scanUnit = $state(1);
  let scanSpace = $state<'holding' | 'input'>('holding');
  let scanStart = $state(16384);
  let scanCount = $state(48);
  let scanLoading = $state(false);
  let scanError = $state<string | null>(null);
  let scanResult = $state<ModbusScanResult | null>(null);
  let serialPorts = $state<
    Array<{ path: string; persistent_by_id: string | null; description: string }>
  >([]);

  onMount(async () => {
    serialPorts = await fetchSerialPorts().catch(() => []);
    // Phase 3 #19: live-scan verifications, for the per-device badge
    // below. A missing endpoint (older daemon) just means no badges.
    verifications = await fetchProfileVerifications().catch(() => []);
  });

  // Phase 3 #19: the live-scan verification for one device, if its map
  // is currently verified (profile + transport unchanged since the scan).
  let verifications = $state<ProfileVerificationRecord[]>([]);
  function verificationFor(deviceId: string): ProfileVerificationRecord | undefined {
    return verifications.find((v) => v.device_id === deviceId && v.current !== false);
  }

  function profileFor(profileId: string): DeviceProfileSummary | undefined {
    return profiles.find((p) => p.id === profileId);
  }

  function deviceConfigFor(deviceId: string): DeviceConfig | undefined {
    return config?.devices.find((d) => d.id === deviceId);
  }

  function fmtTransport(dev: DeviceConfig | undefined, fallback: string): string {
    if (!dev) return fallback;
    const t = dev.transport;
    if (t.type === 'modbus_tcp' || t.type === 'rtu_over_tcp') {
      return `${t.host}:${t.port} · unit ${t.unit_id}`;
    }
    return `${t.port} · ${t.baud_rate} baud · unit ${t.unit_id}`;
  }

  function applyScanPreset(preset: 'rx12k' | 'eg4' | 'bms') {
    if (preset === 'rx12k') {
      scanHost = '127.0.0.1';
      scanPort = 15020;
      scanSpace = 'holding';
      scanStart = 16384;
      scanCount = 56;
    } else if (preset === 'eg4') {
      scanHost = '127.0.0.1';
      scanPort = 15021;
      scanSpace = 'input';
      scanStart = 0;
      scanCount = 139;
    } else {
      scanHost = '127.0.0.1';
      scanPort = 15022;
      scanSpace = 'holding';
      scanStart = 0;
      scanCount = 32;
    }
  }

  async function handleModbusScan() {
    scanLoading = true;
    scanError = null;
    try {
      scanResult = await runModbusScan({
        host: scanHost,
        port: Number(scanPort),
        unit_id: Number(scanUnit),
        space: scanSpace,
        start: Number(scanStart),
        count: Number(scanCount)
      });
    } catch (e: any) {
      scanError = e?.message ?? String(e);
      scanResult = null;
    } finally {
      scanLoading = false;
    }
  }

  async function handleGenExercise() {
    if (!offgrid) return;
    if (!window.confirm('Run a bounded generator exercise start? This fires the AGS relay.')) return;
    genBusy = true;
    genMsg = null;
    try {
      const res = await sendAgsCommand('exercise');
      genMsg = res.message;
    } catch (e: any) {
      genMsg = `Exercise failed: ${e?.message}`;
    } finally {
      genBusy = false;
    }
  }

  const bank = $derived(snap.battery_bank);
  const shunt = $derived(offgrid?.parallel_stack.shunt ?? null);
  const totalFullAh = $derived(bank.packs.reduce((s, p) => s + p.full_ah, 0));
  const maxCycles = $derived(bank.packs.length ? Math.max(...bank.packs.map((p) => p.cycles)) : 0);
  const lastBackup = $derived(offgrid?.backups.backups[0] ?? null);
</script>

<div class="pagehead">
  <div>
    <h1>Devices</h1>
    <p>Everything the Pi talks to, and how — profiles define the register maps</p>
  </div>
  <div style="margin-left:auto; display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
    <div class="btn-group">
      <button class="btn sm" class:primary={section === 'devices'} onclick={() => (section = 'devices')}>Devices</button>
      <button class="btn sm" class:primary={section === 'scanner'} onclick={() => (section = 'scanner')}>Modbus Scanner</button>
    </div>
    <a class="btn primary" href="/?wizard=1&step=inverter" title="Scan for a device and add it with the identification wizard">
      + Add device
    </a>
  </div>
</div>
<p class="panel-sub" style="margin:-6px 0 14px;">
  + Add device opens the identification wizard (scan → identify → profile).
  If the scan finds nothing, the wizard offers the manual add form instead.
</p>

{#if section === 'devices'}
  <div class="dev-grid">
    {#each snap.inverters as inv}
      {@const prof = profileFor(inv.profile_id)}
      {@const verification = verificationFor(inv.id)}
      <article class="panel dev">
        <div class="dev-top">
          <div class="dev-ic" aria-hidden="true">
            <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
          </div>
          <div style="flex:1; min-width:0;">
            <h3>{inv.name}</h3>
            <div class="dev-model">Hybrid inverter · profile: {inv.profile_id}</div>
          </div>
          <span class="chip {inv.online ? 'ok' : 'bad'}">{inv.online ? 'Online' : 'Offline'}</span>
        </div>
        <div class="specs">
          <div><div class="l">Link</div><div class="v mono">{inv.transport_mode}</div></div>
          <div><div class="l">Poll</div><div class="v mono">{inv.poll_latency_ms} ms</div></div>
          <div><div class="l">Mode</div><div class="v mono">{inv.device_mode}</div></div>
          <div><div class="l">AC out</div><div class="v mono">{(inv.load_power_w / 1000).toFixed(2)} kW</div></div>
          <div><div class="l">PV input</div><div class="v mono">{(inv.pv_total_power_w / 1000).toFixed(2)} kW</div></div>
          <div><div class="l">Faults now</div><div class="v mono">{inv.fault_codes.length} · {inv.warning_codes.length} warn</div></div>
          <div><div class="l">Grid</div><div class="v mono">{inv.grid_present === null ? '—' : inv.grid_present ? 'Present' : 'Not present'} · {(inv.grid_power_w / 1000).toFixed(2)} kW</div></div>
          <div><div class="l">Grid L1 / L2</div><div class="v mono">{inv.grid_power_l1_w.toFixed(0)} / {inv.grid_power_l2_w.toFixed(0)} W · {inv.grid_voltage_l1_v.toFixed(1)} V · {inv.grid_frequency_hz.toFixed(2)} Hz</div></div>
          <div><div class="l">Load L1 / L2</div><div class="v mono">{inv.load_power_l1_w.toFixed(0)} / {inv.load_power_l2_w.toFixed(0)} W · {inv.load_voltage_l1_v.toFixed(1)} V · {inv.load_frequency_hz.toFixed(2)} Hz</div></div>
          <div><div class="l">Generator</div><div class="v mono">{(inv.gen_power_w / 1000).toFixed(2)} kW</div></div>
          {#each inv.mppts as mppt}
            <div><div class="l">PV{mppt.index}</div><div class="v mono">{mppt.voltage_v.toFixed(1)} V · {mppt.current_a.toFixed(1)} A · {(mppt.power_w / 1000).toFixed(2)} kW</div></div>
          {/each}
          <div><div class="l">Temps inv / env / batt</div><div class="v mono">{inv.inverter_temp_c.toFixed(1)} / {inv.environment_temp_c?.toFixed(1) ?? '—'} / {inv.battery_temp_c.toFixed(1)} °C</div></div>
          <div><div class="l">BMS limits chg / dis</div><div class="v mono">{inv.battery_charge_limit_a?.toFixed(0) ?? '—'} / {inv.battery_discharge_limit_a?.toFixed(0) ?? '—'} A</div></div>
          <div><div class="l">Today PV / load</div><div class="v mono">{inv.daily_pv_kwh?.toFixed(1) ?? '—'} / {inv.daily_load_kwh?.toFixed(1) ?? '—'} kWh</div></div>
          <div><div class="l">Today batt in / out</div><div class="v mono">{inv.daily_battery_charge_kwh?.toFixed(1) ?? '—'} / {inv.daily_battery_discharge_kwh?.toFixed(1) ?? '—'} kWh</div></div>
          <div><div class="l">Today grid in / out</div><div class="v mono">{inv.daily_grid_import_kwh?.toFixed(1) ?? '—'} / {inv.daily_grid_export_kwh?.toFixed(1) ?? '—'} kWh</div></div>
          <div><div class="l">Fault</div><div class="v mono">{inv.fault_codes.length ? inv.fault_codes.join(', ') : inv.fault_code === null ? '—' : 'None'}</div></div>
        </div>
        {#if inv.last_error}
          <p class="c-danger mono" style="font-size:12px; margin:12px 0 0;">{inv.last_error}</p>
        {/if}
        {#if verification}
          <div class="note">
            <b>✓ Register map verified by live scan</b> (confidence {Math.round(
              verification.confidence * 100
            )}% · {new Date(verification.verified_at).toLocaleDateString()}) — setting writes for
            this device are unblocked once you opt into control.
          </div>
        {:else if prof && !prof.register_map_verified}
          <div class="note">
            <b>Read-only for now:</b> this profile's register map hasn't been validated against the OEM
            reference, so setting writes stay disabled until the wizard's live scan verifies this device's map.
          </div>
        {/if}
        {#if expandedProfile === inv.id && prof}
          <div class="profile-detail">
            <p class="panel-sub" style="margin:0 0 6px;">{prof.description}</p>
            <p class="panel-sub mono" style="margin:0;">
              {prof.metrics.length} metrics · {prof.settings.length} settings · Source: {prof.source_reference}
            </p>
            {#if prof.wiring_notes}<p class="panel-sub" style="margin:6px 0 0;">{prof.wiring_notes}</p>{/if}
          </div>
        {/if}
        <div class="dev-foot">
          <span>{fmtTransport(deviceConfigFor(inv.id), inv.transport_mode)}</span>
          <span style="margin-left:auto"></span>
          <button class="btn sm" onclick={() => (expandedProfile = expandedProfile === inv.id ? null : inv.id)}>
            {expandedProfile === inv.id ? 'Hide profile' : 'Open profile'}
          </button>
        </div>
      </article>
    {/each}

    <!-- Battery bank -->
    <article class="panel dev">
      <div class="dev-top">
        <div class="dev-ic" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="8" width="16" height="9" rx="2" /><path d="M22 11v3M6 11.5v2M9.5 11.5v2" /></svg>
        </div>
        <div style="flex:1; min-width:0;">
          <h3>Battery bank — {bank.packs.length} packs</h3>
          <div class="dev-model">RUiXU RX-LFP48100 LiFePO₄ · {bank.source}</div>
        </div>
        <span class="chip ok">Online</span>
      </div>
      <div class="specs">
        <div><div class="l">Link</div><div class="v mono">{config?.offgrid.can_bms.interface ?? 'CAN'}</div></div>
        <div><div class="l">SoC</div><div class="v mono">{bank.soc_pct.toFixed(0)}%</div></div>
        <div><div class="l">Capacity</div><div class="v mono">{totalFullAh.toFixed(0)} Ah · {bank.full_capacity_kwh.toFixed(1)} kWh</div></div>
        <div><div class="l">Charge limit</div><div class="v mono">{config?.offgrid.can_bms.max_charge_current_a ?? '—'} A</div></div>
        <div><div class="l">Discharge limit</div><div class="v mono">{config?.offgrid.can_bms.max_discharge_current_a ?? '—'} A</div></div>
        <div><div class="l">Cell spread</div><div class="v mono">{bank.cell_delta_mv !== null ? `${bank.cell_delta_mv} mV` : '—'}</div></div>
      </div>
      {#if expandedCells}
        {#each bank.packs as pack}
          <div style="margin-top:14px;">
            <div class="panel-sub mono" style="margin-bottom:6px;">
              {pack.name} · {pack.voltage_v.toFixed(2)}V · {pack.remaining_ah.toFixed(1)}/{pack.full_ah.toFixed(0)} Ah · {pack.cycles} cycles
            </div>
            <CellChart {pack} />
          </div>
        {/each}
        <p class="panel-sub mono" style="margin-top:8px;">Max pack cycles: {maxCycles} · SoH {bank.soh_pct.toFixed(1)}%</p>
      {/if}
      <div class="dev-foot">
        <span>{config?.offgrid.can_bms.interface ?? 'CAN bus'} · DCL / CCL enforced by inverter</span>
        <span style="margin-left:auto"></span>
        <button class="btn sm" onclick={() => (expandedCells = expandedCells ? null : 'all')}>
          {expandedCells ? 'Hide cells' : 'Cell view'}
        </button>
      </div>
    </article>

    <!-- SmartShunt -->
    <article class="panel dev">
      <div class="dev-top">
        <div class="dev-ic" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 3" /></svg>
        </div>
        <div style="flex:1; min-width:0;">
          <h3>Victron SmartShunt 500 A</h3>
          <div class="dev-model">Battery monitor · cross-checks BMS SoC</div>
        </div>
        <span class="chip {shunt?.online ? 'ok' : 'off'}">{shunt?.online ? 'Online' : 'Offline'}</span>
      </div>
      <div class="specs">
        <div><div class="l">Link</div><div class="v mono">VE.Direct USB</div></div>
        <div><div class="l">Current</div><div class="v mono">{shunt ? `${shunt.current_a.toFixed(1)} A` : '—'}</div></div>
        <div><div class="l">Shunt SoC</div><div class="v mono">{shunt ? `${shunt.soc_pct.toFixed(0)}%` : '—'}</div></div>
      </div>
      {#if !shunt?.online}
        <div class="note">
          Shunt not reporting — check the VE.Direct port in Settings → Battery &amp; CAN-BMS.
        </div>
      {/if}
      <div class="dev-foot">
        <span>{shunt?.port ?? config?.offgrid.shunt.vedirect_port ?? 'VE.Direct port not configured'}</span>
        <span style="margin-left:auto"></span>
        <button class="btn sm" onclick={() => onNavigate('energy')}>History</button>
      </div>
    </article>

    <!-- Generator -->
    <article class="panel dev">
      <div class="dev-top">
        <div class="dev-ic" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 22h18M5 22V10l7-6 7 6v12" /><path d="M12 8v4l2.5 2.5" /></svg>
        </div>
        <div style="flex:1; min-width:0;">
          <h3>Generator — {config?.offgrid.ags.rated_kw ?? '—'} kW</h3>
          <div class="dev-model">AGS · {config?.offgrid.ags.relay_mode ?? 'dry-contact'} start</div>
        </div>
        {#if offgrid?.homestead.fuel_tank_pct !== undefined && offgrid.homestead.fuel_tank_pct < 25}
          <span class="chip warn">Fuel {offgrid.homestead.fuel_tank_pct.toFixed(0)}%</span>
        {:else}
          <span class="chip {offgrid?.ags.state === 'running' ? 'ok' : 'off'}">{offgrid?.ags.state ?? 'Unknown'}</span>
        {/if}
      </div>
      <div class="specs">
        <div><div class="l">State</div><div class="v mono">{offgrid?.ags.state ?? '—'}</div></div>
        <div><div class="l">Hours</div><div class="v mono">{offgrid ? `${offgrid.ags.stats.total_runtime_hours.toFixed(0)} h` : '—'}</div></div>
        <div><div class="l">Max run</div><div class="v mono">{config ? `${(config.offgrid.ags.max_run_minutes / 60).toFixed(0)} h cap` : '—'}</div></div>
      </div>
      {#if genMsg}<p class="panel-sub" style="margin:12px 0 0;">{genMsg}</p>{/if}
      <div class="dev-foot">
        <span>
          {config?.offgrid.ags.relay_target ?? 'GPIO relay'} · interlocks: fuel ≥ {config?.offgrid.ags.min_fuel_cutoff_pct ?? '—'}%, max-run
        </span>
        <span style="margin-left:auto"></span>
        <button class="btn sm" disabled={!offgrid || genBusy} onclick={handleGenExercise}>
          {genBusy ? 'Starting…' : 'Test start'}
        </button>
      </div>
    </article>

    <!-- This Pi -->
    <article class="panel dev">
      <div class="dev-top">
        <div class="dev-ic" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2" /><path d="M9 9h6v6H9z" /></svg>
        </div>
        <div style="flex:1; min-width:0;">
          <h3>Raspberry Pi — this device</h3>
          <div class="dev-model">OpenSolarPi Edge · {snap.system.hostname}</div>
        </div>
        <span class="chip ok">Healthy</span>
      </div>
      <div class="specs">
        <div><div class="l">CPU temp</div><div class="v mono">{snap.system.cpu_temp_c !== null ? `${snap.system.cpu_temp_c.toFixed(0)} °C` : '—'}</div></div>
        <div><div class="l">Watchdog</div><div class="v mono">{offgrid?.hardware_guard.watchdog_enabled ? 'Armed' : 'Off'}</div></div>
        <div><div class="l">Storage</div><div class="v mono">{snap.system.disk_used_pct.toFixed(0)}% used</div></div>
        <div><div class="l">RAM</div><div class="v mono">{snap.system.ram_used_mb.toFixed(0)} / {snap.system.ram_total_mb.toFixed(0)} MB</div></div>
        <div><div class="l">Last backup</div><div class="v mono">{lastBackup ? new Date(lastBackup.created_at).toLocaleDateString() : '—'}</div></div>
        <div><div class="l">OTA</div><div class="v mono">v{snap.system.version}</div></div>
      </div>
      <div class="dev-foot">
        <span>
          Remote access: {snap.system.remote_mode}{snap.system.remote_connected ? ' · connected' : ' · not connected'}
        </span>
        <span style="margin-left:auto"></span>
        <button class="btn sm" onclick={() => onNavigate('settings', 'ecosystem')}>System</button>
      </div>
    </article>

    <!-- Remote access (Tailscale) -->
    <article class="panel dev">
      <div class="dev-top">
        <div class="dev-ic" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19a4.5 4.5 0 0 0 0-9 6 6 0 0 0-11.5 1.5A4 4 0 0 0 7 19h10.5z" /></svg>
        </div>
        <div style="flex:1; min-width:0;">
          <h3>Remote access</h3>
          <div class="dev-model">Tailscale tailnet for viewing away from home</div>
        </div>
        <span class="chip {activeConn.transport === 'tailscale' || snap.system.remote_connected ? 'ok' : 'off'}">
          {activeConn.transport === 'tailscale' ? 'Connected' : 'Local only'}
        </span>
      </div>
      <div class="specs">
        <div><div class="l">Session</div><div class="v mono">{activeConn.transport === 'tailscale' ? 'Tailscale' : 'Direct LAN'}</div></div>
        <div><div class="l">Your role</div><div class="v mono">{activeConn.role}</div></div>
        <div><div class="l">Site</div><div class="v mono">{activeConn.siteName}</div></div>
      </div>
      <div class="dev-foot">
        <span>{activeConn.transport === 'tailscale' ? 'On your private tailnet — direct WireGuard, no relay hop' : 'Local network only — no remote access in use'}</span>
        <span style="margin-left:auto"></span>
        <button class="btn sm" onclick={() => onNavigate('settings', 'remote')}>Manage access</button>
      </div>
    </article>
  </div>
{:else}
  <!-- Modbus Scanner (old diagnostics tab, now a Devices section) -->
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Live Modbus Register Scanner &amp; Hex Dumper</h2>
        <div class="panel-sub">Safely verify register addresses on your RUiXU RX-12K, EG4 12000XP, or BMS before enabling Phase 2 writes</div>
      </div>
      <div class="btn-group">
        <button class="btn sm" onclick={() => applyScanPreset('rx12k')}>RUiXU RX-12K</button>
        <button class="btn sm" onclick={() => applyScanPreset('eg4')}>EG4 12000XP</button>
        <button class="btn sm" onclick={() => applyScanPreset('bms')}>Lithi2-16 BMS</button>
      </div>
    </div>

    <div class="field-grid" style="margin-bottom:14px;">
      <div class="field">
        <label for="scan-host">Host / Waveshare IP</label>
        <input id="scan-host" class="input mono" bind:value={scanHost} />
      </div>
      <div class="field">
        <label for="scan-port">TCP Port</label>
        <input id="scan-port" class="input mono" type="number" bind:value={scanPort} />
      </div>
      <div class="field">
        <label for="scan-unit">Unit ID</label>
        <input id="scan-unit" class="input mono" type="number" bind:value={scanUnit} />
      </div>
      <div class="field">
        <label for="scan-space">Register Space</label>
        <select id="scan-space" class="select" bind:value={scanSpace}>
          <option value="holding">Holding (FC 0x03)</option>
          <option value="input">Input (FC 0x04)</option>
        </select>
      </div>
      <div class="field">
        <label for="scan-start">Start Address (Dec)</label>
        <input id="scan-start" class="input mono" type="number" bind:value={scanStart} />
      </div>
      <div class="field">
        <label for="scan-count">Count (1–125)</label>
        <input id="scan-count" class="input mono" type="number" bind:value={scanCount} />
      </div>
    </div>

    <button class="btn primary" onclick={handleModbusScan} disabled={scanLoading}>
      {scanLoading ? 'Scanning...' : 'Run Modbus Scan'}
    </button>

    {#if scanError}
      <p class="c-danger mono" style="margin-top:12px;">{scanError}</p>
    {/if}

    {#if scanResult}
      <div style="margin-top:16px; display:grid; gap:12px;">
        <div class="kpi-meta mono">
          Read {scanResult.count} {scanResult.space} registers from {scanResult.start} (0x{scanResult.start.toString(16).toUpperCase()}) in {scanResult.latency_ms} ms
        </div>
        <pre class="codebox">{scanResult.raw_hex}</pre>
        <div class="table-wrap" style="max-height:320px; overflow-y:auto;">
          <table>
            <thead>
              <tr>
                <th>Addr (Dec)</th>
                <th>Addr (Hex)</th>
                <th>U16</th>
                <th>I16</th>
              </tr>
            </thead>
            <tbody class="mono">
              {#each Object.entries(scanResult.registers) as [addr, val]}
                {@const signed = val > 32767 ? val - 65536 : val}
                <tr>
                  <td>{addr}</td>
                  <td>0x{Number(addr).toString(16).toUpperCase().padStart(4, '0')}</td>
                  <td>{val}</td>
                  <td>{signed}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}
  </section>

  <section class="panel">
    <h3 class="panel-title" style="margin-bottom:8px;">Detected Raspberry Pi USB-RS485 / Serial Interfaces</h3>
    {#if serialPorts.length === 0}
      <p class="panel-sub">No physical USB-RS485 adapters detected on this host (using Modbus TCP / simulator transport).</p>
    {:else}
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Device Path</th>
              <th>Persistent /dev/serial/by-id</th>
              <th>Description</th>
            </tr>
          </thead>
          <tbody class="mono">
            {#each serialPorts as sp}
              <tr>
                <td>{sp.path}</td>
                <td>{sp.persistent_by_id ?? '—'}</td>
                <td>{sp.description}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
{/if}

<style>
  .dev-grid {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: 14px;
  }
  .dev {
    padding: 16px 18px;
  }
  .dev-top {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .dev-ic {
    width: 44px;
    height: 44px;
    border-radius: 12px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    display: grid;
    place-items: center;
    flex: 0 0 44px;
    color: var(--text-muted);
  }
  .dev h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }
  .dev-model {
    font-size: 12px;
    color: var(--text-muted);
  }
  .specs {
    display: grid;
    grid-template-columns: 1fr 1fr 1fr;
    gap: 10px;
    margin-top: 14px;
  }
  .specs .l {
    font-size: 11px;
    color: var(--text-muted);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.03em;
  }
  .specs .v {
    font-size: 14px;
    font-weight: 600;
    margin-top: 1px;
  }
  .note {
    margin-top: 12px;
    font-size: 12.5px;
    background: var(--solar-soft);
    color: var(--text-muted);
    border-radius: 9px;
    padding: 9px 11px;
  }
  .note b {
    color: var(--solar);
  }
  .profile-detail {
    margin-top: 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
  }
  .dev-foot {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 13px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-muted);
    flex-wrap: wrap;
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
  .chip.warn {
    background: var(--solar-soft);
    color: var(--solar);
  }
  .chip.off {
    background: var(--surface-elevated);
    color: var(--text-muted);
  }
  .chip.bad {
    background: var(--danger-soft);
    color: var(--danger);
  }
  @media (max-width: 1080px) {
    .dev-grid {
      grid-template-columns: 1fr;
    }
  }
  @media (max-width: 480px) {
    /* Three stat columns crowd the values at 360px. Two columns give
       each value room (the "0 · 0 warn" value is the full text). */
    .specs {
      grid-template-columns: 1fr 1fr;
    }
    .specs .v {
      overflow-wrap: anywhere;
    }
  }
</style>
