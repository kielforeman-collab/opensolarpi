<script lang="ts">
  import type { StripAlert } from '../appDerived';
  // App shell Overview — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import {
    type AlertEventRecord,
    type AppConfig,
    type HistoryPoint,
    type InverterMetrics,
    type OffGridDashboardResponse,
    type SiteSnapshot
  } from '../types';
  import {
    PHONE_LABELS,
    PHONE_PAGES,
    type PhonePage,
    stepPhonePage
  ,
    type SettingsSection,
    type View
  } from '../mobileNav';
  import PowerFlow from '../components/PowerFlow.svelte';
  import { fmtWatts } from '../api';
  import type { ThemePlugin } from '../themes';
  let {
    MockupFlow = $bindable(),
    UplotChart = $bindable(),
    alertEvents = $bindable(),
    arrayKwp,
    bankCapacityKwh,
    battFoot,
    battState,
    config = $bindable(),
    flowGenBusy = $bindable(),
    flowGenMsg = $bindable(),
    fmtEventTime,
    fuelPct,
    genState,
    goView,
    handleFlowGenToggle,
    handleLoadOverride,
    hardwareLine,
    historyHours = $bindable(),
    historyPoints = $bindable(),
    isMockupLayout,
    loadHistory,
    loadOverrideError = $bindable(),
    loadOverviewRange,
    now = $bindable(),
    offgrid = $bindable(),
    overviewRange = $bindable(),
    packCount,
    peakSolar,
    phonePage = $bindable(),
    primaryInv,
    resolveAlert,
    ringCircumference,
    ringOffset,
    selfSufficiencyToday,
    setPhonePage,
    snap = $bindable(),
    solarDeltaPct,
    storedTodayKwh,
    theme = $bindable(),
    topAlert,
    topAlertEventId,
    updatedSecs,
    wsConnected = $bindable(),
  }: {
    MockupFlow: any;
    UplotChart: any;
    alertEvents: AlertEventRecord[] | null;
    arrayKwp: number | null;
    bankCapacityKwh: number;
    battFoot: string;
    battState: string;
    config: AppConfig | null;
    flowGenBusy: boolean;
    flowGenMsg: string | null;
    fmtEventTime: (ts: string) => string;
    fuelPct: number | null;
    genState: any;
    goView: (view: View, section?: SettingsSection) => void;
    handleFlowGenToggle: () => Promise<void>;
    handleLoadOverride: (...args: any[]) => any;
    hardwareLine: string;
    historyHours: number;
    historyPoints: HistoryPoint[];
    isMockupLayout: boolean;
    loadHistory: (hours: number) => Promise<void>;
    loadOverrideError: string | null;
    loadOverviewRange: (range: '24h' | '7d') => Promise<void>;
    now: number;
    offgrid: OffGridDashboardResponse | null;
    overviewRange: '24h' | '7d';
    packCount: number;
    peakSolar: { kw: string; at: string } | null;
    phonePage: PhonePage;
    primaryInv: InverterMetrics | null | undefined;
    resolveAlert: (id: number) => Promise<void>;
    ringCircumference: number;
    ringOffset: number;
    selfSufficiencyToday: number | null;
    setPhonePage: (page: PhonePage) => void;
    snap: SiteSnapshot;
    solarDeltaPct: string | null;
    storedTodayKwh: number;
    theme: ThemePlugin;
    topAlert: StripAlert | null;
    topAlertEventId: number | null;
    updatedSecs: number;
    wsConnected: boolean;
  } = $props();
