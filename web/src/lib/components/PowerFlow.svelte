<script lang="ts">
  import type { SiteSnapshot } from '../types';
  import { fmtWatts, fmtDuration } from '../api';
  import WarpCoreFlow, { warpFromSnapshot } from './WarpCoreFlow.svelte';

  let {
    snap,
    themeId,
    genState = null,
    fuelPct = null
  }: {
    snap: SiteSnapshot;
    themeId: string;
    /** AGS state from GET /api/v1/offgrid/status, e.g. "standby" / "running". */
    genState?: string | null;
    /** Generator fuel level % from the homestead fuel-tank reading, if any. */
    fuelPct?: number | null;
  } = $props();

  const pvW = $derived(snap.totals.pv_power_w);
  const battW = $derived(snap.totals.battery_power_w);
  const gridW = $derived(snap.totals.grid_power_w);
  const loadW = $derived(snap.totals.load_power_w);
  const smartW = $derived(snap.totals.smart_load_power_w);
  const soc = $derived(snap.totals.battery_soc_pct);
  const genW = $derived(
    snap.totals.generator_power_w > 0
      ? snap.totals.generator_power_w
      : Math.max(0, ...snap.inverters.map((i) => i.gen_power_w))
  );

  // Primary inverter: the RUiXU RX-12K when present, else the first unit.
  // Its model names the centre hub — never an anonymous "BUS".
  const primaryInv = $derived(
    snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0]
  );
  const stringCount = $derived(primaryInv?.mppts.length ?? 0);

  const pvActive = $derived(pvW > 20);
  const battCharging = $derived(battW > 20);
  const battDischarging = $derived(battW < -20);
  const gridImporting = $derived(gridW > 20);
  const gridExporting = $derived(gridW < -20);
  const loadActive = $derived(loadW > 20);
  const genActive = $derived(genW > 20);

  const gridOffGrid = $derived(primaryInv ? primaryInv.grid_present === false : true);
  const flowMode = $derived(
    pvActive && pvW >= loadW
      ? 'Self-consuming'
      : battDischarging
        ? 'Discharging battery'
        : gridImporting
          ? 'Importing from grid'
          : genActive
            ? 'Generator powering loads'
            : 'Idle'
  );
  const genLabel = $derived(
    genState
      ? genState.charAt(0).toUpperCase() + genState.slice(1)
      : genActive
        ? 'Running'
        : 'Standby'
  );
</script>

