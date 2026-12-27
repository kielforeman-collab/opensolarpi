<script lang="ts">
  // Settings power group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AppConfig
  } from '../../types';
  import TariffEditor from '../TariffEditor.svelte';

  import SettingsPanel from './SettingsPanel.svelte';

  import ResetButton from './ResetButton.svelte';

  let {
    busy = $bindable(),
    config,
    dangerArmed = $bindable(),
    draft = $bindable(),
    editingTier = $bindable(),
    flash,
    markDirty,
    onConfigUpdated,
    resetPanel,
    saveOffGridSection,
    showGridTied = $bindable(),
  }: {
    busy: boolean;
    config: AppConfig | null;
    dangerArmed: string | null;
    draft: AppConfig;
    editingTier: { kind: 'tier' | 'dump'; index: number; value: any } | null;
    flash: (msg: string, isError?: boolean) => void;
    markDirty: () => void;
    onConfigUpdated: () => void;
    resetPanel: (label: string, apply: (defaults: AppConfig) => void) => Promise<void>;
    saveOffGridSection: (label: string) => Promise<void>;
    showGridTied: boolean;
  } = $props();

  function startAddTier(kind: 'tier' | 'dump') {
    if (!draft) return;
    const value =
      kind === 'tier'
        ? {
            id: `tier-${Date.now().toString(36)}`,
            name: '',
            priority: (draft.offgrid.load_shedding.tiers.length + 1) as number,
            shed_below_soc_pct: 40,
            restore_above_soc_pct: 52,
            min_dwell_seconds: 300,
            relay_kind: 'shelly_gen2',
            endpoint: '',
            estimated_watts: 0
          }
        : {
            id: `dump-${Date.now().toString(36)}`,
            name: '',
            enable_above_soc_pct: 92,
            disable_below_soc_pct: 86,
            min_surplus_w: 1500,
            min_dwell_seconds: 300,
            relay_kind: 'shelly_gen2',
            endpoint: '',
            estimated_watts: 0
          };
    editingTier = { kind, index: -1, value };
  }

  function commitTier() {
    if (!draft || !editingTier) return;
    const { kind, index, value } = editingTier;
    if (!value.name.trim() || !value.endpoint.trim()) {
      flash('Load entry needs a name and a relay endpoint.', true);
      return;
    }
    const list =
      kind === 'tier' ? draft.offgrid.load_shedding.tiers : draft.offgrid.load_shedding.dump_loads;
    if (index >= 0) list[index] = JSON.parse(JSON.stringify(value));
    else list.push(JSON.parse(JSON.stringify(value)));
    editingTier = null;
    markDirty();
    flash('Load entry staged — press "Save Load Shedding" to apply.');
  }
