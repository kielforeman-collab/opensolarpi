<script lang="ts">
  // Off-grid homestead/alerting/profile-studio rows — split from OffGridAutonomy.svelte (Phase 2.2). State lives in the parent; bindable props preserve it.
  import { type OffGridDashboardResponse } from '../../types';
  import {
    isSimulatedSensorSource,
    sensorSourceBadge,
    sensorSourceKind
  } from '../../homestead';
  let {
    busy = $bindable(),
    data = $bindable(),
    handleSaveCustomProfile,
    handleSendLocalAlert,
    handleSilenceBeacon,
    handleValidateProfile,
    localAlertChannel = $bindable(),
    localAlertMsg = $bindable(),
    studioResult = $bindable(),
    studioYaml = $bindable(),
  }: {
    busy: boolean;
    data: OffGridDashboardResponse;
    handleSaveCustomProfile: (...args: any[]) => any;
    handleSendLocalAlert: (...args: any[]) => any;
    handleSilenceBeacon: (...args: any[]) => any;
    handleValidateProfile: (...args: any[]) => any;
    localAlertChannel: 'meshtastic_lora' | 'usb_gsm_sms' | 'cabin_beacon';
    localAlertMsg: string;
    studioResult: string | null;
    studioYaml: string;
  } = $props();