</script>

        <!-- ================= OVERVIEW (mockup order) ================= -->
        <div class="pagehead">
          <div>
            <h1>System overview</h1>
            <p>{hardwareLine}</p>
          </div>
          <div style="margin-left:auto; display:flex; gap:8px; align-items:center;">
            <span class="live-pill"><span class="live-dot" class:off={!wsConnected}></span>{wsConnected ? 'LIVE' : 'OFFLINE'}</span>
            <span class="mono" style="font-size:12px; color:var(--text-muted);">updated {updatedSecs} s ago</span>
          </div>
        </div>

        {#if topAlert}
          <div class="alert-strip" role="status">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z" /><path d="M12 9v4M12 17h.01" /></svg>
            <div><b>{topAlert.title}</b> <span>{topAlert.message}</span></div>
            {#if topAlertEventId !== null}
              <button onclick={() => resolveAlert(topAlertEventId)}>Acknowledge</button>
            {/if}
          </div>
        {/if}

        <nav class="phone-pager" aria-label="Overview sections — tap or swipe to switch">
          {#each PHONE_PAGES as p}
            <button
              class:active={phonePage === p}
              aria-current={phonePage === p ? 'page' : undefined}
              onclick={() => setPhonePage(p)}
            >
              {PHONE_LABELS[p]}
            </button>
          {/each}
        </nav>

        <!-- Phone page: Flow — the flow schematic + TODAY scoreboard -->
        <div class="phone-page" data-phone-page="flow" class:active={phonePage === 'flow'}>
        <!-- Power flow -->
        <section class="panel flow-panel">
          <div class="panel-header card-h">
            <div>
              <h2 class="panel-title">{isMockupLayout ? 'Power flow' : 'Live Power Flow'}</h2>
              <div class="panel-sub">
                {isMockupLayout
                  ? 'Right now'
                  : `Updated ${new Date(snap.timestamp).toLocaleTimeString()} · ${config?.read_only_mode === false ? 'Verified Control Active (EEPROM Guard On)' : 'Read-Only Safety Mode Active'}`}
              </div>
            </div>
            {#if !isMockupLayout}
              <div class="status-chip mono">
                Cell Δ: {snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : 'Closed-Loop'}
              </div>
            {/if}
          </div>
          {#if isMockupLayout}
            {#if MockupFlow}<MockupFlow
              {snap}
              {genState}
              {fuelPct}
              {arrayKwp}
              genHours={offgrid?.ags.stats.total_runtime_hours ?? null}
              agsEnabled={offgrid?.ags.enabled ?? null}
              genBusy={flowGenBusy}
              onGenToggle={handleFlowGenToggle}
              onHistory={() => goView('energy')}
              onBatteryDetail={() => setPhonePage('battery')}
            />{/if}
            {#if flowGenMsg}<p class="panel-sub" style="padding:0 14px 10px; margin:0;">{flowGenMsg}</p>{/if}
          {:else}
            <PowerFlow {snap} themeId={theme.id} {genState} {fuelPct} />
          {/if}
        </section>

        {#if isMockupLayout}
          <!-- Today scoreboard: one line, not a second dashboard. Live kW
               lives on the flow nodes above; this line is energy (kWh) only. -->
          <div class="panel scoreboard" aria-label="Today's energy totals">
            <span class="sb-lab">TODAY</span>
            <span>Solar <b class="mono">{snap.totals.pv_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>Home <b class="mono">{snap.totals.load_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>
              Stored
              <b class="mono">{storedTodayKwh >= 0 ? '+' : ''}{storedTodayKwh.toFixed(1)} kWh</b>
            </span>
            <span>Generator <b class="mono">{snap.totals.generator_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>
              Self-consumed
              <b class="mono">
                {#if selfSufficiencyToday !== null}{selfSufficiencyToday.toFixed(0)}%{:else}—{/if}
              </b>
            </span>
          </div>
        {:else}
        <!-- Day-total KPIs (live kW lives in the flow nodes now) -->
        <section class="kpi-grid">
          <div class="kpi">
            <div class="kpi-label"><span>Solar today</span></div>
            <div class="kpi-value mono c-solar">
              {snap.totals.pv_energy_today_kwh.toFixed(1)} <small>kWh</small>
            </div>
            <div class="kpi-meta">
              {#if solarDeltaPct !== null}
                {Number(solarDeltaPct) >= 0 ? '▲' : '▼'} {Math.abs(Number(solarDeltaPct))}% vs yesterday
              {:else}No yesterday total to compare{/if}
              {#if peakSolar} · peak {peakSolar.kw} kW at {peakSolar.at}{/if}
            </div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Battery</span><span class="mono">{snap.battery_bank.source}</span></div>
            <div class="kpi-value mono c-battery">
              {snap.totals.battery_soc_pct.toFixed(0)}<small>% · {snap.battery_bank.remaining_kwh.toFixed(1)} kWh left</small>
            </div>
            <div class="kpi-meta">{battFoot}</div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Consumption today</span></div>
            <div class="kpi-value mono">
              {snap.totals.load_energy_today_kwh.toFixed(1)} <small>kWh</small>
            </div>
            <div class="kpi-meta">
              {#if selfSufficiencyToday !== null}
                {selfSufficiencyToday.toFixed(0)}% self-sufficient today · largest load not yet tracked
              {:else}Largest load: not yet tracked{/if}
            </div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Grid</span></div>
            <div class="kpi-value mono c-grid">
              {snap.totals.grid_import_today_kwh.toFixed(1)} <small>kWh imported</small>
            </div>
            <div class="kpi-meta">
              Exported {snap.totals.grid_export_today_kwh.toFixed(1)} kWh
              {#if snap.totals.grid_import_today_kwh < 0.05} · 100% self-sufficient today{/if}
            </div>
          </div>
        </section>
        {/if}
        </div><!-- /phone-page flow -->

        <!-- Phone page: Battery — chart + battery detail (battery leads on phones) -->
        <div class="phone-page" data-phone-page="battery" class:active={phonePage === 'battery'}>
        <!-- Chart + battery ring -->
        <section class="grid-2">
          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Power</h2></div>
              <div class="right">
                {#if isMockupLayout}
                  <div class="seg" role="group" aria-label="Chart range">
                    <button class:active={overviewRange === '24h'} onclick={() => loadOverviewRange('24h')}>24 h</button>
                    <button class:active={overviewRange === '7d'} onclick={() => loadOverviewRange('7d')}>7 days</button>
                  </div>
                {:else}
                  <div class="btn-group">
                    {#each [1, 6, 12, 24] as h}
                      <button class="btn sm" class:primary={historyHours === h} onclick={() => loadHistory(h)}>{h}H</button>
                    {/each}
                  </div>
                {/if}
              </div>
            </div>
            {#if UplotChart}<UplotChart points={historyPoints} mode="power" {theme} />{/if}
            <div class="chart-legend">
              <span><span class="lg" style="background:var(--solar);"></span>Solar (kW)</span>
              <span><span class="lg" style="background:var(--text-faint);"></span>Load (kW)</span>
              <span><span class="lg" style="background:var(--battery);"></span>Battery SoC (%)</span>
              {#if peakSolar}<span style="margin-left:auto;" class="mono">Peak solar {peakSolar.kw} kW</span>{/if}
            </div>
          </div>

          <div class="panel" id="batteryCard">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Battery bank</h2></div>
              <div class="right"><span class="chip ok">Healthy</span></div>
            </div>
            <div class="batt-body">
              <div class="ring" aria-label="Battery state of charge {snap.totals.battery_soc_pct.toFixed(0)} percent">
                <svg width="128" height="128" viewBox="0 0 128 128">
                  <circle cx="64" cy="64" r="54" fill="none" stroke="var(--surface-elevated)" stroke-width="11" />
                  <circle
                    cx="64" cy="64" r="54" fill="none" stroke="var(--battery)" stroke-width="11"
                    stroke-linecap="round" stroke-dasharray={ringCircumference} stroke-dashoffset={ringOffset}
                    style="transform: rotate(-90deg); transform-origin: center;"
                  />
                </svg>
                <div class="center">
                  <div class="pct mono">{snap.totals.battery_soc_pct.toFixed(0)}%</div>
                  <div class="cap">{battState}</div>
                </div>
              </div>
              <div class="batt-stats">
                <div class="stat"><div class="l">Voltage</div><div class="v mono">{snap.totals.battery_voltage_v.toFixed(1)} <small>V</small></div></div>
                <div class="stat"><div class="l">Current</div><div class="v mono">{snap.totals.battery_current_a >= 0 ? '+' : ''}{snap.totals.battery_current_a.toFixed(1)} <small>A</small></div></div>
                <div class="stat"><div class="l">Cell spread</div><div class="v mono">{snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : '—'}</div></div>
                <div class="stat"><div class="l">Temp</div><div class="v mono">{snap.battery_bank.max_temp_c.toFixed(1)} <small>°C</small></div></div>
                <div class="stat"><div class="l">Cycles</div><div class="v mono">{snap.battery_bank.packs.length ? Math.max(...snap.battery_bank.packs.map((p) => p.cycles)) : '—'}</div></div>
                <div class="stat"><div class="l">Health (SoH)</div><div class="v mono">{snap.battery_bank.soh_pct.toFixed(0)}<small>%</small></div></div>
              </div>
            </div>
            <div class="batt-bar"><i style="width:{snap.totals.battery_soc_pct}%;"></i></div>
            <div class="batt-foot">
              <span>{packCount} packs · CAN BMS{offgrid?.parallel_stack.shunt.online ? ' · shunt-verified' : ''}</span>
              <span class="mono">{bankCapacityKwh.toFixed(1)} kWh nominal</span>
            </div>
          </div>
        </section>
        </div><!-- /phone-page battery -->

        <!-- Phone page: System — inverter / generator / load-shed cards -->
        <div class="phone-page" data-phone-page="system" class:active={phonePage === 'system'}>
        <!-- Inverter / generator / load-shed summary cards -->
        <section class="grid-3">
          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Inverter</h3>
                <div class="sub">{primaryInv?.model ?? 'RX-12K'} · {primaryInv?.transport_mode ?? '—'}</div>
              </div>
              <span class="chip {primaryInv?.online ? 'ok' : 'bad'}">{primaryInv?.online ? 'Running' : 'Offline'}</span>
            </div>
            {#if primaryInv}
              <div class="big mono">
                {fmtWatts(primaryInv.load_power_w)} <small>AC out · {primaryInv.grid_voltage_l1_l2_v.toFixed(1)} V · {primaryInv.grid_frequency_hz.toFixed(1)} Hz</small>
              </div>
              <div class="rows">
                <div class="r"><span>PV1 / PV2</span><b class="mono">{primaryInv.mppts[0] ? `${primaryInv.mppts[0].voltage_v.toFixed(0)} V` : '—'} · {primaryInv.mppts[1] ? `${primaryInv.mppts[1].voltage_v.toFixed(0)} V` : '—'}</b></div>
                <div class="r"><span>Internal temp</span><b class="mono">{primaryInv.inverter_temp_c.toFixed(1)} °C</b></div>
                <div class="r"><span>Mode</span><b>{primaryInv.device_mode}</b></div>
              </div>
            {/if}
          </article>

          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 22h18M5 22V10l7-6 7 6v12" /><path d="M12 8v4l2.5 2.5" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Generator · AGS</h3>
                <div class="sub">{config?.offgrid.ags.rated_kw ?? '—'} kW · dry-contact start</div>
              </div>
              {#if fuelPct !== null && fuelPct < 25}
                <span class="chip warn">Fuel {fuelPct.toFixed(0)}%</span>
              {:else}
                <span class="chip off">{offgrid?.ags.state ?? '—'}</span>
              {/if}
            </div>
            <div class="big mono">
              {offgrid ? (offgrid.ags.state === 'running' ? 'Running' : 'Standby') : '—'}
              <small> · auto-start {offgrid?.ags.enabled ? 'armed' : 'off'}</small>
            </div>
            <div class="rows">
              <div class="r">
                <span>Start at</span>
                <b class="mono">
                  {#if config}{config.offgrid.ags.start_soc_pct}% SoC or &lt; {config.offgrid.ags.start_voltage_v} V{:else}—{/if}
                </b>
              </div>
              <div class="r"><span>Last exercise</span><b>{offgrid?.ags.stats.last_exercise_utc ? new Date(offgrid.ags.stats.last_exercise_utc).toLocaleDateString() : '—'}</b></div>
              <div class="r"><span>Total hours</span><b class="mono">{offgrid ? `${offgrid.ags.stats.total_runtime_hours.toFixed(0)} h` : '—'}</b></div>
            </div>
          </article>

          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 8h10M18 8h2M4 16h2M10 16h10" /><circle cx="16" cy="8" r="2.2" /><circle cx="8" cy="16" r="2.2" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Load shedding</h3>
                <div class="sub">Sheds in order when SoC falls</div>
              </div>
            </div>
            {#if offgrid}
              {#each offgrid.loads.tiers as tier}
                <div class="toggle-row">
                  <span class="tx">
                    <b>{tier.name}</b>
                    <span>Shed below {tier.shed_below_soc_pct}% · {tier.shed ? 'currently shed' : 'currently on'}</span>
                  </span>
                  <button
                    class="btn sm"
                    onclick={() => handleLoadOverride('shed', tier.id, tier.shed ? 'restore' : 'shed')}
                  >
                    {tier.shed ? 'Restore' : 'Shed'}
                  </button>
                </div>
              {/each}
              {#each offgrid.loads.dump_loads as dump}
                <div class="toggle-row">
                  <span class="tx">
                    <b>{dump.name}</b>
                    <span>Solar-surplus only · {dump.active ? 'active' : 'paused'}</span>
                  </span>
                  <button
                    class="btn sm"
                    onclick={() => handleLoadOverride('dump', dump.id, dump.active ? 'force_off' : 'force_on')}
                  >
                    {dump.active ? 'Pause' : 'Force on'}
                  </button>
                </div>
              {/each}
              {#if loadOverrideError}<p class="panel-sub" style="color:var(--danger); margin:8px 0 0;">{loadOverrideError}</p>{/if}
            {:else}
              <p class="panel-sub" style="margin:12px 0 0;">Sign in to see load shedding — it needs the off-grid status endpoint.</p>
            {/if}
          </article>
        </section>
        </div><!-- /phone-page system -->

        <!-- Phone page: Log — devices + recent events -->
        <div class="phone-page" data-phone-page="log" class:active={phonePage === 'log'}>
        <!-- Devices + recent events -->
        <section class="grid-2b">
          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Devices</h2></div>
              <div class="right"><button class="btn sm" onclick={() => goView('devices')}>View all</button></div>
            </div>
            <div class="list">
              {#each snap.inverters as inv}
                <button class="item" onclick={() => goView('devices')}>
                  <span class="ic">
                    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
                  </span>
                  <span class="tx"><b>{inv.name}</b><span>{inv.transport_mode}</span></span>
                  <span class="end">
                    <b class="mono" style="color:{inv.online ? 'var(--battery)' : 'var(--danger)'};">{inv.online ? 'Online' : 'Offline'}</b>
                    <span>{inv.poll_latency_ms} ms</span>
                  </span>
                </button>
              {/each}
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="8" width="16" height="9" rx="2" /><path d="M22 11v3M6 11.5v2M9.5 11.5v2" /></svg>
                </span>
                <span class="tx"><b>Battery BMS × {packCount}</b><span>CAN bus · {bankCapacityKwh.toFixed(1)} kWh</span></span>
                <span class="end"><b class="mono" style="color:var(--battery);">Online</b><span>{snap.battery_bank.soc_pct.toFixed(0)}% SoC</span></span>
              </button>
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 3" /></svg>
                </span>
                <span class="tx"><b>SmartShunt 500 A</b><span>VE.Direct · USB serial</span></span>
                <span class="end">
                  <b class="mono" style="color:{offgrid?.parallel_stack.shunt.online ? 'var(--battery)' : 'var(--text-muted)'};">
                    {offgrid?.parallel_stack.shunt.online ? 'Online' : 'Offline'}
                  </b>
                  <span>{offgrid?.parallel_stack.shunt.port ?? '—'}</span>
                </span>
              </button>
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 17h14M6.5 17a4.5 4.5 0 1 1 9 0M12 3v3" /></svg>
                </span>
                <span class="tx"><b>Generator controller</b><span>AGS relay · {config?.offgrid.ags.relay_target ?? '—'}</span></span>
                <span class="end">
                  <b class="mono" style="color:var(--solar);">{offgrid?.ags.state ?? '—'}</b>
                  <span>{offgrid?.ags.enabled ? 'armed' : 'off'}</span>
                </span>
              </button>
            </div>
          </div>

          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Recent events</h2></div>
              <div class="right"><span class="sub">Local log · kept on the Pi</span></div>
            </div>
            <div class="events">
              {#if (alertEvents ?? []).length === 0}
                <p class="panel-sub" style="padding:8px 18px 14px; margin:0;">
                  No alert events recorded yet — the daemon logs alert events here (GET /api/v1/alerts/events).
                </p>
              {:else}
                {#each (alertEvents ?? []).slice(0, 5) as ev}
                  <div class="event">
                    <span class="dot {ev.severity === 'critical' ? 'red' : ev.severity === 'warning' ? 'amber' : ''}"></span>
                    <p>{ev.title} — <span>{ev.message}</span></p>
                    <span class="when mono">{fmtEventTime(ev.timestamp)}</span>
                  </div>
                {/each}
              {/if}
            </div>
          </div>
        </section>
        </div><!-- /phone-page log -->
        <div class="phone-pagenav">
          <button
            class="btn"
            disabled={phonePage === 'flow'}
            onclick={() => setPhonePage(stepPhonePage(phonePage, -1))}
          >
            ← Prev
          </button>
          <span class="pg-lab mono">
            {PHONE_PAGES.indexOf(phonePage) + 1} of 4 · {PHONE_LABELS[phonePage]}
          </span>
          <button
            class="btn"
            disabled={phonePage === 'log'}
            onclick={() => setPhonePage(stepPhonePage(phonePage, 1))}
          >
            Next →
          </button>
        </div>