</script>

    <SettingsPanel id="panel-battery" title="Battery">
  {#snippet sub()}
            Bank size, reserve, and the closed-loop CAN-BMS guard — previously only the cell taper,
            cold cutoff, and heater-off were editable.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Battery & CAN-BMS settings')} disabled={busy}>
          Save Battery Settings
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label for="bat-kwh">Bank Capacity (kWh)</label>
          <input id="bat-kwh" type="number" step="0.1" min="0" max="10000" class="input mono" bind:value={draft.offgrid.battery_bank_capacity_kwh} oninput={markDirty} />
          <div class="kpi-meta">Runtime estimates and autonomy math use this number.</div>
        </div>
        <div class="field" style="display:flex; align-items:flex-end;">
          <button
            class="btn sm"
            onclick={() => {
              if (!draft) return;
              draft.offgrid.battery_bank_capacity_kwh = 51.2;
              markDirty();
            }}
          >
            Use My Bank: 10× RX-LFP48100 = 51.2 kWh (1000 Ah @ 51.2 V)
          </button>
        </div>
        <div class="field">
          <label for="bat-reserve">Autonomy Reserve SOC (%)</label>
          <input id="bat-reserve" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.autonomy_reserve_soc_pct} oninput={markDirty} />
          <div class="kpi-meta">Below this SOC the system treats the bank as "reserve only" — {(draft.offgrid.battery_bank_capacity_kwh * draft.offgrid.autonomy_reserve_soc_pct / 100).toFixed(1)} kWh of your {draft.offgrid.battery_bank_capacity_kwh} kWh bank stays in reserve.</div>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.can_bms.enabled} onchange={markDirty} /> CAN-BMS enabled
          </label>
        </div>
        <div class="field">
          <label for="can-iface">CAN Interface</label>
          <input id="can-iface" class="input mono" bind:value={draft.offgrid.can_bms.interface} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-proto">CAN Protocol</label>
          <select id="can-proto" class="select" bind:value={draft.offgrid.can_bms.protocol} onchange={markDirty}>
            <option value="pylontech_can">Pylontech CAN</option>
            <option value="luxpower_can">Luxpower CAN</option>
          </select>
        </div>
        <div class="field">
          <label for="can-cv">Target Charge Voltage (V)</label>
          <input id="can-cv" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.can_bms.target_charge_voltage_v} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-ccl">Max Charge Current (A)</label>
          <input id="can-ccl" type="number" step="1" min="0" max="1000" class="input mono" bind:value={draft.offgrid.can_bms.max_charge_current_a} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-dcl">Max Discharge Current (A)</label>
          <input id="can-dcl" type="number" step="1" min="0" max="1000" class="input mono" bind:value={draft.offgrid.can_bms.max_discharge_current_a} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-taper2">Cell Taper Start (mV)</label>
          <input id="can-taper2" type="number" min="2000" max="4500" class="input mono" bind:value={draft.offgrid.can_bms.cell_taper_start_mv} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-cutoff">Cell Hard Cutoff (mV) — CCL drops to 0 A</label>
          <input id="can-cutoff" type="number" min="2000" max="4500" class="input mono" bind:value={draft.offgrid.can_bms.cell_hard_cutoff_mv} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-cold2">Cold Charge Cutoff (°C)</label>
          <input id="can-cold2" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.cold_charge_cutoff_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heaton">Heater Pad On Below (°C)</label>
          <input id="can-heaton" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.heater_on_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heatoff">Heater Pad Off Above (°C)</label>
          <input id="can-heatoff" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.heater_off_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heater-ep">Heater Relay Endpoint (optional)</label>
          <input id="can-heater-ep" class="input mono" placeholder="http://192.168.1.x/relay/0" bind:value={draft.offgrid.can_bms.heater_relay_endpoint} oninput={markDirty} />
        </div>
      </div>
      <div style="border-top:1px solid var(--border); padding-top:12px;">
        <h3 class="panel-title" style="margin-bottom:10px;">DC Shunt (Victron VE.Direct)</h3>
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.shunt.enabled} onchange={markDirty} /> Shunt enabled
            </label>
          </div>
          <div class="field">
            <label for="shunt-port">VE.Direct Port</label>
            <input id="shunt-port" class="input mono" bind:value={draft.offgrid.shunt.vedirect_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="shunt-mppt">External MPPT VE.Direct Port (optional)</label>
            <input id="shunt-mppt" class="input mono" bind:value={draft.offgrid.shunt.external_mppt_vedirect_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="shunt-div">Parallel Divergence Alert (%)</label>
            <input id="shunt-div" type="number" step="1" min="0" max="100" class="input mono" bind:value={draft.offgrid.shunt.parallel_divergence_alert_pct} oninput={markDirty} />
          </div>
        </div>
      </div>

      <ResetButton label="Battery" armed={dangerArmed === 'Battery'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Battery', (d) => { cur.offgrid.battery_bank_capacity_kwh = d.offgrid.battery_bank_capacity_kwh; cur.offgrid.autonomy_reserve_soc_pct = d.offgrid.autonomy_reserve_soc_pct; cur.offgrid.can_bms = d.offgrid.can_bms; cur.offgrid.shunt = d.offgrid.shunt; }); }} />
</SettingsPanel>
    <SettingsPanel id="panel-generator" title="Generator">
  {#snippet sub()}
            Every AGS field — previously only start/stop/emergency SOC, quiet hours, and relay mode
            were editable. Manual start/stop stays in the Off-Grid tab.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Generator (AGS) settings')} disabled={busy}>
          Save Generator Settings
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.ags.enabled} onchange={markDirty} /> AGS enabled
          </label>
        </div>
        <div class="field">
          <label for="ags-relay-mode">Relay Mode</label>
          <select id="ags-relay-mode" class="select" bind:value={draft.offgrid.ags.relay_mode} onchange={markDirty}>
            <option value="dry_run">Dry Run (evaluate, never energize)</option>
            <option value="inverter_dry_contact">Inverter Dry Contact</option>
            <option value="shelly_relay">Shelly Dry Relay</option>
            <option value="gpio_pin">Raspberry Pi GPIO</option>
          </select>
          <div class="kpi-meta">
            Inverter Dry Contact is rejected by the server unless the target device's profile
            declares a generator dry-contact register — no shipped profile does yet, so use
            Shelly or GPIO for a real generator.
          </div>
        </div>
        <div class="field">
          <label for="ags-target">Relay Target (device id, GPIO pin, or Shelly URL)</label>
          <input id="ags-target" class="input mono" bind:value={draft.offgrid.ags.relay_target} oninput={markDirty} />
          <div class="kpi-meta">
            Devices: {draft.devices.map((d) => d.id).join(', ') || 'none configured'}.
          </div>
        </div>
        <div class="field">
          <label for="ags-start">Start SOC (%)</label>
          <input id="ags-start" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.start_soc_pct} oninput={markDirty} />
          <div class="kpi-meta">Generator auto-start at {(draft.offgrid.battery_bank_capacity_kwh * draft.offgrid.ags.start_soc_pct / 100).toFixed(1)} kWh remaining in the bank.</div>
        </div>
        <div class="field">
          <label for="ags-stop">Bulk-Only Stop SOC (%)</label>
          <input id="ags-stop" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.stop_soc_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-emerg">Emergency SOC (%) — overrides quiet hours</label>
          <input id="ags-emerg" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.emergency_soc_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-startv">Start Voltage (V)</label>
          <input id="ags-startv" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.start_voltage_v} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-overw">Overload Assist Threshold (W)</label>
          <input id="ags-overw" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.ags.overload_assist_w} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-overd">Overload Dwell (s)</label>
          <input id="ags-overd" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.overload_dwell_s} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-qs">Quiet Hours Start (0–23)</label>
          <input id="ags-qs" type="number" min="0" max="23" class="input mono" bind:value={draft.offgrid.ags.quiet_hours_start} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-qe">Quiet Hours End (0–23)</label>
          <input id="ags-qe" type="number" min="0" max="23" class="input mono" bind:value={draft.offgrid.ags.quiet_hours_end} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-warm">Warmup (s)</label>
          <input id="ags-warm" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.warmup_seconds} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-cool">Cooldown (s)</label>
          <input id="ags-cool" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.cooldown_seconds} oninput={markDirty} />
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.ags.exercise_enabled} onchange={markDirty} /> Exercise runs enabled
          </label>
        </div>
        <div class="field">
          <label for="ags-exd">Exercise Interval (days)</label>
          <input id="ags-exd" type="number" min="1" max="365" class="input mono" bind:value={draft.offgrid.ags.exercise_interval_days} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-exm">Exercise Duration (min)</label>
          <input id="ags-exm" type="number" min="1" max="1440" class="input mono" bind:value={draft.offgrid.ags.exercise_duration_min} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-kw">Generator Rated Power (kW)</label>
          <input id="ags-kw" type="number" step="0.5" min="0" max="500" class="input mono" bind:value={draft.offgrid.ags.rated_kw} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelrate">Fuel Burn at Full Load (per hour)</label>
          <input id="ags-fuelrate" type="number" step="0.05" min="0" max="1000" class="input mono" bind:value={draft.offgrid.ags.fuel_rate_full_load_per_hr} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelprice">Fuel Price (per unit)</label>
          <input id="ags-fuelprice" type="number" step="0.05" min="0" max="1000" class="input mono" bind:value={draft.offgrid.ags.fuel_price_per_unit} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelunit">Fuel Unit</label>
          <input id="ags-fuelunit" class="input mono" bind:value={draft.offgrid.ags.fuel_unit} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-oil">Oil Change Interval (hours)</label>
          <input id="ags-oil" type="number" step="10" min="0" max="100000" class="input mono" bind:value={draft.offgrid.ags.oil_change_interval_hours} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-maxrun">Max Continuous Run (min) — hard safety cap</label>
          <input id="ags-maxrun" type="number" min="30" max="10080" class="input mono" bind:value={draft.offgrid.ags.max_run_minutes} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-minfuel">Min Fuel Cutoff (%) — blocks start below this</label>
          <input id="ags-minfuel" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.min_fuel_cutoff_pct} oninput={markDirty} />
          <div class="kpi-meta">Needs a real fuel-tank reading (Devices → Homestead Sensors) — a simulated level never blocks a start.</div>
        </div>
        <div class="field">
          <label for="ags-maxtemp">Max Temp Cutoff (°C) — forces cooldown above this</label>
          <input id="ags-maxtemp" type="number" min="-40" max="200" class="input mono" bind:value={draft.offgrid.ags.max_temp_cutoff_c} oninput={markDirty} />
        </div>
      </div>

      <ResetButton label="Generator" armed={dangerArmed === 'Generator'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Generator', (d) => { cur.offgrid.ags = d.offgrid.ags; }); }} />
</SettingsPanel>
    <SettingsPanel id="panel-loads" title="Load Shedding &amp; Dump Loads">
  {#snippet sub()}
            SOC tiers and surplus dump loads — previously display-only with manual overrides. The
            water-heater inverter smart-load tier was removed upstream: no shipped profile defines
            that setting, so wire it to a Shelly/Tasmota tier instead.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Load shedding settings')} disabled={busy}>
          Save Load Shedding
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.load_shedding.enabled} onchange={markDirty} /> Load shedding enabled
          </label>
        </div>
        <div class="field">
          <label for="ls-imb">Split-Phase Max Imbalance (W)</label>
          <input id="ls-imb" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.load_shedding.split_phase_max_imbalance_w} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ls-leg">Leg Overload Warning (W)</label>
          <input id="ls-leg" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.load_shedding.leg_overload_w} oninput={markDirty} />
        </div>
      </div>

      <h3 class="panel-title" style="margin-bottom:8px;">Shed Tiers</h3>
      <div class="table-wrap" style="margin-bottom:10px;">
        <table>
          <thead>
            <tr><th>Priority</th><th>Name</th><th>Shed Below %</th><th>Restore Above %</th><th>Dwell (s)</th><th>Relay</th><th>Endpoint</th><th>Est. W</th><th></th></tr>
          </thead>
          <tbody class="mono" style="font-size:12.5px;">
            {#each draft.offgrid.load_shedding.tiers as tier, i}
              <tr>
                <td>{tier.priority}</td>
                <td>{tier.name}</td>
                <td>{tier.shed_below_soc_pct}%</td>
                <td>{tier.restore_above_soc_pct}%</td>
                <td>{tier.min_dwell_seconds}</td>
                <td>{tier.relay_kind}</td>
                <td>{tier.endpoint}</td>
                <td>{tier.estimated_watts}</td>
                <td style="white-space:nowrap;">
                  <button class="btn sm" onclick={() => (editingTier = { kind: 'tier', index: i, value: JSON.parse(JSON.stringify(tier)) })}>Edit</button>
                  <button
                    class="btn sm"
                    style="color:var(--danger);"
                    onclick={() => {
                      if (!draft) return;
                      draft.offgrid.load_shedding.tiers.splice(i, 1);
                      markDirty();
                    }}
                  >
                    Delete
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <button class="btn sm" style="margin-bottom:16px;" onclick={() => startAddTier('tier')}>+ Add Shed Tier</button>

      <h3 class="panel-title" style="margin-bottom:8px;">Surplus Dump Loads</h3>
      <div class="table-wrap" style="margin-bottom:10px;">
        <table>
          <thead>
            <tr><th>Name</th><th>Enable Above %</th><th>Disable Below %</th><th>Min Surplus (W)</th><th>Dwell (s)</th><th>Relay</th><th>Endpoint</th><th>Est. W</th><th></th></tr>
          </thead>
          <tbody class="mono" style="font-size:12.5px;">
            {#each draft.offgrid.load_shedding.dump_loads as dl, i}
              <tr>
                <td>{dl.name}</td>
                <td>{dl.enable_above_soc_pct}%</td>
                <td>{dl.disable_below_soc_pct}%</td>
                <td>{dl.min_surplus_w}</td>
                <td>{dl.min_dwell_seconds}</td>
                <td>{dl.relay_kind}</td>
                <td>{dl.endpoint}</td>
                <td>{dl.estimated_watts}</td>
                <td style="white-space:nowrap;">
                  <button class="btn sm" onclick={() => (editingTier = { kind: 'dump', index: i, value: JSON.parse(JSON.stringify(dl)) })}>Edit</button>
                  <button
                    class="btn sm"
                    style="color:var(--danger);"
                    onclick={() => {
                      if (!draft) return;
                      draft.offgrid.load_shedding.dump_loads.splice(i, 1);
                      markDirty();
                    }}
                  >
                    Delete
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <button class="btn sm" style="margin-bottom:14px;" onclick={() => startAddTier('dump')}>+ Add Dump Load</button>

      {#if editingTier}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {editingTier.kind === 'tier' ? 'Shed Tier' : 'Dump Load'} · {editingTier.index >= 0 ? 'Edit' : 'Add'}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="lt-name">Name</label>
              <input id="lt-name" class="input" bind:value={editingTier.value.name} oninput={markDirty} />
            </div>
            {#if editingTier.kind === 'tier'}
              <div class="field">
                <label for="lt-pri">Priority (1 sheds first)</label>
                <input id="lt-pri" type="number" min="1" max="99" class="input mono" bind:value={editingTier.value.priority} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-shed">Shed Below SOC (%)</label>
                <input id="lt-shed" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.shed_below_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-restore">Restore Above SOC (%)</label>
                <input id="lt-restore" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.restore_above_soc_pct} oninput={markDirty} />
              </div>
            {:else}
              <div class="field">
                <label for="lt-enable">Enable Above SOC (%)</label>
                <input id="lt-enable" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.enable_above_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-disable">Disable Below SOC (%)</label>
                <input id="lt-disable" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.disable_below_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-surplus">Min Surplus (W)</label>
                <input id="lt-surplus" type="number" step="100" min="0" max="100000" class="input mono" bind:value={editingTier.value.min_surplus_w} oninput={markDirty} />
              </div>
            {/if}
            <div class="field">
              <label for="lt-dwell">Min Dwell (s)</label>
              <input id="lt-dwell" type="number" min="0" max="86400" class="input mono" bind:value={editingTier.value.min_dwell_seconds} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="lt-kind">Relay Kind</label>
              <select id="lt-kind" class="select" bind:value={editingTier.value.relay_kind} onchange={markDirty}>
                <option value="shelly_gen2">Shelly Gen2</option>
                <option value="tasmota">Tasmota</option>
                <option value="gpio">GPIO</option>
                <option value="inverter_smart_load">Inverter Smart Load (custom profiles only)</option>
              </select>
            </div>
            <div class="field">
              <label for="lt-ep">Relay Endpoint</label>
              <input id="lt-ep" class="input mono" placeholder="http://192.168.1.x" bind:value={editingTier.value.endpoint} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="lt-w">Estimated Watts</label>
              <input id="lt-w" type="number" step="50" min="0" max="100000" class="input mono" bind:value={editingTier.value.estimated_watts} oninput={markDirty} />
            </div>
          </div>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitTier}>Stage Entry</button>
            <button class="btn sm" onclick={() => (editingTier = null)}>Cancel</button>
          </div>
        </div>
      {/if}

      <ResetButton label="Load shedding" armed={dangerArmed === 'Load shedding'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Load shedding', (d) => { cur.offgrid.load_shedding = d.offgrid.load_shedding; }); }} />
</SettingsPanel>
    <SettingsPanel id="panel-gridtied" title="Grid-Tied">
  {#snippet sub()}
            Utility time-of-use rates (e.g. BC Hydro) live here, out of the off-grid flow —
            an off-grid site never needs this submenu.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm" onclick={() => (showGridTied = !showGridTied)}>
          {showGridTied ? 'Hide Grid-Tied Settings' : 'Grid-Tied Settings'}
        </button>{/snippet}
      {#if showGridTied && config}
        <TariffEditor {config} {onConfigUpdated} />
      {/if}
    </SettingsPanel>
