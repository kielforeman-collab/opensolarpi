<script lang="ts">
  import { onMount } from 'svelte';
  import { downloadAuthenticatedFile } from '../connection';
  import { fetchForecast, refreshForecast, resampleTotals, saveConfig } from '../api';
  import type { AppConfig, ForecastReport, TotalsResponse } from '../types';

  interface Props {
    totals: TotalsResponse | null;
    config: AppConfig | null;
    onTotalsRefresh: () => Promise<void>;
    onConfigUpdated: (cfg: AppConfig) => void;
  }

  let { totals, config, onTotalsRefresh, onConfigUpdated }: Props = $props();

  let forecast = $state<ForecastReport | null>(null);
  let viewGranularity = $state<'daily' | 'weekly' | 'monthly'>('daily');
  let forecastLoading = $state(false);
  let resampleMsg = $state<string | null>(null);
  let showForecastEditor = $state(false);

  async function loadPhase2Analytics() {
    forecast = await fetchForecast().catch(() => null);
  }

  async function handleRefreshForecast() {
    forecastLoading = true;
    try {
      forecast = await refreshForecast();
    } finally {
      forecastLoading = false;
    }
  }

  async function handleSaveForecastConfig() {
    if (!config) return;
    const saved = await saveConfig(config);
    onConfigUpdated(saved);
    showForecastEditor = false;
    await handleRefreshForecast();
  }

  async function handleResample() {
    resampleMsg = 'Resampling daily totals from stored telemetry...';
    try {
      const res = await resampleTotals();
      await onTotalsRefresh();
      resampleMsg = `Resampled ${res.samples_processed} telemetry samples across ${res.days_updated} day(s) using the active grid-tied tariff.`;
      setTimeout(() => (resampleMsg = null), 5000);
    } catch (e: any) {
      resampleMsg = `Resample failed: ${e?.message}`;
    }
  }




  const maxDailyKwh = $derived(
    totals ? Math.max(10, ...totals.days.map((d) => Math.max(d.pv_kwh, d.load_kwh))) : 60
  );

  const maxForecastKw = $derived(
    forecast ? Math.max(2, ...forecast.hours.map((h) => h.expected_kw)) : 10
  );

  const mtdDeltaPct = $derived.by(() => {
    if (!totals || totals.prev_mtd.pv_kwh <= 0.01) return null;
    return (((totals.mtd.pv_kwh - totals.prev_mtd.pv_kwh) / totals.prev_mtd.pv_kwh) * 100).toFixed(1);
  });

  onMount(() => {
    loadPhase2Analytics();
  });
</script>

