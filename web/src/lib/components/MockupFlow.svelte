<script lang="ts">
  import type { SiteSnapshot } from '../types';
  import { fmtWatts } from '../api';

  /**
   * MockupFlow — the GUI mockup's power-flow diagram, reproduced node for
   * node from `opensolarpi-gui-mockup.html`: an HTML/CSS 3×3 grid (solar
   * top-left, battery top-right, inverter hub centre, house bottom-left,
   * generator bottom-right) with SVG wire connectors and a legend, driven
   * by live snapshot data instead of the mockup's simulated readings.
   *
   * Rendered only under the Mockup / Mockup Dark themes (the mockup
   * layout variant). Other themes use the SVG PowerFlow.
   *
   * Wire mapping (live): top wire animates while solar produces, left
   * wire while the house draws, right wire while the battery charges or
   * discharges, bottom wire while the generator runs (idle otherwise).
   */
  let {
    snap,
    genState = null,
    fuelPct = null,
    arrayKwp = null
  }: {
    snap: SiteSnapshot;
    genState?: string | null;
    fuelPct?: number | null;
    /** Total configured array kWp (forecast arrays), for the solar status line. */
    arrayKwp?: number | null;
  } = $props();

  const pvW = $derived(snap.totals.pv_power_w);
  const battW = $derived(snap.totals.battery_power_w);
  const loadW = $derived(snap.totals.load_power_w);
  const soc = $derived(snap.totals.battery_soc_pct);
  const genW = $derived(
    snap.totals.generator_power_w > 0
      ? snap.totals.generator_power_w
      : Math.max(0, ...snap.inverters.map((i) => i.gen_power_w))
  );
  const primaryInv = $derived(
    snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0]
  );
  const stringCount = $derived(primaryInv?.mppts.length ?? 0);

  const pvActive = $derived(pvW > 20);
  const battCharging = $derived(battW > 20);
  const battDischarging = $derived(battW < -20);
  const loadActive = $derived(loadW > 20);
  const genActive = $derived(genW > 20);

  const battState = $derived(
    battCharging ? 'Charging' : battDischarging ? 'Discharging' : 'Idle'
  );
  const genLabel = $derived(
    genState
      ? genState.charAt(0).toUpperCase() + genState.slice(1)
      : genActive
        ? 'Running'
        : 'Standby'
  );
  const gridOffGrid = $derived(primaryInv ? !primaryInv.grid_present : true);
  const flowMode = $derived(
    pvActive && pvW >= loadW
      ? 'Self-consuming'
      : battDischarging
        ? 'Discharging battery'
        : genActive
          ? 'Generator powering loads'
          : 'Idle'
  );

  function kw(w: number): { num: string; unit: string } {
    const abs = Math.abs(w);
    if (abs >= 1000) return { num: (abs / 1000).toFixed(2), unit: 'kW' };
    return { num: String(Math.round(abs)), unit: 'W' };
  }
  const solarKw = $derived(kw(pvW));
  const battKw = $derived(kw(battW));
  const loadKw = $derived(kw(loadW));
  const genKw = $derived(kw(genW));
</script>