</script>

  <!-- Phase 6 Row 4: Homestead Water/Fuel/Temp Sensors + Parallel Stack & SmartShunt -->
  <div class="grid-2" style="margin-top:16px;">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Homestead Cistern, Fuel Tank &amp; Battery Room Sensors</h2>
          <div class="panel-sub">100% local 1-Wire DS18B20, ESPHome ultrasonic &amp; tank gauges tied into AGS &amp; Dump Loads</div>
        </div>
      </div>

      <div class="grid-2" style="gap:10px;">
        <div class="kpi-card">
          <div class="kpi-label">
            Water Cistern
            <span
              class="mono"
              style="color:{sensorSourceKind(data.homestead.cistern_source) === 'live' || sensorSourceKind(data.homestead.cistern_source) === 'manual' ? 'var(--battery)' : 'var(--danger)'};"
              title="Source: {data.homestead.cistern_source}"
            >
              · {sensorSourceBadge(data.homestead.cistern_source)}
            </span>
          </div>
          <div class="kpi-value mono">{data.homestead.cistern_level_pct.toFixed(0)}% · {data.homestead.cistern_gallons} gal</div>
          <div class="kpi-meta mono">
            Well-Pump Dump Gate: {data.homestead.well_pump_allowed_by_cistern ? 'ALLOWED (< 90%)' : 'FULL (PAUSED)'}
            {#if isSimulatedSensorSource(data.homestead.cistern_source)}
              · Simulated level — no live cistern sensor configured
            {/if}
          </div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">
            Generator Fuel ({data.homestead.fuel_tank_type})
            <span
              class="mono"
              style="color:{sensorSourceKind(data.homestead.fuel_tank_source) === 'live' || sensorSourceKind(data.homestead.fuel_tank_source) === 'manual' ? 'var(--battery)' : 'var(--danger)'};"
              title="Source: {data.homestead.fuel_tank_source}"
            >
              · {sensorSourceBadge(data.homestead.fuel_tank_source)}
            </span>
          </div>
          <div class="kpi-value mono">{data.homestead.fuel_tank_pct.toFixed(0)}% · {data.homestead.fuel_tank_remaining_units} gal</div>
          <div class="kpi-meta mono">
            Est. Gen Runtime Left: {data.homestead.estimated_gen_hours_remaining.toFixed(0)} hrs
            {#if isSimulatedSensorSource(data.homestead.fuel_tank_source)}
              · Simulated level — AGS low-fuel cutoff cannot verify the tank
            {/if}
          </div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">
            Battery Room (1-Wire DS18B20)
            <span
              class="mono"
              style="color:{sensorSourceKind(data.homestead.battery_room_source) === 'live' || sensorSourceKind(data.homestead.battery_room_source) === 'manual' ? 'var(--battery)' : 'var(--danger)'};"
              title="Source: {data.homestead.battery_room_source}"
            >
              · {sensorSourceBadge(data.homestead.battery_room_source)}
            </span>
          </div>
          <div class="kpi-value mono">{data.homestead.battery_room_temp_c.toFixed(1)} °C</div>
          <div class="kpi-meta mono">
            {data.homestead.battery_room_freeze_alert ? 'FREEZE RISK — CHECK HEATER' : 'No freeze risk'}
            {#if isSimulatedSensorSource(data.homestead.battery_room_source)}
              · Simulated temperature — no 1-Wire sensor found
            {/if}
          </div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">
            Local Barometer / Weather
            <span
              class="mono"
              style="color:{sensorSourceKind(data.homestead.barometric_source) === 'live' || sensorSourceKind(data.homestead.barometric_source) === 'manual' ? 'var(--battery)' : 'var(--danger)'};"
              title="Source: {data.homestead.barometric_source}"
            >
              · {sensorSourceBadge(data.homestead.barometric_source)}
            </span>
          </div>
          <div class="kpi-value mono">{data.homestead.barometric_hpa.toFixed(1)} hPa</div>
          <div class="kpi-meta mono">
            Outdoor: {data.homestead.outdoor_temp_c.toFixed(1)} °C · {sensorSourceBadge(data.homestead.outdoor_source)}
            {#if isSimulatedSensorSource(data.homestead.outdoor_source)}
              (simulated — no outdoor sensor wired)
            {/if}
          </div>
        </div>
      </div>
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Parallel Inverter Stack &amp; Victron SmartShunt (VE.Direct)</h2>
          <div class="panel-sub">{data.parallel_stack.note}</div>
        </div>
        <span class="status-chip mono" style="border-color:{data.parallel_stack.divergence_warning ? 'var(--danger)' : 'var(--battery)'};">
          Max Share Δ: {data.parallel_stack.max_divergence_pct.toFixed(1)}%
        </span>
      </div>

      <div class="kpi-card" style="margin-bottom:10px;">
        <div class="kpi-label">DC Bus Shunt ({data.parallel_stack.shunt.online ? 'LIVE VE.DIRECT' : 'FUSED BMS'})</div>
        <div class="kpi-value mono" style="font-size:18px;">
          {data.parallel_stack.shunt.voltage_v.toFixed(2)} V · {data.parallel_stack.shunt.current_a.toFixed(1)} A · {data.parallel_stack.shunt.soc_pct.toFixed(1)}%
        </div>
        <div class="kpi-meta mono">{data.parallel_stack.shunt.note}</div>
      </div>

      {#if data.parallel_stack.units.length > 0}
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Inverter</th>
                <th>Load</th>
                <th>Share</th>
                <th>Deviation</th>
              </tr>
            </thead>
            <tbody class="mono" style="font-size:12px;">
              {#each data.parallel_stack.units as u}
                <tr>
                  <td>{u.name}</td>
                  <td>{u.load_w} W</td>
                  <td>{u.load_share_pct.toFixed(1)}%</td>
                  <td>{u.deviation_from_ideal_pct.toFixed(1)}%</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>
  </div>

  <!-- Phase 6 Row 5: Zero-Internet Alerting (LoRa / SMS / Beacon) + Live SocketCAN Sniffer & Watchdog -->
  <div class="grid-2" style="margin-top:16px;">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Zero-Internet Off-Grid Alerting (LoRa / SMS / Beacon)</h2>
          <div class="panel-sub">Meshtastic 915/868MHz mesh, USB GSM AT+CMGS modem &amp; cabin GPIO buzzer</div>
        </div>
        <button class="btn sm" onclick={handleSilenceBeacon} disabled={busy}>
          Silence Beacon ({data.local_alerts.cabin_beacon_mode.toUpperCase()})
        </button>
      </div>

      <div class="kpi-meta mono" style="margin-bottom:10px;">
        Cabin beacon GPIO {data.local_alerts.cabin_beacon_gpio_pin} ·
        {#if data.local_alerts.cabin_beacon_gpio_ok}
          last GPIO drive OK
        {:else}
          GPIO drive not confirmed — no beacon hardware detected on this host yet
        {/if}
      </div>

      <div class="grid-2" style="gap:8px; margin-bottom:10px;">
        <div class="field">
          <label for="la-chan">Local Transport</label>
          <select id="la-chan" class="select" bind:value={localAlertChannel}>
            <option value="meshtastic_lora">Meshtastic / LoRa Mesh</option>
            <option value="usb_gsm_sms">USB Cellular SMS (AT+CMGS)</option>
            <option value="cabin_beacon">Cabin GPIO Beacon / Buzzer</option>
          </select>
        </div>
        <div class="field">
          <label for="la-msg">Test Alert Text</label>
          <input id="la-msg" class="input" bind:value={localAlertMsg} />
        </div>
      </div>

      <button class="btn sm primary" onclick={handleSendLocalAlert} disabled={busy} style="margin-bottom:10px;">
        Dispatch Zero-Internet Alert
      </button>

      {#if data.local_alerts.recent_dispatches.length > 0}
        <div style="display:grid; gap:6px;">
          {#each data.local_alerts.recent_dispatches.slice(0, 4) as d}
            <div class="kpi-card" style="padding:8px 10px;">
              <div class="mono" style="font-size:11.5px;"><strong>{d.channel}</strong> · {d.severity.toUpperCase()} · {d.detail}</div>
            </div>
          {/each}
        </div>
      {/if}
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Live SocketCAN Sniffer, Watchdog &amp; Safe LVD Shutdown</h2>
          <div class="panel-sub">
            CAN TX: {data.hardware_guard.can_tx_count} frames ({data.hardware_guard.socketcan_interface}) · Watchdog pets: {data.hardware_guard.watchdog_pets}
          </div>
        </div>
        <span class="status-chip mono">
          LVD Guard: {data.hardware_guard.critical_shutdown_voltage_v.toFixed(1)}V
        </span>
      </div>

      {#if data.hardware_guard.safe_shutdown_armed_warning}
        <div class="kpi-card" style="margin-bottom:10px; border-color:var(--danger);">
          <div class="mono" style="font-size:12px;">{data.hardware_guard.safe_shutdown_armed_warning}</div>
        </div>
      {/if}

      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>Dir</th>
              <th>ID</th>
              <th>Payload (Hex)</th>
              <th>Kernel</th>
            </tr>
          </thead>
          <tbody class="mono" style="font-size:11.5px;">
            {#each data.hardware_guard.sniffer_frames.slice(0, 6) as sf}
              <tr>
                <td>{sf.direction}</td>
                <td>{sf.can_id_hex}</td>
                <td>{sf.payload_hex}</td>
                <td>{sf.delivered_to_kernel ? 'can0' : 'staged'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  </div>

  <!-- Phase 6 Row 6: Interactive Modbus Profile Studio -->
  <section class="panel" style="margin-top:16px;">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Interactive Modbus YAML Profile Studio</h2>
        <div class="panel-sub">Validate read_block coverage &amp; save custom inverter/MPPT/BMS YAML drivers directly to /data/profiles/</div>
      </div>
      <div style="display:flex; gap:8px;">
        <button class="btn sm" onclick={handleValidateProfile} disabled={busy}>Validate YAML</button>
        <button class="btn sm primary" onclick={handleSaveCustomProfile} disabled={busy}>Save Custom Profile</button>
      </div>
    </div>

    <textarea
      class="input mono"
      rows="8"
      style="width:100%; font-size:12px; resize:vertical;"
      bind:value={studioYaml}
      aria-label="Custom YAML Profile Editor"
    ></textarea>

    {#if studioResult}
      <p class="kpi-meta mono" style="margin-top:8px;">{studioResult}</p>
    {/if}
  </section>
