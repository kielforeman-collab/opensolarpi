<script lang="ts">
  import type { SiteSnapshot } from '../types';
  import { fmtDuration, fmtWatts } from '../api';

  /**
   * MockupFlow — the reworked GUI mockup's power-flow schematic, driven
   * by live snapshot data instead of the mockup's simulated readings.
   *
   * Five nodes: Solar (top-left), Inverter hub (centre), Home load
   * (top-right), Generator (bottom-left), Battery bank (bottom, spanning
   * the centre + right columns — SoC% is the single biggest number on
   * the screen, paired with a direction word and a time-to-full
   * estimate, never a bare +/− sign).
   *
   * Each node pairs live kW (large) with today kWh (small, beneath it);
   * every value carries its unit. Flow lines animate by direction and
   * scale in thickness with power; zero flow is dimmed. The generator
   * is a first-class node with its Start/Stop control on the home
   * screen, under the flow.
   *
   * Rendered only under the Mockup / Mockup Dark themes (the mockup
   * layout variant, now the default GUI). Other themes use the SVG
   * PowerFlow.
   */
  let {
    snap,
    genState = null,
    fuelPct = null,
    arrayKwp = null,
    genHours = null,
    agsEnabled = null,
    genBusy = false,
    onGenToggle,
    onHistory,
    onBatteryDetail
  }: {
    snap: SiteSnapshot;
    genState?: string | null;
    fuelPct?: number | null;
    /** Total configured array kWp (forecast arrays), for the solar status line. */
    arrayKwp?: number | null;
    /** Generator total run hours, for the generator node's sub-line. */
    genHours?: number | null;
    /** Whether AGS auto-start is armed (null = unknown). */
    agsEnabled?: boolean | null;
    genBusy?: boolean;
    onGenToggle: () => void;
    onHistory: () => void;
    onBatteryDetail: () => void;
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
  const genRunning = $derived(genState === 'running' || genActive);

  const battWord = $derived(
    battCharging ? 'CHARGING' : battDischarging ? 'DISCHARGING' : 'IDLE'
  );
  const invMode = $derived(
    genActive
      ? 'GENERATOR'
      : pvActive && pvW >= loadW
        ? 'SOLAR / BATTERY'
        : battDischarging
          ? 'BATTERY'
          : 'IDLE'
  );
  const selfSufficient = $derived(
    snap.totals.load_energy_today_kwh > 0.01 &&
      snap.totals.grid_import_today_kwh < 0.05
  );
  const battFoot = $derived.by(() => {
    if (battCharging) {
      const toFullKwh = Math.max(
        0,
        snap.battery_bank.full_capacity_kwh - snap.battery_bank.remaining_kwh
      );
      const mins = Math.round((toFullKwh / (battW / 1000)) * 60);
      return `${snap.battery_bank.remaining_kwh.toFixed(1)} kWh stored · full in ~${fmtDuration(mins)}`;
    }
    return `${snap.battery_bank.remaining_kwh.toFixed(1)} kWh stored · est runtime ${fmtDuration(snap.battery_bank.estimated_runtime_min)}`;
  });

  function kw(w: number): { num: string; unit: string } {
    const abs = Math.abs(w);
    if (abs >= 1000) return { num: (abs / 1000).toFixed(1), unit: 'kW' };
    return { num: String(Math.round(abs)), unit: 'W' };
  }
  const solarKw = $derived(kw(pvW));
  const battKw = $derived(kw(battW));
  const loadKw = $derived(kw(loadW));
  const genKw = $derived(kw(genW));
  // Wire thickness scales with power (Fronius pattern); zero flow dims.
  const wireSolarW = $derived((1.5 + pvW / 1000).toFixed(1));
  const wireHomeW = $derived((1 + loadW / 1000).toFixed(1));
  const wireBattW = $derived((1 + Math.abs(battW) / 1000).toFixed(1));
</script>

<div class="mock-flow-wrap">
  <div class="flow2">
    <!-- Wires: coordinates land in the grid gaps (14 px) between the
         node cards — the cards sit above this SVG (z-index 1), so a
         wire drawn under a card is invisible. Measured live at
         1440 px: column gaps at SVG x 275–286 and 614–625, row gap
         at SVG y 218–237, inverter centre x 450, top-row mid y 121. -->
    <svg class="wires-bg" viewBox="0 0 900 430" preserveAspectRatio="none" aria-hidden="true">
      <path
        d="M274 121 H287"
        fill="none"
        stroke="var(--solar)"
        stroke-width={wireSolarW}
        stroke-dasharray="6 8"
        style={pvActive ? 'animation:dash 1s linear infinite' : 'opacity:.35'}
      />
      <path
        d="M613 121 H626"
        fill="none"
        stroke="var(--grid)"
        stroke-width={wireHomeW}
        stroke-dasharray="6 8"
        style={loadActive ? 'animation:dash 1.4s linear infinite' : 'opacity:.35'}
      />
      <path
        d="M275 237 L286 218"
        fill="none"
        stroke={genRunning ? 'var(--teal, #0f7a74)' : 'var(--border-strong)'}
        stroke-width={genRunning ? '4' : '2'}
        stroke-dasharray={genRunning ? '6 8' : '2 7'}
        style={genRunning ? 'animation:dash 1.2s linear infinite' : 'opacity:.7'}
      />
      <path
        d="M450 210 V242"
        fill="none"
        stroke="var(--battery)"
        stroke-width={wireBattW}
        stroke-dasharray="6 8"
        style={battCharging || battDischarging
          ? 'animation:dash 1.1s linear infinite'
          : 'opacity:.35'}
      />
    </svg>

    <div class="fnode solar">
      <span class="lab">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" /></svg>
        Solar
      </span>
      <span class="big mono">{solarKw.num} <small>{solarKw.unit}</small></span>
      <span class="sub">
        <span class="mono">{snap.totals.pv_energy_today_kwh.toFixed(1)}</span> kWh today{#if arrayKwp !== null} · {arrayKwp.toFixed(1)} kWp{/if}
      </span>
      <span class="sub2">{stringCount} strings</span>
    </div>

    <div class="fnode inverter">
      <span class="lab">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
        Inverter · {primaryInv?.model ?? 'RX-12K'}
      </span>
      <span class="big">{invMode}</span>
      <span class="sub mono">
        Out {primaryInv ? `${primaryInv.grid_voltage_l1_l2_v.toFixed(1)} V · ${primaryInv.grid_frequency_hz.toFixed(1)} Hz` : '—'}{primaryInv ? ` · ${primaryInv.inverter_temp_c.toFixed(0)} °C` : ''}
      </span>
      <span class="sub2">
        {selfSufficient ? '100% self-sufficient today' : `${fmtWatts(loadW)} AC out`}
      </span>
    </div>

    <div class="fnode home">
      <span class="lab">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 10.5L12 3l9 7.5" /><path d="M5 9.5V21h14V9.5" /><path d="M10 21v-6h4v6" /></svg>
        Home load
      </span>
      <span class="big mono">{loadKw.num} <small>{loadKw.unit}</small></span>
      <span class="sub">
        <span class="mono">{snap.totals.load_energy_today_kwh.toFixed(1)}</span> kWh today
      </span>
      <span class="sub2">Critical panel + main</span>
    </div>

    <div class="fnode gen" class:idle={!genRunning}>
      <span class="lab">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 21V8.5L12 4l7 4.5V21" /><path d="M9.5 21v-5h5v5M12 8v3" /></svg>
        Generator
      </span>
      <span class="big">{genRunning ? 'RUNNING' : 'OFF'}</span>
      <span class="sub mono">
        {genKw.num} {genKw.unit} · {genRunning ? 'running' : 'idle'} · {agsEnabled === false ? 'AGS off' : 'AGS armed'}
      </span>
      <span class="sub2">
        {#if genHours !== null}<span class="mono">{genHours.toFixed(0)}</span> h run · {/if}fuel {fuelPct !== null ? `${fuelPct.toFixed(0)}%` : '—'}
      </span>
    </div>

    <button class="fnode batt batt-span" onclick={onBatteryDetail} title="Battery detail">
      <span class="pct mono">{soc.toFixed(0)}<small>%</small></span>
      <span class="binfo">
        <span class="bword">{battWord}</span>
        <span class="bkw mono">
          {battKw.num} <small>{battKw.unit} {battCharging ? 'into the bank' : battDischarging ? 'out of the bank' : ''}</small>
        </span>
        <span class="sub">{battFoot}</span>
      </span>
    </button>
  </div>

  <div class="flow-controls">
    <button class="btn primary" disabled={genBusy} onclick={onGenToggle}>
      {genBusy ? 'Working…' : genRunning ? 'Stop generator' : 'Start generator'}
    </button>
    <button class="btn" onclick={onHistory}>History</button>
    <button class="btn" onclick={onBatteryDetail}>Battery detail</button>
  </div>
</div>

<style>
  .mock-flow-wrap {
    padding: 8px 14px 16px;
  }
  /* Reworked five-node schematic (mockup flow2): solar / inverter /
     home across the top, generator bottom-left, battery spanning the
     bottom centre + right with SoC as the biggest number. */
  .flow2 {
    position: relative;
    display: grid;
    grid-template-columns: 1fr 1.25fr 1fr;
    gap: 14px;
    padding: 18px 16px 8px;
  }
  .flow2 .wires-bg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    z-index: 0;
    pointer-events: none;
  }
  .fnode {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    text-align: left;
    gap: 3px;
    background: var(--surface);
    border: 1.5px solid var(--border-strong);
    border-radius: 14px;
    padding: 14px 16px;
    min-height: 44px;
    width: 100%;
  }
  button.fnode {
    cursor: pointer;
  }
  button.fnode:hover,
  button.fnode:focus-visible {
    border-color: var(--solar);
    outline: none;
  }
  .fnode .lab {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .fnode .lab svg {
    width: 19px;
    height: 19px;
  }
  .fnode .big {
    font-size: 32px;
    font-weight: 600;
    line-height: 1.05;
    letter-spacing: -0.02em;
  }
  .fnode .big small {
    font-size: 15px;
    color: var(--text-muted);
    font-weight: 500;
  }
  .fnode .sub {
    font-size: 14px;
    color: var(--text-muted);
  }
  .fnode .sub2 {
    font-size: 14px;
    color: var(--text-faint);
  }
  .fnode.solar {
    border-color: var(--solar);
  }
  .fnode.solar .lab {
    color: var(--solar);
  }
  .fnode.home {
    border-color: var(--grid);
  }
  .fnode.home .lab {
    color: var(--grid);
  }
  .fnode.gen.idle {
    opacity: 0.82;
  }
  .fnode.inverter {
    align-items: center;
    text-align: center;
    background: var(--surface-elevated);
  }
  .fnode.inverter .big {
    font-size: 21px;
    letter-spacing: 0.02em;
  }
  .fnode.batt.batt-span {
    grid-column: 2 / 4;
  }
  .fnode.batt {
    flex-direction: row;
    align-items: center;
    gap: 18px;
    border-color: var(--battery);
    background: var(--battery-soft);
  }
  .fnode.batt .pct {
    font-size: 64px;
    font-weight: 700;
    line-height: 1;
    letter-spacing: -0.03em;
    color: var(--battery);
  }
  .fnode.batt .pct small {
    font-size: 26px;
    font-weight: 600;
  }
  .fnode.batt .binfo {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .fnode.batt .bword {
    font-size: 15px;
    font-weight: 700;
    letter-spacing: 0.05em;
    color: var(--battery);
  }
  .fnode.batt .bkw {
    font-size: 28px;
    font-weight: 600;
    line-height: 1.1;
  }
  .fnode.batt .bkw small {
    font-size: 14px;
    color: var(--text-muted);
    font-weight: 500;
  }
  .flow-controls {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    padding: 12px 16px 16px;
  }
  .flow-controls .btn {
    min-height: 48px;
    padding: 10px 20px;
    font-size: 14.5px;
    border-radius: 99px;
    flex: 1 1 auto;
  }
  @keyframes dash {
    to {
      stroke-dashoffset: -12;
    }
  }
  @media (min-width: 1500px) {
    .flow2 {
      gap: 22px;
      padding: 24px 22px 10px;
    }
    .fnode.batt .pct {
      font-size: 72px;
    }
    .fnode .big {
      font-size: 36px;
    }
  }
  @media (max-width: 900px) {
    .flow2 {
      grid-template-columns: 1fr;
    }
    .flow2 .wires-bg {
      display: none;
    }
    .fnode.batt.batt-span {
      grid-column: auto;
    }
    .fnode.batt {
      flex-wrap: wrap;
      gap: 10px 16px;
    }
    .fnode.batt .pct {
      font-size: 56px;
    }
    .fnode {
      padding: 14px;
    }
    .fnode .big {
      font-size: 30px;
    }
    .flow-controls {
      flex-direction: column;
    }
    .flow-controls .btn {
      width: 100%;
    }
  }
  @media (max-width: 480px) {
    .fnode.batt .pct {
      font-size: 52px;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .flow2 .wires-bg path {
      animation: none;
    }
  }
</style>