<div class="mock-flow-wrap">
  <div class="mock-flow">
    <div class="node solar">
      <div class="ic">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" /></svg>
      </div>
      <div class="nm">Solar array</div>
      <div class="vl mono">{solarKw.num} <small>{solarKw.unit}</small></div>
      <div class="st">
        {#if arrayKwp !== null}{arrayKwp.toFixed(1)} kWp · {/if}{stringCount} strings
      </div>
    </div>
    <svg class="wires" viewBox="0 0 200 44" preserveAspectRatio="none" aria-hidden="true">
      <path d="M4 22 H196" />
      <path class={pvActive ? 'flowline' : 'flowline idle'} d="M4 22 H196" />
    </svg>
    <div class="node batt">
      <div class="ic">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="8" width="16" height="9" rx="2" /><path d="M22 11v3M6 11.5v2M9.5 11.5v2M13 11.5v2" /></svg>
      </div>
      <div class="nm">Battery bank</div>
      <div class="vl mono">{battCharging ? '+' : battDischarging ? '−' : ''}{battKw.num} <small>{battKw.unit}</small></div>
      <div class="st">{battState} · {soc.toFixed(0)}% SoC</div>
    </div>

    <svg class="wires" viewBox="0 0 44 60" preserveAspectRatio="none" style="height:52px" aria-hidden="true">
      <path d="M22 4 V56" />
      <path class={loadActive ? 'flowline' : 'flowline idle'} d="M22 4 V56" />
    </svg>
    <div class="node hub">
      <div class="ic">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
      </div>
      <div class="nm">Inverter · {primaryInv?.model ?? 'RX-12K'}</div>
      <div class="vl mono" style="font-size:14px">{fmtWatts(loadW)} <small>AC out</small></div>
    </div>
    <svg class="wires" viewBox="0 0 44 60" preserveAspectRatio="none" style="height:52px" aria-hidden="true">
      <path d="M22 4 V56" />
      <path class={battCharging || battDischarging ? 'flowline g' : 'flowline idle'} d="M22 4 V56" />
    </svg>

    <div class="node">
      <div class="ic">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 10.5L12 3l9 7.5" /><path d="M5 9.5V21h14V9.5" /><path d="M10 21v-6h4v6" /></svg>
      </div>
      <div class="nm">House loads</div>
      <div class="vl mono">{loadKw.num} <small>{loadKw.unit}</small></div>
      <div class="st">Critical panel + main</div>
    </div>
    <svg class="wires" viewBox="0 0 200 44" preserveAspectRatio="none" aria-hidden="true">
      <path d="M4 22 H196" />
      <path class={genActive ? 'flowline' : 'flowline idle'} d="M4 22 H196" />
    </svg>
    <div class="node gen">
      <div class="ic">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 21V8.5L12 4l7 4.5V21" /><path d="M9.5 21v-5h5v5M12 8v3" /></svg>
      </div>
      <div class="nm">Generator</div>
      <div class="vl mono">{genKw.num} <small>{genKw.unit}</small></div>
      <div class="st">{genLabel}{fuelPct !== null ? ` · Fuel ${fuelPct.toFixed(0)}%` : ' · AGS armed'}</div>
    </div>
  </div>
  <div class="flow-legend">
    <span><span class="swatch"></span>Solar producing</span>
    <span><span class="swatch g"></span>Battery charging</span>
    <span><span class="swatch i"></span>Idle connection</span>
  </div>
  <div class="flow-status">
    <span class="flow-chip ok">{flowMode}</span>
    <span class="flow-chip off">Grid: {gridOffGrid ? 'off-grid mode' : 'connected'}</span>
  </div>
</div>

<style>
  .mock-flow-wrap {
    padding: 8px 14px 16px;
  }
  .mock-flow {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    grid-template-rows: auto auto auto;
    align-items: center;
    max-width: 760px;
    margin: 0 auto;
    column-gap: 6px;
  }
  .node {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 2px;
    padding: 10px 6px;
    min-width: 104px;
  }
  .node .ic {
    width: 52px;
    height: 52px;
    border-radius: 15px;
    display: grid;
    place-items: center;
    margin-bottom: 5px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
  }
  .node .ic svg {
    width: 26px;
    height: 26px;
  }
  .node.solar .ic {
    background: var(--solar-soft);
    color: var(--solar);
  }
  .node.batt .ic {
    background: var(--battery-soft);
    color: var(--battery);
  }
  .node.gen .ic {
    background: var(--surface-elevated);
    color: var(--text-muted);
  }
  .node .nm {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-muted);
  }
  .node .vl {
    font-size: 17px;
    font-weight: 600;
    line-height: 1.15;
  }
  .node .vl small {
    font-size: 11.5px;
    color: var(--text-muted);
    font-weight: 500;
  }
  .node .st {
    font-size: 11px;
    color: var(--text-muted);
  }
  .node.hub .ic {
    width: 64px;
    height: 64px;
    border-radius: 18px;
    background: var(--text);
    color: var(--bg);
    border-color: var(--text);
  }
  .node.hub .ic svg {
    width: 31px;
    height: 31px;
  }
  .wires {
    width: 100%;
    height: 44px;
    display: block;
  }
  .wires path {
    fill: none;
    stroke: var(--border-strong);
    stroke-width: 2;
  }
  .wires path.flowline {
    stroke: var(--solar);
    stroke-dasharray: 5 7;
    animation: mockDash 1.1s linear infinite;
  }
  .wires path.flowline.g {
    stroke: var(--battery);
  }
  .wires path.flowline.idle {
    stroke: var(--border-strong);
    stroke-dasharray: 2 6;
    animation: none;
    opacity: 0.7;
  }
  @keyframes mockDash {
    to {
      stroke-dashoffset: -12;
    }
  }
  .flow-legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    justify-content: center;
    padding: 2px 10px 0;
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
    background: var(--solar);
    display: inline-block;
  }
  .swatch.g {
    background: var(--battery);
  }
  .swatch.i {
    background: var(--border-strong);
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
  @media (max-width: 900px) {
    .node {
      min-width: 0;
    }
    .node .vl {
      white-space: nowrap;
      font-size: 15px;
    }
    .node .nm {
      font-size: 11.5px;
    }
    .node .ic {
      width: 46px;
      height: 46px;
      border-radius: 13px;
    }
    .node.hub .ic {
      width: 56px;
      height: 56px;
    }
  }
</style>