<div class="flow-wrap">
  {#if themeId === 'lcars'}
    <!-- LCARS theme only: Warp Core layout. Every other theme keeps the
         classic flow below, so the default Professional theme is untouched. -->
    <WarpCoreFlow data={warpFromSnapshot(snap)} />
  {:else}
  <svg viewBox="0 0 760 340" class="flow-svg" role="img" aria-label="Live Solar Power Flow Diagram">
    <!-- Static guide tracks -->
    <path d="M 170 62 H 300 V 170 H 338" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 170 278 H 300 V 170 H 338" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 422 170 H 460 V 62 H 590" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 422 170 H 590" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />
    <path d="M 422 170 H 460 V 278 H 590" fill="none" stroke="var(--border-strong)" stroke-width="2.5" />

    <!-- Animated Solar -> Inverter -->
    {#if pvActive}
      <path
        d="M 170 62 H 300 V 170 H 338"
        fill="none"
        stroke="var(--solar)"
        stroke-width="3"
        class="flow-line"
      />
    {/if}

    <!-- Animated Battery <-> Inverter -->
    {#if battCharging || battDischarging}
      <path
        d="M 338 170 H 300 V 278 H 170"
        fill="none"
        stroke="var(--battery)"
        stroke-width="3"
        class={battCharging ? 'flow-line' : 'flow-line-reverse'}
      />
    {/if}

    <!-- Animated Grid <-> Inverter -->
    {#if gridImporting || gridExporting}
      <path
        d="M 422 170 H 460 V 62 H 590"
        fill="none"
        stroke="var(--grid)"
        stroke-width="3"
        class={gridExporting ? 'flow-line' : 'flow-line-reverse'}
      />
    {/if}

    <!-- Animated Inverter -> Home Load -->
    {#if loadActive}
      <path
        d="M 422 170 H 590"
        fill="none"
        stroke="var(--load)"
        stroke-width="3"
        class="flow-line"
      />
    {/if}

    <!-- Animated Generator -> Inverter -->
    {#if genActive}
      <path
        d="M 590 278 H 460 V 170 H 422"
        fill="none"
        stroke="var(--solar)"
        stroke-width="3"
        class="flow-line"
      />
    {/if}

    <!-- Node: Solar PV -->
    <g transform="translate(18, 20)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">SOLAR PV</text>
      <text x="14" y="52" fill="var(--solar)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(pvW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        {snap.totals.pv_energy_today_kwh.toFixed(2)} kWh · {stringCount} str
      </text>
    </g>

    <!-- Node: Battery Bank -->
    <g transform="translate(18, 236)">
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

    <!-- Center Node: the real inverter, named by model (default RX-12K) -->
    <g transform="translate(338, 126)">
      <rect width="84" height="88" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text
        x="42" y="28" text-anchor="middle" fill="var(--text)" font-size="11" font-weight="700"
        class="mono" textLength="76" lengthAdjust="spacingAndGlyphs"
      >
        {primaryInv?.model ?? 'RX-12K'}
      </text>
      <text x="42" y="50" text-anchor="middle" fill="var(--text)" font-size="13" font-weight="700" class="mono">
        {primaryInv ? `${primaryInv.grid_voltage_l1_l2_v.toFixed(0)}V` : '240V'}
      </text>
      <text x="42" y="68" text-anchor="middle" fill="var(--text-muted)" font-size="10" class="mono">
        {primaryInv ? `${primaryInv.grid_frequency_hz.toFixed(1)}Hz` : '60Hz'}
      </text>
    </g>

    <!-- Node: Utility Grid -->
    <g transform="translate(590, 20)">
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
    <g transform="translate(590, 128)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">HOME LOAD</text>
      <text x="14" y="52" fill="var(--load)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(loadW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        {smartW > 10 ? `Smart +${fmtWatts(smartW)}` : `Today ${snap.totals.load_energy_today_kwh.toFixed(2)} kWh`}
      </text>
    </g>

    <!-- Node: Generator (5th node) -->
    <g transform="translate(590, 236)">
      <rect width="152" height="84" rx="10" fill="var(--surface-elevated)" stroke="var(--border-strong)" />
      <text x="14" y="24" fill="var(--text-muted)" font-size="11" font-weight="600">GENERATOR</text>
      <text x="14" y="52" fill="var(--solar)" font-size="20" font-weight="700" class="mono">
        {fmtWatts(genW)}
      </text>
      <text x="14" y="72" fill="var(--text-muted)" font-size="11" class="mono">
        {genLabel}{fuelPct !== null ? ` · Fuel ${fuelPct.toFixed(0)}%` : ' · AGS armed'}
      </text>
    </g>
  </svg>

  <!-- Flow legend + status line (mockup: "Self-consuming / Grid: off-grid mode") -->
  <div class="flow-legend" aria-hidden="true">
    <span><i class="swatch" style="background:var(--solar);"></i>Solar producing</span>
    <span><i class="swatch" style="background:var(--battery);"></i>Battery charging</span>
    <span><i class="swatch" style="background:var(--border-strong);"></i>Idle connection</span>
  </div>
  <div class="flow-status">
    <span class="flow-chip ok">{flowMode}</span>
    <span class="flow-chip off">Grid: {gridOffGrid ? 'off-grid mode' : 'connected'}</span>
  </div>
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
  .flow-legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    justify-content: center;
    padding: 6px 10px 0;
    font-size: 12px;
    color: var(--text-muted);
  }
  .flow-legend span {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .swatch {
    width: 16px;
    height: 3px;
    border-radius: 2px;
    display: inline-block;
  }
  .flow-status {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    justify-content: center;
    padding: 8px 10px 2px;
  }
  .flow-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    font-weight: 700;
    padding: 3px 8px;
    border-radius: 99px;
    line-height: 1.5;
  }
  .flow-chip.ok {
    background: var(--battery-soft);
    color: var(--battery);
  }
  .flow-chip.off {
    background: var(--surface-elevated);
    color: var(--text-muted);
  }
</style>