<!-- Per-MPPT Solar PV Forecast Panel -->
{#if forecast}
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Solar PV Forecast (Open-Meteo / Solcast Per-MPPT)</h2>
        <div class="panel-sub">
          {forecast.total_array_kwp.toFixed(1)} kWp configured · Provider: <span class="mono">{forecast.provider_used}</span>
          {#if forecast.note} · {forecast.note}{/if}
        </div>
      </div>
      <div style="display:flex; gap:8px; flex-wrap:wrap;">
        <button class="btn sm" onclick={() => (showForecastEditor = !showForecastEditor)}>
          {showForecastEditor ? 'Hide Array Config' : 'Configure Arrays'}
        </button>
        <button class="btn sm primary" onclick={handleRefreshForecast} disabled={forecastLoading}>
          {forecastLoading ? 'Refreshing...' : 'Refresh Forecast'}
        </button>
      </div>
    </div>

    <div class="kpi-grid" style="margin-bottom:14px;">
      <div class="kpi">
        <div class="kpi-label"><span>Remaining Today</span></div>
        <div class="kpi-value mono c-solar">{forecast.remaining_today_kwh.toFixed(1)} kWh</div>
      </div>
      <div class="kpi">
        <div class="kpi-label"><span>Today Total Est.</span></div>
        <div class="kpi-value mono">{forecast.today_total_kwh.toFixed(1)} kWh</div>
      </div>
      <div class="kpi">
        <div class="kpi-label"><span>Peak PV Today</span></div>
        <div class="kpi-value mono c-solar">{forecast.peak_kw_today.toFixed(2)} kW</div>
      </div>
      <div class="kpi">
        <div class="kpi-label"><span>Tomorrow Est.</span></div>
        <div class="kpi-value mono c-battery">{forecast.tomorrow_total_kwh.toFixed(1)} kWh</div>
      </div>
    </div>

    <!-- 48-hour forecast bar strip -->
    <div class="forecast-bars">
      {#each forecast.hours as h}
        <div class="fc-col" title="{h.local_hour}: {h.expected_kw.toFixed(2)} kW ({h.irradiance_w_m2} W/m², {h.cloud_cover_pct}% cloud)">
          <div
            class="fc-bar"
            style="height:{Math.max(2, (h.expected_kw / maxForecastKw) * 96)}px; opacity:{h.expected_kw > 0.05 ? 0.95 : 0.2};"
          ></div>
          {#if h.local_hour.endsWith('06:00') || h.local_hour.endsWith('12:00') || h.local_hour.endsWith('18:00') || h.local_hour.endsWith('00:00')}
            <span class="mono fc-lbl">{h.local_hour.slice(6, 8)}h</span>
          {:else}
            <span class="fc-lbl">&nbsp;</span>
          {/if}
        </div>
      {/each}
    </div>

    {#if showForecastEditor && config}
      <div class="editor-box">
        <div class="field-grid" style="margin-bottom:12px;">
          <div class="field">
            <label for="fc-prov">Forecast Provider</label>
            <select id="fc-prov" class="select" bind:value={config.forecast.provider}>
              <option value="open_meteo">Open-Meteo (Free, No API Key)</option>
              <option value="solcast">Solcast Rooftop API</option>
              <option value="clear_sky_offline">Offline Clear-Sky Geometry</option>
            </select>
          </div>
          <div class="field">
            <label for="fc-lat">Latitude</label>
            <input id="fc-lat" class="input mono" type="number" step="0.001" bind:value={config.forecast.latitude} />
          </div>
          <div class="field">
            <label for="fc-lon">Longitude</label>
            <input id="fc-lon" class="input mono" type="number" step="0.001" bind:value={config.forecast.longitude} />
          </div>
          {#if config.forecast.provider === 'solcast'}
            <div class="field">
              <label for="fc-skey">Solcast API Key</label>
              <input id="fc-skey" class="input mono" bind:value={config.forecast.solcast_api_key} />
            </div>
            <div class="field">
              <label for="fc-sres">Solcast Site Resource ID</label>
              <input id="fc-sres" class="input mono" bind:value={config.forecast.solcast_resource_id} />
            </div>
          {/if}
        </div>
        <div class="table-wrap" style="margin-bottom:10px;">
          <table>
            <thead>
              <tr>
                <th>MPPT Array Name</th>
                <th>Capacity (kWp)</th>
                <th>Tilt (°)</th>
                <th>Azimuth (° 180=S)</th>
                <th>Efficiency</th>
              </tr>
            </thead>
            <tbody>
              {#each config.forecast.arrays as arr}
                <tr>
                  <td><input class="input" bind:value={arr.name} /></td>
                  <td><input class="input mono" style="width:80px;" type="number" step="0.1" bind:value={arr.kwp} /></td>
                  <td><input class="input mono" style="width:70px;" type="number" bind:value={arr.tilt_deg} /></td>
                  <td><input class="input mono" style="width:80px;" type="number" bind:value={arr.azimuth_deg} /></td>
                  <td><input class="input mono" style="width:75px;" type="number" step="0.01" bind:value={arr.efficiency} /></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <button class="btn sm primary" onclick={handleSaveForecastConfig}>Save & Recalculate Forecast</button>
      </div>
    {/if}
  </section>
{/if}

{#if totals}
  <!-- MTD / YTD / 30d Financial & Energy Comparison KPIs -->
  <section class="kpi-grid">
    <div class="kpi">
      <div class="kpi-label"><span>PV Generated (30d)</span><span>{totals.summary_30d.days_count}d</span></div>
      <div class="kpi-value mono c-solar">{totals.summary_30d.pv_kwh.toFixed(1)} kWh</div>
      <div class="kpi-meta mono">YTD: {totals.ytd.pv_kwh.toFixed(1)} kWh</div>
    </div>
    <div class="kpi">
      <div class="kpi-label"><span>Month-to-Date PV</span><span>vs Prev MTD</span></div>
      <div class="kpi-value mono c-solar">{totals.mtd.pv_kwh.toFixed(1)} kWh</div>
      <div class="kpi-meta mono">
        Prev MTD: {totals.prev_mtd.pv_kwh.toFixed(1)} kWh {mtdDeltaPct !== null ? `(${Number(mtdDeltaPct) >= 0 ? '+' : ''}${mtdDeltaPct}%)` : ''}
      </div>
    </div>
    <div class="kpi">
      <div class="kpi-label"><span>Self-Sufficiency (30d)</span><span>Load {totals.summary_30d.load_kwh.toFixed(0)} kWh</span></div>
      <div class="kpi-value mono c-battery">{totals.summary_30d.self_sufficiency_pct.toFixed(1)}%</div>
      <div class="kpi-meta mono">Imp {totals.summary_30d.grid_import_kwh.toFixed(1)} · Exp {totals.summary_30d.grid_export_kwh.toFixed(1)} kWh</div>
    </div>
    <div class="kpi">
      <div class="kpi-label"><span>Est. Net Bill / Savings (30d)</span></div>
      <div class="kpi-value mono c-battery">${totals.summary_30d.estimated_savings_usd.toFixed(2)}</div>
      <div class="kpi-meta mono">
        Est. Bill: ${totals.summary_30d.estimated_net_bill_usd.toFixed(2)} (incl. ${totals.summary_30d.fixed_meter_charges_usd.toFixed(2)} meter)
      </div>
    </div>
  </section>

  <!-- Totals Chart & Action Bar -->
  <section class="panel">
    <div class="panel-header">
      <div>
        <h2 class="panel-title">Energy Totals & Utility Comparison</h2>
        <div class="panel-sub">{config?.tariff.plan_name ?? 'Grid-Tied Tariff'}</div>
      </div>
      <div style="display:flex; gap:8px; flex-wrap:wrap;">
        <div class="btn-group">
          <button class="btn sm" class:primary={viewGranularity === 'daily'} onclick={() => (viewGranularity = 'daily')}>Daily</button>
          <button class="btn sm" class:primary={viewGranularity === 'weekly'} onclick={() => (viewGranularity = 'weekly')}>Weekly</button>
          <button class="btn sm" class:primary={viewGranularity === 'monthly'} onclick={() => (viewGranularity = 'monthly')}>Monthly</button>
        </div>
        <span class="kpi-meta">Tariff editing: Settings → Power → Grid-Tied</span>
        <button class="btn sm" onclick={handleResample}>Resample Totals</button>
        <button class="btn sm" onclick={() => downloadAuthenticatedFile('/api/v1/totals/export.csv', 'opensolarpi-totals.csv')}>Export CSV</button>
      </div>
    </div>

    {#if resampleMsg}
      <div class="kpi-meta mono" style="margin-bottom:10px; color:var(--battery);">{resampleMsg}</div>
    {/if}

    {#if viewGranularity === 'daily'}
      <div class="totals-bars">
        {#each totals.days as d}
          <div class="day-col">
            <div class="day-pair">
              <div
                class="day-bar"
                style="height:{Math.max(4, (d.pv_kwh / maxDailyKwh) * 140)}px; background:var(--solar);"
                title="PV: {d.pv_kwh} kWh"
              ></div>
              <div
                class="day-bar"
                style="height:{Math.max(4, (d.load_kwh / maxDailyKwh) * 140)}px; background:var(--load);"
                title="Load: {d.load_kwh} kWh"
              ></div>
            </div>
            <span class="mono" style="font-size:10px; color:var(--text-muted);">{d.date.slice(5)}</span>
          </div>
        {/each}
      </div>
    {/if}
  </section>

  <!-- Ledger Table (Daily / Weekly / Monthly) -->
  <section class="panel">
    <h3 class="panel-title" style="margin-bottom:12px;">
      {viewGranularity === 'daily' ? 'Daily Energy & Grid Cost Ledger' : viewGranularity === 'weekly' ? 'Weekly Rollup Summary' : 'Monthly Rollup Summary'}
    </h3>
    <div class="table-wrap">
      {#if viewGranularity === 'daily'}
        <table>
          <thead>
            <tr>
              <th>Date</th>
              <th>PV (kWh)</th>
              <th>Load (kWh)</th>
              <th>Grid Import</th>
              <th>Grid Export</th>
              <th>Batt Chg/Dis</th>
              <th>Import Cost</th>
              <th>Est. Savings</th>
            </tr>
          </thead>
          <tbody class="mono">
            {#each [...totals.days].reverse() as d}
              <tr>
                <td>{d.date}</td>
                <td class="c-solar">{d.pv_kwh.toFixed(2)}</td>
                <td class="c-load">{d.load_kwh.toFixed(2)}</td>
                <td class="c-grid">{d.grid_import_kwh.toFixed(2)}</td>
                <td>{d.grid_export_kwh.toFixed(2)}</td>
                <td>{d.battery_charge_kwh.toFixed(1)} / {d.battery_discharge_kwh.toFixed(1)}</td>
                <td>${d.grid_import_cost_usd.toFixed(2)}</td>
                <td class="c-battery">${d.estimated_savings_usd.toFixed(2)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        {@const rows = viewGranularity === 'weekly' ? [...totals.weekly].reverse() : [...totals.monthly].reverse()}
        <table>
          <thead>
            <tr>
              <th>Period</th>
              <th>Days</th>
              <th>PV (kWh)</th>
              <th>Load (kWh)</th>
              <th>Grid Imp / Exp</th>
              <th>Self-Suff %</th>
              <th>Est. Net Bill</th>
              <th>Est. Savings</th>
            </tr>
          </thead>
          <tbody class="mono">
            {#each rows as r}
              <tr>
                <td>{r.label}</td>
                <td>{r.days_count}</td>
                <td class="c-solar">{r.pv_kwh.toFixed(1)}</td>
                <td class="c-load">{r.load_kwh.toFixed(1)}</td>
                <td class="c-grid">{r.grid_import_kwh.toFixed(1)} / {r.grid_export_kwh.toFixed(1)}</td>
                <td>{r.self_sufficiency_pct.toFixed(1)}%</td>
                <td>${r.estimated_net_bill_usd.toFixed(2)}</td>
                <td class="c-battery">${r.estimated_savings_usd.toFixed(2)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  </section>
{/if}

<style>
  .forecast-bars {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 120px;
    padding: 8px 4px 0;
    /* 48 hourly columns must fit the panel — no horizontal scroll. */
    overflow: hidden;
  }
  .fc-col {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
  }
  .fc-bar {
    width: 100%;
    max-width: 16px;
    border-radius: 3px 3px 0 0;
    background: var(--solar);
  }
  .fc-lbl {
    font-size: 9px;
    color: var(--text-muted);
    line-height: 1;
  }
  .editor-box {
    margin-top: 14px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 14px;
  }
  .totals-bars {
    display: flex;
    align-items: flex-end;
    gap: 10px;
    overflow: hidden;
    padding: 12px 4px 4px;
    min-height: 175px;
  }
  .day-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    flex: 1 1 0;
    min-width: 0;
  }
  .day-pair {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: 145px;
  }
  .day-bar {
    width: 11px;
    border-radius: 3px 3px 0 0;
  }

  /* Phone widths: 30 paired day-columns at 34px min-width show only
     ~6 days before the strip's horizontal scroll. Narrow the columns
     and show a date label only every 5th day so ~12 days are visible;
     the strip stays swipeable for the rest. */
  @media (max-width: 720px) {
    .forecast-bars {
      gap: 1px;
      padding: 8px 0 0;
    }
    .fc-lbl {
      font-size: 8px;
    }
    .totals-bars {
      gap: 2px;
      padding: 12px 0 4px;
    }
    .day-col {
      min-width: 0;
    }
    .day-pair {
      gap: 1px;
      height: 120px;
    }
    .day-bar {
      width: 3px;
    }
    .totals-bars .day-col > .mono {
      display: none;
    }
    .totals-bars .day-col:nth-child(5n) > .mono {
      display: block;
      /* "11-10" is wider than the 22px column; keep it on one line
         (centred, spilling into the gaps — neighbours are hidden). */
      white-space: nowrap;
    }
  }
</style>
