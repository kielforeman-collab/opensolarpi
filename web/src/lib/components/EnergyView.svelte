<script lang="ts">
  import UplotChart from './UplotChart.svelte';
  import TotalsAndForecast from './TotalsAndForecast.svelte';
  import { downloadAuthenticatedFile } from '../connection';
  import type {
    AppConfig,
    HistoryPoint,
    SiteSnapshot,
    TotalsResponse
  } from '../types';
  import type { ThemePlugin } from '../themes';

  /**
   * Energy view — the mockup's single Energy page: period KPIs → last-7-days
   * solar-vs-use bars → "where today's solar went" + top loads → the
   * app's uPlot history charts → forecast + totals ledger (kept).
   *
   * Derived figures come only from endpoints the daemon already exposes
   * (today totals, daily totals, history). Two mockup rows cannot be
   * derived and say so honestly instead of inventing data:
   * - "System losses" — no separate losses meter; shown as not metered.
   * - "Top loads today" — no per-load energy endpoint; shown as not
   *   yet tracked.
   * - "Lifetime" — no lifetime total endpoint; the 4th KPI is year-to-date.
   */
  let {
    snap,
    totals,
    config,
    historyPoints,
    historyHours,
    theme,
    onLoadHistory,
    onTotalsRefresh,
    onConfigUpdated
  }: {
    snap: SiteSnapshot | null;
    totals: TotalsResponse | null;
    config: AppConfig | null;
    historyPoints: HistoryPoint[];
    historyHours: number;
    theme: ThemePlugin;
    onLoadHistory: (hours: number) => void;
    onTotalsRefresh: () => Promise<void>;
    onConfigUpdated: (cfg: AppConfig) => void;
  } = $props();

  const todayStr = $derived.by(() => {
    const n = new Date();
    return `${n.getFullYear()}-${String(n.getMonth() + 1).padStart(2, '0')}-${String(n.getDate()).padStart(2, '0')}`;
  });

  const last7 = $derived(totals ? totals.days.slice(-7) : []);
  const weekPv = $derived(last7.reduce((s, d) => s + d.pv_kwh, 0));
  const weekLoad = $derived(last7.reduce((s, d) => s + d.load_kwh, 0));
  const max7 = $derived(Math.max(10, ...last7.map((d) => Math.max(d.pv_kwh, d.load_kwh))));

  const genDay = $derived(last7.find((d) => d.generator_kwh > 0.01));

  // MTD generator total: the daemon's period summaries carry no generator
  // total (PeriodSummary has no generator_kwh field), so sum it from the
  // daily rows in the current month. Falls back to 0 when there are no rows.
  const mtdGeneratorKwh = $derived.by(() => {
    if (!totals) return 0;
    const prefix = todayStr.slice(0, 7);
    return totals.days
      .filter((d) => d.date.startsWith(prefix))
      .reduce((s, d) => s + (d.generator_kwh ?? 0), 0);
  });

  // "Where today's solar went": house = solar − stored − exported (all
  // from today's totals); losses are not separately metered.
  const solarSplit = $derived.by(() => {
    if (!snap) return null;
    const pv = snap.totals.pv_energy_today_kwh;
    const stored = snap.totals.battery_charge_today_kwh;
    const exported = snap.totals.grid_export_today_kwh;
    const house = Math.max(0, pv - stored - exported);
    return { pv, stored, exported, house };
  });

  function dayLabel(date: string): string {
    if (date === todayStr) return 'Today';
    const d = new Date(`${date}T12:00:00`);
    return d.toLocaleDateString('en-US', { weekday: 'short' });
  }
</script>

<div class="pagehead">
  <div>
    <h1>Energy</h1>
    <p>Production, consumption and where it went — stored locally, downsampled after 30 days</p>
  </div>
  <div style="margin-left:auto">
    <span class="live-pill"><span class="live-dot"></span>LIVE</span>
  </div>
</div>

