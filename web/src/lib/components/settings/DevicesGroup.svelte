<script lang="ts">
  // Settings devices group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import {
    type AppConfig,
    type CustomProfileEntry,
    type DeviceConfig,
    type DeviceProfileSummary
  } from '../../types';
  import {
    deleteCustomProfile,
    fetchCustomProfiles
  } from '../../api';
  import SettingsPanel from './SettingsPanel.svelte';

  import ResetButton from './ResetButton.svelte';

  let {
    busy = $bindable(),
    confirmCustomDelete = $bindable(),
    confirmDeleteId = $bindable(),
    customProfiles = $bindable(),
    customProfilesLoaded = $bindable(),
    dangerArmed = $bindable(),
    deviceIsNew = $bindable(),
    draft = $bindable(),
    editingDevice = $bindable(),
    claimFirstOpen,
    flash,
    markDirty,
    profiles,
    resetPanel,
    saveAppSection,
    saveOffGridSection,
  }: {
    busy: boolean;
    confirmCustomDelete: string | null;
    confirmDeleteId: string | null;
    customProfiles: CustomProfileEntry[];
    customProfilesLoaded: boolean;
    dangerArmed: string | null;
    deviceIsNew: boolean;
    draft: AppConfig;
    editingDevice: DeviceConfig | null;
    /** True only for this group's first mount; claim inside the initial-fetch effect. */
    claimFirstOpen: () => boolean;
    flash: (msg: string, isError?: boolean) => void;
    markDirty: () => void;
    profiles: DeviceProfileSummary[];
    resetPanel: (label: string, apply: (defaults: AppConfig) => void) => Promise<void>;
    saveAppSection: (label: string) => Promise<void>;
    saveOffGridSection: (label: string) => Promise<void>;
  } = $props();

  // First-open lazy fetch: claim on mount (not on selection, which
  // precedes the lazy chunk resolving) so the first entry fetches.
  let firstOpenStarted = false;
  $effect(() => {
    if (firstOpenStarted) return;
    firstOpenStarted = true;
    if (!claimFirstOpen()) return;
    refreshCustomProfiles();
  });

  function newDevice(): DeviceConfig {
    // Default profile is the RUiXU RX-12K — the default/main inverter.
    // The EG4 12000XP is just another option in the list, never the default.
    const defaultProfile =
      profiles.find((p) => p.id === 'ruixu_rx12k_saj_h2') ?? profiles[0];
    return {
      id: '',
      name: '',
      profile_id: defaultProfile?.id ?? '',
      enabled: true,
      allow_writes: false,
      transport: { type: 'modbus_tcp', host: '127.0.0.1', port: 502, unit_id: 1 }
    };
  }

  function startAddDevice() {
    editingDevice = newDevice();
    deviceIsNew = true;
  }

  function startEditDevice(d: DeviceConfig) {
    editingDevice = JSON.parse(JSON.stringify(d));
    deviceIsNew = false;
  }

  function setTransportType(t: DeviceConfig['transport']['type']) {
    if (!editingDevice) return;
    if (t === 'modbus_tcp' || t === 'rtu_over_tcp') {
      const prev = editingDevice.transport;
      const host = 'host' in prev ? prev.host : '127.0.0.1';
      const port = 'port' in prev && typeof prev.port === 'number' ? prev.port : 502;
      editingDevice.transport =
        t === 'modbus_tcp'
          ? { type: 'modbus_tcp', host, port, unit_id: 'unit_id' in prev ? prev.unit_id : 1 }
          : { type: 'rtu_over_tcp', host, port, unit_id: 'unit_id' in prev ? prev.unit_id : 1 };
    } else {
      const prev = editingDevice.transport;
      const port = 'port' in prev && typeof prev.port === 'string' ? prev.port : '/dev/serial/by-id/';
      editingDevice.transport =
        t === 'modbus_rtu'
          ? { type: 'modbus_rtu', port, baud_rate: 9600, unit_id: 'unit_id' in prev ? prev.unit_id : 1 }
          : { type: 'passive_rs485', port, baud_rate: 9600, unit_id: 'unit_id' in prev ? prev.unit_id : 1 };
    }
    markDirty();
  }

  function commitDevice() {
    if (!draft || !editingDevice) return;
    const d = editingDevice;
    if (!d.id.trim() || !d.name.trim() || !d.profile_id) {
      flash('Device needs an id, a name, and a profile.', true);
      return;
    }
    if (/\s/.test(d.id) || d.id.includes('/') || d.id.includes('..')) {
      flash('Device id must be a plain slug with no spaces, slashes, or "..".', true);
      return;
    }
    const idx = draft.devices.findIndex((x) => x.id === d.id);
    if (deviceIsNew && idx >= 0) {
      flash(`A device with id "${d.id}" already exists.`, true);
      return;
    }
    if (idx >= 0) draft.devices[idx] = JSON.parse(JSON.stringify(d));
    else draft.devices.push(JSON.parse(JSON.stringify(d)));
    editingDevice = null;
    markDirty();
    flash('Device staged — press "Save Devices" to write it to the Pi.');
  }

  function removeDevice(id: string) {
    if (!draft) return;
    draft.devices = draft.devices.filter((d) => d.id !== id);
    confirmDeleteId = null;
    markDirty();
    flash('Device staged for removal — press "Save Devices" to apply.');
  }

  async function refreshCustomProfiles() {
    try {
      customProfiles = await fetchCustomProfiles();
      customProfilesLoaded = true;
    } catch (e: any) {
      flash(`Could not list custom profiles: ${e?.message ?? String(e)}`, true);
    }
  }

  async function handleDeleteCustomProfile(id: string) {
    busy = true;
    try {
      const res = await deleteCustomProfile(id);
      confirmCustomDelete = null;
      flash(res.message);
      await refreshCustomProfiles();
    } catch (e: any) {
      flash(`Delete failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }
</script>

    <SettingsPanel title="Devices">
  {#snippet sub()}
            Every inverter, BMS, and meter the daemon polls. Adding a device here is the GUI way to
            do what used to need a config-file edit — pick a profile, pick a transport, save.
          {/snippet}
  {#snippet actions()}
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm primary" onclick={startAddDevice} disabled={busy}>+ Add Device</button>
          <button class="btn sm primary" onclick={() => saveAppSection('Devices')} disabled={busy}>
            Save Devices
          </button>
        </div>{/snippet}

      {#if draft.devices.length === 0}
        <p class="kpi-meta">No devices configured.</p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>ID</th><th>Name</th><th>Profile</th><th>Transport</th><th>Enabled</th><th>Writes</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each draft.devices as d}
                {@const prof = profiles.find((p) => p.id === d.profile_id)}
                <tr>
                  <td>{d.id}</td>
                  <td>{d.name}</td>
                  <td>
                    {prof ? `${prof.vendor} ${prof.model}` : d.profile_id}
                    {#if prof && !prof.register_map_verified}
                      <span class="badge muted" title="Register map not bench-verified">UNVERIFIED</span>
                    {/if}
                  </td>
                  <td>
                    {#if d.transport.type === 'modbus_tcp' || d.transport.type === 'rtu_over_tcp'}
                      {d.transport.type === 'modbus_tcp' ? 'Modbus TCP' : 'RTU over TCP'} · {d.transport.host}:{d.transport.port} · unit {d.transport.unit_id}
                    {:else}
                      {d.transport.type === 'modbus_rtu' ? 'Modbus RTU' : 'Passive RS485'} · {d.transport.port} · {d.transport.baud_rate} baud · unit {d.transport.unit_id}
                    {/if}
                  </td>
                  <td>{d.enabled ? 'Yes' : 'No'}</td>
                  <td>{d.allow_writes ? 'Yes' : 'No'}</td>
                  <td style="white-space:nowrap;">
                    <button class="btn sm" onclick={() => startEditDevice(d)}>Edit</button>
                    {#if confirmDeleteId === d.id}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => removeDevice(d.id)}>
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmDeleteId = d.id)}>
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

      {#if editingDevice}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {deviceIsNew ? 'Add Device' : `Edit Device · ${editingDevice.id}`}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="dev-id">Device ID (slug, no spaces)</label>
              <input id="dev-id" class="input mono" bind:value={editingDevice.id} disabled={!deviceIsNew} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="dev-name">Display Name</label>
              <input id="dev-name" class="input" bind:value={editingDevice.name} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="dev-profile">Hardware Profile</label>
              <select id="dev-profile" class="select" bind:value={editingDevice.profile_id} onchange={markDirty}>
                {#each profiles as p}
                  <option value={p.id}>
                    {p.vendor} {p.model} ({p.kind}){p.register_map_verified ? '' : ' — UNVERIFIED MAP'}
                  </option>
                {/each}
              </select>
              <div class="kpi-meta">
                All shipped maps are unverified until bench-tested — see Hardware Profiles below.
              </div>
            </div>
            <div class="field">
              <label for="dev-transport">Transport</label>
              <select
                id="dev-transport"
                class="select"
                value={editingDevice.transport.type}
                onchange={(e) => setTransportType(e.currentTarget.value as DeviceConfig['transport']['type'])}
              >
                <option value="modbus_tcp">Modbus TCP (Waveshare / simulator)</option>
                <option value="rtu_over_tcp">Modbus RTU over TCP (Waveshare transparent)</option>
                <option value="modbus_rtu">Modbus RTU (USB-RS485 serial)</option>
                <option value="passive_rs485">Passive RS485 listener (factory dongle attached)</option>
              </select>
            </div>
            {#if editingDevice.transport.type === 'modbus_tcp' || editingDevice.transport.type === 'rtu_over_tcp'}
              <div class="field">
                <label for="dev-host">Host</label>
                <input id="dev-host" class="input mono" bind:value={editingDevice.transport.host} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-port">TCP Port</label>
                <input id="dev-port" type="number" min="1" max="65535" class="input mono" bind:value={editingDevice.transport.port} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-unit">Unit ID</label>
                <input id="dev-unit" type="number" min="1" max="247" class="input mono" bind:value={editingDevice.transport.unit_id} oninput={markDirty} />
              </div>
            {:else}
              <div class="field">
                <label for="dev-sport">Serial Port</label>
                <input id="dev-sport" class="input mono" placeholder="/dev/serial/by-id/…" bind:value={editingDevice.transport.port} oninput={markDirty} />
                <div class="kpi-meta">Prefer a /dev/serial/by-id/ path — it survives USB re-plugs.</div>
              </div>
              <div class="field">
                <label for="dev-baud">Baud Rate</label>
                <input id="dev-baud" type="number" min="300" max="921600" class="input mono" bind:value={editingDevice.transport.baud_rate} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-sunit">Unit ID</label>
                <input id="dev-sunit" type="number" min="1" max="247" class="input mono" bind:value={editingDevice.transport.unit_id} oninput={markDirty} />
              </div>
            {/if}
          </div>
          <div style="display:flex; gap:16px; margin-bottom:12px; font-size:13px; flex-wrap:wrap;">
            <label><input type="checkbox" bind:checked={editingDevice.enabled} onchange={markDirty} /> Enabled (polled)</label>
            <label><input type="checkbox" bind:checked={editingDevice.allow_writes} onchange={markDirty} /> Allow writes to this device</label>
          </div>
          <p class="kpi-meta" style="margin-bottom:12px;">
            Writes stay blocked globally while Read-Only mode is on (Safety group), and
            unverified-map writes stay blocked unless explicitly allowed there.
          </p>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitDevice}>Stage Device</button>
            <button class="btn sm" onclick={() => (editingDevice = null)}>Cancel</button>
          </div>
        </div>
      {/if}
    </SettingsPanel>
    <SettingsPanel title="Homestead Sensors">
  {#snippet sub()}Cistern, fuel tank, and battery-room sensors. Sensors are devices too — they live here now.{/snippet}
  {#snippet actions()}
        <button class="btn sm primary" onclick={() => saveOffGridSection('Homestead sensor settings')} disabled={busy}>
          Save
        </button>{/snippet}
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.homestead.enabled} onchange={markDirty} /> Homestead sensors enabled
          </label>
        </div>
        <div class="field">
          <label for="hs-cistern-ep">Cistern Level Endpoint (optional)</label>
          <input id="hs-cistern-ep" class="input mono" placeholder="http://esphome.local/sensor/cistern_pct" bind:value={draft.offgrid.homestead.cistern_endpoint} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-cap">Cistern Capacity (gal)</label>
          <input id="hs-cistern-cap" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.homestead.cistern_capacity_gallons} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-stop">Stop Well Pump Above (%)</label>
          <input id="hs-cistern-stop" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.cistern_stop_pump_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-low">Cistern Low Alert Below (%)</label>
          <input id="hs-cistern-low" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.cistern_low_alert_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-fuel-ep">Fuel Tank Endpoint (optional)</label>
          <input id="hs-fuel-ep" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_endpoint} oninput={markDirty} />
          <div class="kpi-meta">Without a real fuel reading, AGS fuel interlocks stay open — see Generator.</div>
        </div>
        <div class="field">
          <label for="hs-fuel-type">Fuel Tank Type</label>
          <select id="hs-fuel-type" class="select" bind:value={draft.offgrid.homestead.fuel_tank_type} onchange={markDirty}>
            <option value="propane">Propane</option>
            <option value="diesel">Diesel</option>
            <option value="gasoline">Gasoline</option>
          </select>
        </div>
        <div class="field">
          <label for="hs-fuel-cap">Fuel Tank Capacity (units)</label>
          <input id="hs-fuel-cap" type="number" step="10" min="0" max="100000" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_capacity_units} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-fuel-low">Fuel Low Alert Below (%)</label>
          <input id="hs-fuel-low" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_low_alert_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-w1">Battery Room 1-Wire Path (optional)</label>
          <input id="hs-w1" class="input mono" placeholder="/sys/bus/w1/devices/28-…/w1_slave" bind:value={draft.offgrid.homestead.battery_room_w1_path} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-baro">Barometer Endpoint (optional)</label>
          <input id="hs-baro" class="input mono" bind:value={draft.offgrid.homestead.barometer_endpoint} oninput={markDirty} />
        </div>
      </div>

      <ResetButton label="Homestead sensors" armed={dangerArmed === 'Homestead sensors'} {busy} onclick={() => { const cur = draft; if (cur) void resetPanel('Homestead sensors', (d) => { cur.offgrid.homestead = d.offgrid.homestead; }); }} />
</SettingsPanel>
    <SettingsPanel title="Hardware Profiles">
  {#snippet sub()}
            The declarative YAML register maps the daemon polls. Every shipped map is unverified
            until bench-tested against real hardware — the UI says so on every row, and writes to
            unverified maps stay blocked unless explicitly allowed in Write Safety.
          {/snippet}
  {#snippet actions()}
        <button class="btn sm" onclick={refreshCustomProfiles} disabled={busy}>Refresh Custom Profiles</button>{/snippet}
      <div class="table-wrap" style="margin-bottom:14px;">
        <table>
          <thead>
            <tr><th>Profile ID</th><th>Vendor / Model</th><th>Kind</th><th>Map</th><th>Metrics / Settings</th><th>Source</th></tr>
          </thead>
          <tbody style="font-size:12.5px;">
            {#each profiles as prof}
              <tr>
                <td class="mono">{prof.id}</td>
                <td>{prof.vendor} {prof.model}</td>
                <td class="mono">{prof.kind}</td>
                <td>
                  {#if prof.register_map_verified}
                    <span class="badge active">VERIFIED</span>
                  {:else}
                    <span class="badge muted" title="Register addresses not bench-verified">UNVERIFIED</span>
                  {/if}
                </td>
                <td class="mono">{prof.metrics?.length ?? 0} / {prof.settings?.length ?? 0}</td>
                <td style="font-size:12px; color:var(--text-muted);">
                  {prof.source_reference || prof.wiring_notes || '—'}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <h3 class="panel-title" style="margin-bottom:8px;">Custom Profiles (Profile Studio)</h3>
      {#if !customProfilesLoaded}
        <p class="kpi-meta">Loading custom profiles…</p>
      {:else if customProfiles.length === 0}
        <p class="kpi-meta" style="margin-bottom:12px;">
          No custom profiles saved yet. Write one in the Profile Studio on the Off-Grid tab — it
          lands in <code class="mono">/data/profiles/</code> and takes effect after a daemon restart.
        </p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>ID</th><th>Vendor / Model</th><th>Kind</th><th>Path</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each customProfiles as cp}
                <tr>
                  <td>{cp.id}</td>
                  <td>{cp.vendor} {cp.model}</td>
                  <td>{cp.kind}</td>
                  <td style="font-size:11.5px;">{cp.path}</td>
                  <td style="white-space:nowrap;">
                    {#if cp.error}
                      <span class="badge dry" title={cp.error}>INVALID</span>
                    {/if}
                    {#if confirmCustomDelete === cp.id}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => handleDeleteCustomProfile(cp.id)}>
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmCustomDelete = cp.id)}>
                        Delete
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <p class="kpi-meta">
          Deleting a custom profile removes the file; the running daemon keeps using it until
          restart. Custom profiles can never be marked verified — the server refuses that.
        </p>
      {/if}
    </SettingsPanel>
