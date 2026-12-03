<script lang="ts">
  import type { SiteSnapshot } from '../types';
  import { fmtWatts, fmtDuration } from '../api';
  import WarpCoreFlow, { warpFromSnapshot } from './WarpCoreFlow.svelte';

  let { snap, themeId }: { snap: SiteSnapshot; themeId: string } = $props();

  const pvW = $derived(snap.totals.pv_power_w);
  const battW = $derived(snap.totals.battery_power_w);
  const gridW = $derived(snap.totals.grid_power_w);
  const loadW = $derived(snap.totals.load_power_w);
  const smartW = $derived(snap.totals.smart_load_power_w);
  const soc = $derived(snap.totals.battery_soc_pct);

  const pvActive = $derived(pvW > 20);
  const battCharging = $derived(battW > 20);
  const battDischarging = $derived(battW < -20);
  const gridImporting = $derived(gridW > 20);
  const gridExporting = $derived(gridW < -20);
  const loadActive = $derived(loadW > 20);
</script>

<div class="flow-wrap">
  {#if themeId === 'lcars'}
    <!-- LCARS theme only: Warp Core layout. Every other theme keeps the
         classic flow below, so the default Professional theme is untouched. -->
    <WarpCoreFlow data={warpFromSnapshot(snap)} />
  {:else}
  <svg viewBox="0 0 760 280" class="flow-svg" role="img" aria-label="Live Solar Power Flow Diagram">
    <!-- Static guide tracks -->
    <path d="M 170 68 H 320 V 140 H 345" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 170 212 H 320 V 140 H 345" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 415 140 H 440 V 68 H 590" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 415 140 H 440 V 212 H 590" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />

    <!-- Animated Solar -> Inverter -->
    {#if pvActive}
      <path
        d="M 170 68 H 320 V 140 H 345"
        fill="none"
        stroke="var(--solar)"
        stroke-width="3"
        class="flow-line"
      />
    {/if}

    <!-- Animated Battery <-> Inverter -->
    {#if battCharging || battDischarging}
      <path
        d="M 345 140 H 320 V 212 H 170"
        fill="none"
        stroke="var(--battery)"
        stroke-width="3"
        class={battCharging ? 'flow-line' : 'flow-line-reverse'}
      />
    {/if}

    <!-- Animated Grid <-> Inverter -->
    {#if gridImporting || gridExporting}
      <path
        d="M 415 140 H 440 V 68 H 590"
        fill="none"
        stroke="var(--grid)"
        stroke-width="3"
        class={gridExporting ? 'flow-line' : 'flow-line-reverse'}
      />
    {/if}

    <!-- Animated Inverter -> Home Load -->
    {#if loadActive}
      <path
        d="M 415 140 H 440 V 212 H 590"
        fill="none"
        stroke="var(--load)"
        stroke-width="3"
        class="flow-line"
      />
    {/if}

    <!-- Node: Solar PV -->
    <g transform="translate(18, 26)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">SOLAR PV</text>
      <text x="14" y="52" fill="var(--solar)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(pvW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        Today {snap.totals.pv_energy_today_kwh.toFixed(2)} kWh
      </text>
    </g>

    <!-- Node: Battery Bank -->
    <g transform="translate(18, 170)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">
        BATTERY · {soc.toFixed(1)}%
      </text>
      <text x="14" y="52" fill="var(--battery)" font-size="20" font-weight="700" class="mono">
        {battCharging ? '+' : ''}{fmtWatts(battW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        {snap.totals.battery_voltage_v.toFixed(1)}V · {battCharging ? 'Full' : 'Est'} {fmtDuration(snap.battery_bank.estimated_runtime_min)}
      </text>
    </g>

    <!-- Center Node: Inverter Hub -->
    <g transform="translate(345, 96)">
      <rect width="70" height="88" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="35" y="34" text-anchor="middle" fill="var(--text-muted)" font-size="10" font-weight="600">
        BUS
      </text>
      <text x="35" y="54" text-anchor="middle" fill="var(--text)" font-size="13" font-weight="700" class="mono">
        240V
      </text>
      <text x="35" y="72" text-anchor="middle" fill="var(--text-muted)" font-size="10" class="mono">
        60Hz
      </text>
    </g>

    <!-- Node: Utility Grid -->
    <g transform="translate(590, 26)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">
        {gridExporting ? 'GRID EXPORT' : gridImporting ? 'GRID IMPORT' : 'UTILITY GRID'}
      </text>
      <text x="14" y="52" fill="var(--grid)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(Math.abs(gridW))}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        Imp {snap.totals.grid_import_today_kwh.toFixed(1)} · Exp {snap.totals.grid_export_today_kwh.toFixed(1)}
      </text>
    </g>

    <!-- Node: Home Load -->
    <g transform="translate(590, 170)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">HOME LOAD</text>
      <text x="14" y="52" fill="var(--load)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(loadW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        {smartW > 10 ? `Smart +${fmtWatts(smartW)}` : `Today ${snap.totals.load_energy_today_kwh.toFixed(2)} kWh`}
      </text>
    </g>
  </svg>
  {/if}
</div>

<style>
  .flow-wrap {
    width: 100%;
    overflow-x: auto;
  }
  .flow-svg {
    width: 100%;
    max-width: 760px;
    height: auto;
    display: block;
    margin: 0 auto;
  }
</style>
