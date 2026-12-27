<script lang="ts">
  import { onMount } from 'svelte';
  import {
    dispatchLocalAlert,
    fetchOffGridStatus,
    restoreEncryptedBackupFile,
    runEncryptedBackup,
    saveCustomProfileYaml,
    saveOffGridConfig,
    sendAgsCommand,
    sendLoadOverride,
    silenceCabinBeacon,
    validateProfileYaml,
    verifyEncryptedBackupFile
  } from '../api';
  import type {
    OffGridConfig,
    OffGridDashboardResponse
  } from '../types';
  import HomesteadRows from './offgrid/HomesteadRows.svelte';

  let data = $state<OffGridDashboardResponse | null>(null);
  let draft = $state<OffGridConfig | null>(null);
  let banner = $state<string | null>(null);
  let busy = $state(false);
  let fuelLogAmount = $state(5.0);
  let backupPassphrase = $state('');

  // Phase 6 Local Alerts & Profile Studio state
  let localAlertChannel = $state<'meshtastic_lora' | 'usb_gsm_sms' | 'cabin_beacon'>('meshtastic_lora');
  let localAlertMsg = $state('Off-Grid Test: Battery SOC 82%, Generator Standby');
  let studioYaml = $state(`id: custom_offgrid_mppt
vendor: Community
model: Custom Off-Grid MPPT
kind: inverter
phase_config: single_phase230
transport_defaults:
  baud_rate: 9600
  unit_id: 1
read_blocks:
  - name: core_pv
    space: input
    start: 0
    count: 10
metrics:
  - field: pv_power_1
    space: input
    address: 2
    scale: 1.0
  - field: battery_voltage
    space: input
    address: 4
    scale: 0.1
`);
  let studioResult = $state<string | null>(null);

  async function handleRestoreBackup(filename: string, dryRun: boolean) {
    // Blank passphrase = a backup downloaded from this Pi (device key).
    // A backup created with an explicit passphrase still needs that passphrase.
    busy = true;
    try {
      const res = await restoreEncryptedBackupFile(filename, backupPassphrase.trim(), dryRun);
      flash(res.message);
    } catch (e: any) {
      flash(`Restore failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleSendLocalAlert() {
    busy = true;
    try {
      const res = await dispatchLocalAlert({
        channel: localAlertChannel,
        severity: 'warning',
        message: localAlertMsg
      });
      flash(res.entry.detail);
      await refresh();
    } catch (e: any) {
      flash(`Local alert error: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleSilenceBeacon() {
    busy = true;
    try {
      const res = await silenceCabinBeacon();
      flash(res.message);
      await refresh();
    } catch (e: any) {
      flash(`Silence error: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleValidateProfile() {
    busy = true;
    try {
      const res = await validateProfileYaml(studioYaml);
      studioResult = res.message;
    } catch (e: any) {
      studioResult = `Validation failed: ${e?.message}`;
    } finally {
      busy = false;
    }
  }

  async function handleSaveCustomProfile() {
    busy = true;
    try {
      const res = await saveCustomProfileYaml(studioYaml);
      studioResult = res.message;
      flash(res.message);
    } catch (e: any) {
      studioResult = `Save failed: ${e?.message}`;
    } finally {
      busy = false;
    }
  }

  function flash(msg: string) {
    banner = msg;
    setTimeout(() => {
      if (banner === msg) banner = null;
    }, 5500);
  }

  async function refresh() {
    try {
      const res = await fetchOffGridStatus();
      data = res;
      if (!draft) {
        draft = JSON.parse(JSON.stringify(res.config));
      }
    } catch (e: any) {
      flash(`Failed loading off-grid status: ${e?.message ?? String(e)}`);
    }
  }

  async function handleSaveConfig() {
    if (!draft) return;
    busy = true;
    try {
      await saveOffGridConfig(draft);
      flash('Off-grid configuration saved to SQLite WAL.');
      draft = null;
      await refresh();
    } catch (e: any) {
      flash(`Save failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleAgs(
    cmd: 'start' | 'stop' | 'exercise' | 'auto' | 'log_oil_change' | 'log_fuel'
  ) {
    busy = true;
    try {
      const res = await sendAgsCommand(cmd, cmd === 'log_fuel' ? Number(fuelLogAmount) : undefined);
      flash(res.message);
      await refresh();
    } catch (e: any) {
      flash(`AGS error: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleLoadOverride(
    kind: 'shed' | 'dump',
    id: string,
    mode: 'shed' | 'restore' | 'force_on' | 'force_off' | 'auto'
  ) {
    busy = true;
    try {
      const res = await sendLoadOverride({ kind, id, mode });
      flash(res.message);
      await refresh();
    } catch (e: any) {
      flash(`Load override error: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleRunBackup() {
    if (backupPassphrase.trim().length < 4) {
      flash('Enter a backup encryption passphrase (at least 4 characters).');
      return;
    }
    busy = true;
    try {
      const res = await runEncryptedBackup(backupPassphrase.trim());
      flash(res.message);
      await refresh();
    } catch (e: any) {
      flash(`Backup failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  async function handleVerifyBackup(filename: string) {
    // Blank passphrase = a backup downloaded from this Pi (device key).
    busy = true;
    try {
      const res = await verifyEncryptedBackupFile(filename, backupPassphrase.trim());
      flash(res.message);
    } catch (e: any) {
      flash(`Verification failed: ${e?.message}`);
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    refresh();
  });
</script>

{#if banner}
  <div class="panel" style="margin-bottom:14px; border-color:var(--solar); padding:10px 14px;">
    <span class="mono" style="font-size:12.5px;">{banner}</span>
  </div>
{/if}

{#if data && draft}
  <!-- Top Off-Grid Days-of-Autonomy KPI Strip -->
  <section class="grid-4" style="margin-bottom:16px;">
    <div class="kpi-card">
      <div class="kpi-label">Days of Autonomy (With Forecast)</div>
      <div class="kpi-value mono c-battery">{data.autonomy.days_of_autonomy_with_forecast.toFixed(1)} d</div>
      <div class="kpi-meta mono">
        No-solar reserve: {data.autonomy.hours_until_reserve_no_solar.toFixed(1)}h @ {data.autonomy.avg_load_kw.toFixed(2)} kW
      </div>
    </div>
    <div class="kpi-card">
      <div class="kpi-label">Usable Stored Energy</div>
      <div class="kpi-value mono">{data.autonomy.usable_kwh_remaining.toFixed(1)} kWh</div>
      <div class="kpi-meta mono">
        SOC {data.autonomy.current_soc_pct.toFixed(1)}% · Reserve {data.autonomy.reserve_soc_pct.toFixed(0)}% · 48h Min {data.autonomy.min_projected_soc_48h.toFixed(0)}%
      </div>
    </div>
    <div class="kpi-card">
      <div class="kpi-label">Generator AGS State</div>
      <div class="kpi-value mono" style="color:{data.ags.relay_energized ? 'var(--solar)' : 'var(--text)'};">
        {data.ags.state.toUpperCase()}
      </div>
      <div class="kpi-meta mono">
        {data.ags.stats.total_runtime_hours.toFixed(1)}h total · Oil in {data.ags.hours_until_oil_change.toFixed(0)}h
      </div>
    </div>
    <div class="kpi-card">
      <div class="kpi-label">Off-Grid Hardware Health</div>
      <div
        class="kpi-value mono"
        style="color:{data.diagnostics.overall_health === 'healthy' ? 'var(--battery)' : data.diagnostics.overall_health === 'warning' ? 'var(--solar)' : 'var(--danger)'};"
      >
        {data.diagnostics.overall_health.toUpperCase()}
      </div>
      <div class="kpi-meta mono">
        Cell Δ 24h max {data.diagnostics.cell_delta_max_24h_mv.toFixed(0)}mV · Sag {data.diagnostics.estimated_sag_mv_per_100a.toFixed(0)}mV/100A
      </div>
    </div>
  </section>

  {#if data.autonomy.next_generator_run_hint}
    <div class="panel" style="margin-bottom:16px; border-color:var(--solar); padding:10px 14px;">
      <strong class="mono" style="font-size:12.5px;">Autonomy Deficit Alert:</strong>
      <span class="mono" style="font-size:12.5px;"> {data.autonomy.next_generator_run_hint}</span>
    </div>
  {/if}

  <!-- Row 1: Smart Generator AGS + Virtual CAN-Bus BMS & Cold-Weather Guard -->
  <div class="grid-2" style="margin-bottom:16px;">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Smart Generator Auto-Start (AGS)</h2>
          <div class="panel-sub">Quiet hours + emergency override, bulk-only fuel saver, exercise runs &amp; oil ledger</div>
        </div>
        <label style="display:flex; align-items:center; gap:6px; font-size:12px;">
          <input type="checkbox" bind:checked={draft.ags.enabled} />
          AGS Enabled
        </label>
      </div>

      <div class="kpi-card" style="margin-bottom:12px;">
        <div class="kpi-label">
          Relay: {data.ags.relay_energized ? 'ENERGIZED (RUNNING)' : 'OPEN (STANDBY)'} · Quiet Hours: {data.ags.quiet_hours_active ? 'ACTIVE' : 'OFF'}
        </div>
        <div class="kpi-meta mono" style="margin-top:4px;">{data.ags.active_reason}</div>
        <div class="kpi-meta mono" style="margin-top:4px;">
          Fuel: {data.ags.stats.total_fuel_consumed.toFixed(1)} {draft.ags.fuel_unit} · Generated: {data.ags.stats.total_kwh_generated.toFixed(1)} kWh · Est ${data.ags.cost_per_kwh_usd.toFixed(2)}/kWh
        </div>
      </div>

      <div style="display:flex; gap:6px; flex-wrap:wrap; margin-bottom:12px;">
        <button class="btn sm primary" onclick={() => handleAgs('start')} disabled={busy}>Manual Start</button>
        <button class="btn sm" onclick={() => handleAgs('exercise')} disabled={busy}>Run Exercise</button>
        <button class="btn sm" onclick={() => handleAgs('stop')} disabled={busy}>Stop</button>
        <button class="btn sm" onclick={() => handleAgs('auto')} disabled={busy}>Auto AGS</button>
        <button class="btn sm" onclick={() => handleAgs('log_oil_change')} disabled={busy}>Log Oil Change</button>
      </div>

      <div class="grid-3" style="gap:8px; margin-bottom:10px;">
        <div class="field">
          <label for="ags-start">Start SOC (%)</label>
          <input id="ags-start" type="number" class="input mono" bind:value={draft.ags.start_soc_pct} />
        </div>
        <div class="field">
          <label for="ags-stop">Bulk-Only Stop (%)</label>
          <input id="ags-stop" type="number" class="input mono" bind:value={draft.ags.stop_soc_pct} />
        </div>
        <div class="field">
          <label for="ags-emerg">Emergency SOC (%)</label>
          <input id="ags-emerg" type="number" class="input mono" bind:value={draft.ags.emergency_soc_pct} />
        </div>
        <div class="field">
          <label for="ags-qs">Quiet Start (Hr)</label>
          <input id="ags-qs" type="number" min="0" max="23" class="input mono" bind:value={draft.ags.quiet_hours_start} />
        </div>
        <div class="field">
          <label for="ags-qe">Quiet End (Hr)</label>
          <input id="ags-qe" type="number" min="0" max="23" class="input mono" bind:value={draft.ags.quiet_hours_end} />
        </div>
        <div class="field">
          <label for="ags-mode">Relay Mode</label>
          <select id="ags-mode" class="select" bind:value={draft.ags.relay_mode}>
            <option value="dry_run">Dry Run</option>
            <option value="inverter_dry_contact">Inverter Dry Contact</option>
            <option value="shelly_relay">Shelly Dry Relay</option>
            <option value="gpio_pin">Raspberry Pi GPIO</option>
          </select>
        </div>
      </div>

      <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
        <button class="btn sm primary" onclick={handleSaveConfig} disabled={busy}>Save AGS Config</button>
        <input type="number" step="0.5" class="input mono" style="width:76px;" bind:value={fuelLogAmount} aria-label="Fuel amount" />
        <button class="btn sm" onclick={() => handleAgs('log_fuel')} disabled={busy}>
          + Log {fuelLogAmount} {draft.ags.fuel_unit} Fuel
        </button>
      </div>
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Virtual Closed-Loop CAN-Bus BMS &amp; Cold Guard</h2>
          <div class="panel-sub">Aggregates RS485 packs -> Pylontech/Luxpower CAN ({data.can_bms.interface}) with cell CCL taper &amp; pad heater</div>
        </div>
        <span class="status-chip mono">
          Heater Pad: {data.can_bms.heater_pad_active ? 'ON' : 'OFF'}
        </span>
      </div>

      <div class="grid-3" style="gap:8px; margin-bottom:10px;">
        <div class="kpi-card">
          <div class="kpi-label">Charge Voltage (CVL)</div>
          <div class="kpi-value mono" style="font-size:18px;">{data.can_bms.charge_voltage_limit_v.toFixed(1)} V</div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">Charge Limit (CCL)</div>
          <div class="kpi-value mono c-battery" style="font-size:18px;">{data.can_bms.charge_current_limit_a.toFixed(0)} A</div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">Discharge Limit (DCL)</div>
          <div class="kpi-value mono" style="font-size:18px;">{data.can_bms.discharge_current_limit_a.toFixed(0)} A</div>
        </div>
      </div>

      <div class="kpi-meta mono" style="margin-bottom:10px;">
        {data.can_bms.derate_reason} · Min/Max Temp: {data.can_bms.min_temp_c.toFixed(1)}°C / {data.can_bms.max_temp_c.toFixed(1)}°C · Max Cell: {data.can_bms.max_cell_mv} mV
      </div>

      <div class="table-wrap" style="margin-bottom:10px;">
        <table>
          <thead>
            <tr>
              <th>CAN ID</th>
              <th>Frame</th>
              <th>8-Byte Payload (Hex)</th>
            </tr>
          </thead>
          <tbody class="mono" style="font-size:12px;">
            {#each data.can_bms.frames as f}
              <tr>
                <td>{f.can_id_hex}</td>
                <td>{f.label}</td>
                <td>{f.payload_hex}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <div class="grid-3" style="gap:8px; margin-bottom:10px;">
        <div class="field">
          <label for="can-taper">Cell Taper Start (mV)</label>
          <input id="can-taper" type="number" class="input mono" bind:value={draft.can_bms.cell_taper_start_mv} />
        </div>
        <div class="field">
          <label for="can-cold">Cold Cutoff (°C)</label>
          <input id="can-cold" type="number" step="0.5" class="input mono" bind:value={draft.can_bms.cold_charge_cutoff_c} />
        </div>
        <div class="field">
          <label for="can-hoff">Heater Off (°C)</label>
          <input id="can-hoff" type="number" step="0.5" class="input mono" bind:value={draft.can_bms.heater_off_c} />
        </div>
      </div>
      <button class="btn sm primary" onclick={handleSaveConfig} disabled={busy}>Save CAN-BMS Guard</button>
    </section>
  </div>

  <!-- Row 2: Tiered SOC Load Shedding + Opportunity Dump Loads -->
  <section class="panel" style="margin-bottom:16px;">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Autonomous Load Shedding, Split-Phase Balance &amp; Opportunity Dump Loads</h2>
        <div class="panel-sub">{data.loads.split_phase.note} · L1 {data.loads.split_phase.load_l1_w}W / L2 {data.loads.split_phase.load_l2_w}W</div>
      </div>
      <button class="btn sm" onclick={refresh} disabled={busy}>Refresh</button>
    </div>

    <div class="grid-2" style="gap:14px;">
      <div>
        <div class="kpi-label" style="margin-bottom:8px;">SOC Priority Load Shedding Tiers (Shed: {data.loads.shed_watts_total}W)</div>
        <div style="display:grid; gap:8px;">
          {#each data.loads.tiers as tier}
            <div class="kpi-card" style="padding:10px 12px;">
              <div style="display:flex; justify-content:space-between; align-items:center; gap:8px; flex-wrap:wrap;">
                <div>
                  <strong>P{tier.priority} · {tier.name}</strong>
                  <div class="kpi-meta mono">{tier.reason} · ~{tier.estimated_watts}W</div>
                </div>
                <div style="display:flex; gap:6px; align-items:center;">
                  <span class="status-chip mono" style="border-color:{tier.shed ? 'var(--danger)' : 'var(--battery)'};">
                    {tier.shed ? 'SHED' : 'POWERED'}
                  </span>
                  <button class="btn sm" onclick={() => handleLoadOverride('shed', tier.id, tier.shed ? 'restore' : 'shed')} disabled={busy}>
                    {tier.shed ? 'Restore' : 'Shed'}
                  </button>
                  {#if tier.manual_override}
                    <button class="btn sm" onclick={() => handleLoadOverride('shed', tier.id, 'auto')} disabled={busy}>Auto</button>
                  {/if}
                </div>
              </div>
            </div>
          {/each}
        </div>
      </div>

      <div>
        <div class="kpi-label" style="margin-bottom:8px;">Surplus PV Opportunity Dump Loads (Active: {data.loads.active_dump_watts_total}W)</div>
        <div style="display:grid; gap:8px;">
          {#each data.loads.dump_loads as dl}
            <div class="kpi-card" style="padding:10px 12px;">
              <div style="display:flex; justify-content:space-between; align-items:center; gap:8px; flex-wrap:wrap;">
                <div>
                  <strong>{dl.name}</strong>
                  <div class="kpi-meta mono">{dl.reason} · ~{dl.estimated_watts}W</div>
                </div>
                <div style="display:flex; gap:6px; align-items:center;">
                  <span class="status-chip mono" style="border-color:{dl.active ? 'var(--solar)' : 'var(--border)'};">
                    {dl.active ? 'DIVERTING' : 'STANDBY'}
                  </span>
                  <button class="btn sm" onclick={() => handleLoadOverride('dump', dl.id, dl.active ? 'force_off' : 'force_on')} disabled={busy}>
                    {dl.active ? 'Stop' : 'Force On'}
                  </button>
                  {#if dl.manual_override}
                    <button class="btn sm" onclick={() => handleLoadOverride('dump', dl.id, 'auto')} disabled={busy}>Auto</button>
                  {/if}
                </div>
              </div>
            </div>
          {/each}
        </div>
      </div>
    </div>
  </section>

  <!-- Row 3: Zero-Internet Hardware Health Diagnostics + Encrypted Offline USB Backups -->
  <div class="grid-2">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Off-Grid Battery, MPPT &amp; Thermal Diagnostics</h2>
          <div class="panel-sub">Detects cell balance drift, surge voltage sag, MPPT drop-offs &amp; clogged fan filters offline</div>
        </div>
      </div>
      <div style="display:grid; gap:8px;">
        {#each data.diagnostics.findings as f}
          <div
            class="kpi-card"
            style="padding:10px 12px; border-color:{f.severity === 'critical' ? 'var(--danger)' : f.severity === 'warning' ? 'var(--solar)' : 'var(--border)'};"
          >
            <div style="display:flex; justify-content:space-between; gap:8px;">
              <strong>{f.title}</strong>
              <span class="mono" style="font-size:11px; text-transform:uppercase;">{f.severity}</span>
            </div>
            <div class="kpi-meta" style="margin-top:4px;">{f.detail}</div>
          </div>
        {/each}
      </div>
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">100% Offline Encrypted USB / NAS Backups</h2>
          <div class="panel-sub">Authenticated SQLite VACUUM INTO + AppConfig + Ed25519 device.key snapshots (.ospbak)</div>
        </div>
      </div>
      <div class="kpi-meta mono" style="margin-bottom:10px;">
        Backup Directory: {data.backups.target_dir} · Retention: keep last {data.backups.keep_last}
      </div>
      <div style="display:flex; gap:8px; margin-bottom:12px; flex-wrap:wrap;">
        <input
          type="password"
          class="input"
          style="flex:1; min-width:180px;"
          placeholder="Encryption passphrase — blank for a backup downloaded from this Pi"
          bind:value={backupPassphrase}
        />
        <button class="btn sm primary" onclick={handleRunBackup} disabled={busy}>Run Encrypted Backup Now</button>
      </div>

      {#if data.backups.backups.length === 0}
        <p class="kpi-meta">No offline backups created yet.</p>
      {:else}
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Backup File</th>
                <th>Size</th>
                <th>Action</th>
              </tr>
            </thead>
            <tbody class="mono" style="font-size:12px;">
              {#each data.backups.backups as b}
                <tr>
                  <td>{b.filename}</td>
                  <td>{(b.size_bytes / 1024).toFixed(1)} KB</td>
                  <td style="display:flex; gap:6px; flex-wrap:wrap;">
                    <button class="btn sm" onclick={() => handleVerifyBackup(b.filename)} disabled={busy}>
                      Verify HMAC
                    </button>
                    <button class="btn sm" onclick={() => handleRestoreBackup(b.filename, true)} disabled={busy}>
                      Test Restore
                    </button>
                    <button class="btn sm primary" onclick={() => handleRestoreBackup(b.filename, false)} disabled={busy}>
                      Stage Restore
                    </button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>
  </div>

  <HomesteadRows
    bind:busy bind:data {handleSaveCustomProfile} {handleSendLocalAlert} {handleSilenceBeacon}
    {handleValidateProfile} bind:localAlertChannel bind:localAlertMsg bind:studioResult
    bind:studioYaml
  />
{:else}
  <section class="panel">
    <p class="kpi-meta">Loading off-grid autonomy dashboard…</p>
  </section>
{/if}