<!-- Period KPIs (mockup order: Today / Week / Month / Lifetime-as-YTD) -->
<section class="kpi-grid">
  <div class="kpi">
    <div class="kpi-label"><span>Today</span></div>
    <div class="kpi-value mono c-solar">
      {snap ? snap.totals.pv_energy_today_kwh.toFixed(1) : '—'} <small>kWh solar</small>
    </div>
    <div class="kpi-meta">
      {#if snap}
        {snap.totals.load_energy_today_kwh.toFixed(1)} kWh used · {snap.totals.battery_charge_today_kwh.toFixed(1)} kWh stored
      {:else}Waiting for live data…{/if}
    </div>
  </div>
  <div class="kpi">
    <div class="kpi-label"><span>Last 7 days</span></div>
    <div class="kpi-value mono c-solar">{weekPv.toFixed(0)} <small>kWh solar</small></div>
    <div class="kpi-meta">
      {weekLoad.toFixed(0)} kWh used{#if totals} · {totals.summary_30d.self_sufficiency_pct.toFixed(0)}% self-sufficient (30d){/if}
    </div>
  </div>
  <div class="kpi">
    <div class="kpi-label"><span>This month</span></div>
    <div class="kpi-value mono c-solar">
      {totals ? totals.mtd.pv_kwh.toFixed(0) : '—'} <small>kWh solar</small>
    </div>
    <div class="kpi-meta">
      {#if totals}
        Generator ran {mtdGeneratorKwh.toFixed(1)} kWh · {totals.mtd.load_kwh.toFixed(0)} kWh used
      {:else}Waiting for totals…{/if}
    </div>
  </div>
  <div class="kpi">
    <div class="kpi-label"><span>Year to date</span></div>
    <div class="kpi-value mono c-solar">
      {totals ? (totals.ytd.pv_kwh / 1000).toFixed(2) : '—'} <small>MWh</small>
    </div>
    <div class="kpi-meta">
      {#if totals}
        ≈ ${totals.ytd.estimated_savings_usd.toFixed(0)} of grid power avoided · lifetime total isn't exposed by the daemon yet
      {:else}Waiting for totals…{/if}
    </div>
  </div>
</section>

<!-- Last 7 days: solar vs consumption -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Last 7 days</h2>
      <div class="panel-sub">Solar vs consumption (kWh)</div>
    </div>
    <div style="font-size:12px; color:var(--text-muted); display:flex; gap:14px; align-items:center;">
      <span style="display:inline-flex; gap:6px; align-items:center;"><span class="lg" style="background:var(--solar);"></span>Solar</span>
      <span style="display:inline-flex; gap:6px; align-items:center;"><span class="lg" style="background:var(--text-faint);"></span>Used</span>
    </div>
  </div>
  {#if last7.length === 0}
    <p class="panel-sub">No daily totals yet — they accumulate as the daemon records each day.</p>
  {:else}
    <div class="week-bars">
      {#each last7 as d}
        <div class="bar-col">
          <div class="dv mono">{d.pv_kwh.toFixed(1)}</div>
          <div class="bar-stack">
            <div
              class="bar use"
              style="height:{Math.max(6, (d.load_kwh / max7) * 118)}px;"
              title="Used {d.load_kwh.toFixed(1)} kWh"
            ></div>
            <div
              class="bar"
              style="height:{Math.max(6, (d.pv_kwh / max7) * 118)}px; background:{d.generator_kwh > 0.01 ? 'var(--danger)' : 'var(--solar)'};"
              title="Solar {d.pv_kwh.toFixed(1)} kWh"
            ></div>
          </div>
          <div class="dl">{dayLabel(d.date)}</div>
        </div>
      {/each}
    </div>
    <div style="padding:0 4px 4px; font-size:12px; color:var(--text-muted);">
      {#if genDay}
        {dayLabel(genDay.date)} was the only generator day this week — {genDay.generator_kwh.toFixed(1)} kWh from the generator.
      {:else}
        No generator days in the last week.
      {/if}
    </div>
  {/if}
</section>

<!-- Where solar went + top loads -->
<section class="grid-2b">
  <div class="panel">
    <div class="panel-header">
      <div><h2 class="panel-title">Where today's solar went</h2></div>
    </div>
    {#if solarSplit && solarSplit.pv > 0.05}
      <div class="events">
        <div class="event">
          <span class="dot" style="background:var(--solar); box-shadow:0 0 0 3px var(--solar-soft);"></span>
          <p>House loads — <span>direct self-consumption</span></p>
          <span class="when mono">{solarSplit.house.toFixed(1)} kWh · {((solarSplit.house / solarSplit.pv) * 100).toFixed(0)}%</span>
        </div>
        <div class="event">
          <span class="dot"></span>
          <p>Battery charging — <span>net of overnight discharge</span></p>
          <span class="when mono">{solarSplit.stored.toFixed(1)} kWh · {((solarSplit.stored / solarSplit.pv) * 100).toFixed(0)}%</span>
        </div>
        <div class="event">
          <span class="dot" style="background:var(--grid); box-shadow:0 0 0 3px var(--grid-soft);"></span>
          <p>Exported — <span>{solarSplit.exported > 0.05 ? 'to the grid' : 'none, off-grid'}</span></p>
          <span class="when mono">{solarSplit.exported.toFixed(1)} kWh · {((solarSplit.exported / solarSplit.pv) * 100).toFixed(0)}%</span>
        </div>
        <div class="event">
          <span class="dot" style="background:var(--text-faint); box-shadow:0 0 0 3px var(--surface-elevated);"></span>
          <p>System losses — <span>inversion &amp; standby, not separately metered</span></p>
          <span class="when mono">not yet tracked</span>
        </div>
      </div>
    {:else}
      <p class="panel-sub">No solar yet today — the split appears once the array is producing.</p>
    {/if}
  </div>
  <div class="panel">
    <div class="panel-header">
      <div><h2 class="panel-title">Top loads today</h2></div>
    </div>
    <p class="panel-sub" style="margin:0;">
      Not yet tracked — the daemon exposes total home load only, with no
      per-load energy metering. Per-circuit loads would need a smart meter
      or per-load sensors (see Ecosystem &amp; Pi → Smart Meter).
    </p>
  </div>
</section>

<!-- uPlot history charts (kept from the old Charts tab) -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Power Flow History</h2>
      <div class="panel-sub">Native uPlot canvas · Drag any interval for min/avg/max &amp; integrated kWh</div>
    </div>
    <div style="display:flex; gap:8px; flex-wrap:wrap;">
      <div class="btn-group">
        {#each [1, 6, 12, 24] as h}
          <button class="btn sm" class:primary={historyHours === h} onclick={() => onLoadHistory(h)}>
            {h}H
          </button>
        {/each}
      </div>
      <button
        class="btn sm"
        onclick={() => downloadAuthenticatedFile('/api/v1/history/export.csv', 'opensolarpi-history.csv')}
      >
        Export CSV
      </button>
    </div>
  </div>
  <UplotChart points={historyPoints} mode="power" {theme} />
</section>

<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Battery SOC, Pack Voltage &amp; Cell Imbalance</h2>
      <div class="panel-sub">Tracks state of charge (%), DC bus voltage (V), and max cell delta (mV)</div>
    </div>
  </div>
  <UplotChart points={historyPoints} mode="battery" {theme} />
</section>

<!-- Forecast + totals ledger (kept from the old Totals & Forecast tab) -->
<TotalsAndForecast {totals} {config} {onTotalsRefresh} {onConfigUpdated} />

<style>
  .week-bars {
    display: flex;
    align-items: flex-end;
    gap: 10px;
    height: 170px;
    padding: 18px 4px 6px;
  }
  .bar-col {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 7px;
    height: 100%;
    justify-content: flex-end;
  }
  .bar-stack {
    position: relative;
    width: 100%;
    max-width: 52px;
    height: 118px;
    display: flex;
    align-items: flex-end;
    justify-content: center;
  }
  .bar {
    border-radius: 7px 7px 3px 3px;
    min-height: 6px;
    position: relative;
    z-index: 1;
    width: 62%;
  }
  .bar.use {
    background: var(--surface-elevated);
    border: 1px solid var(--border-strong);
    position: absolute;
    inset: auto;
    width: 100%;
    z-index: 0;
  }
  .bar-col .dl {
    font-size: 11px;
    color: var(--text-muted);
    font-weight: 600;
  }
  .bar-col .dv {
    font-size: 11px;
    font-weight: 600;
  }
  .lg {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    display: inline-block;
  }
  .events {
    padding: 8px 18px 14px;
    display: flex;
    flex-direction: column;
  }
  .event {
    display: flex;
    gap: 11px;
    padding: 9px 0;
    border-top: 1px solid var(--border);
    font-size: 13px;
    align-items: flex-start;
  }
  .event:first-child {
    border-top: 0;
  }
  .event .dot {
    margin-top: 6px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--battery);
    flex: 0 0 8px;
    box-shadow: 0 0 0 3px var(--battery-soft);
  }
  .event .when {
    margin-left: auto;
    font-size: 11.5px;
    color: var(--text-muted);
    white-space: nowrap;
    padding-left: 10px;
  }
  .event p {
    margin: 0;
  }
  .event p span {
    color: var(--text-muted);
  }
  .kpi-value small {
    font-size: 14px;
    color: var(--text-muted);
    font-weight: 500;
  }
</style>
