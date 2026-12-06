<script lang="ts" module>
  import type { SiteSnapshot } from '../types';
  import { fmtWatts } from '../api';

  /**
   * WarpCoreFlow — LCARS Warp Core / Main Engineering power-flow layout.
   *
   * ORIGINAL design, inspired only by the general arrangement Kiel asked
   * for (reference: a home-energy LCARS dashboard — sources in a left
   * column, a central core graphic with status lights, loads/grid/battery
   * in a right column, neon conduits between them; and the classic
   * LCARS traits: black background, flat orange/peach/lavender/blue
   * blocks, pill buttons, elbow corners, uppercase labels, segmented
   * status bars, alphanumeric codes). No Star Trek assets, logos, or
   * copied artwork — only that arrangement, drawn with this app's own
   * theme variables.
   *
   * Flow map (all values are live API data, never invented):
   *   SOLAR ARRAY (left) — one row per MPPT string from the primary
   *     inverter (`inverters[].mppts[]`; the RX-12K reports 4) — feeds
   *     right into the central core.
   *   CORE (centre) — the primary inverter (RX-12K by default) as the
   *     distribution bus / "warp core": segmented column filled by live
   *     load %, status lights for solar/battery/grid, DC bus voltage,
   *     inverter temperature, device mode.
   *   GRID / HOME / BATTERY (right) — fed out of the core. Battery is
   *     the RX-LFP48100 bank (pack count + capacity from
   *     `battery_bank`, 10 packs / 51.2 kWh on Kiel's site) with SOC,
   *     a segmented SOC bar, and a CHARGING / DISCHARGING / STANDBY
   *     pill. Flow direction on every conduit follows the sign of the
   *     live power value.
   *
   * Colours come ENTIRELY from the active theme's CSS variables, so
   * this component renders in any theme; the LCARS-only chrome (elbow
   * corners, uppercase treatment) lives in app.css under
   * `[data-theme='lcars']`. Callers render this component only when the
   * LCARS theme is active — the default Professional theme keeps the
   * existing PowerFlow/KioskFlow layouts untouched.
   */

  export interface WarpString {
    label: string;
    powerW: number;
    voltageV: number;
  }

  export interface WarpFlowData {
    pvW: number;
    pvTodayKwh: number | null;
    strings: WarpString[];
    battW: number;
    soc: number;
    battV: number | null;
    battRemainingKwh: number | null;
    battFullKwh: number | null;
    battPacks: number;
    battRuntimeMin: number | null;
    gridW: number;
    gridImpTodayKwh: number | null;
    gridExpTodayKwh: number | null;
    loadW: number;
    loadTodayKwh: number | null;
    smartW: number;
    invName: string;
    invModel: string;
    dcBusV: number | null;
    invTempC: number | null;
    loadPct: number;
    deviceMode: string;
    invOnline: boolean;
    faultCount: number;
    live: boolean;
    ts: number;
  }

  /** Primary inverter: the RX-12K when present, else the first inverter. */
  function primaryInverter(snap: SiteSnapshot) {
    return (
      snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0]
    );
  }

  export function warpFromSnapshot(snap: SiteSnapshot): WarpFlowData {
    const inv = primaryInverter(snap);
    const bank = snap.battery_bank;
    return {
      pvW: snap.totals.pv_power_w,
      pvTodayKwh: snap.totals.pv_energy_today_kwh,
      strings: (inv?.mppts ?? []).slice(0, 4).map((m) => ({
        label: `STR-0${m.index + 1}`,
        powerW: m.power_w,
        voltageV: m.voltage_v
      })),
      battW: snap.totals.battery_power_w,
      soc: snap.totals.battery_soc_pct,
      battV: snap.totals.battery_voltage_v,
      battRemainingKwh: bank.remaining_kwh,
      battFullKwh: bank.full_capacity_kwh,
      battPacks: bank.packs.length,
      battRuntimeMin: bank.estimated_runtime_min,
      gridW: snap.totals.grid_power_w,
      gridImpTodayKwh: snap.totals.grid_import_today_kwh,
      gridExpTodayKwh: snap.totals.grid_export_today_kwh,
      loadW: snap.totals.load_power_w,
      loadTodayKwh: snap.totals.load_energy_today_kwh,
      smartW: snap.totals.smart_load_power_w,
      invName: inv?.model ?? 'RX-12K',
      invModel: inv?.profile_id ?? '',
      dcBusV: inv?.dc_bus_voltage_v ?? null,
      invTempC: inv?.inverter_temp_c ?? null,
      loadPct: inv?.load_percentage ?? 0,
      deviceMode: inv?.device_mode ?? '—',
      invOnline: inv?.online ?? false,
      faultCount: inv?.fault_codes.length ?? 0,
      live: true,
      ts: Date.parse(snap.timestamp)
    };
  }
</script>

<script lang="ts">
  import { fmtDuration } from '../api';

  let { data }: { data: WarpFlowData | null } = $props();

  const pvActive = $derived((data?.pvW ?? 0) > 20);
  const battCharging = $derived((data?.battW ?? 0) > 20);
  const battDischarging = $derived((data?.battW ?? 0) < -20);
  const gridImporting = $derived((data?.gridW ?? 0) > 20);
  const gridExporting = $derived((data?.gridW ?? 0) < -20);
  const loadActive = $derived((data?.loadW ?? 0) > 20);

  const maxStrW = $derived(Math.max(1, ...(data?.strings.map((s) => s.powerW) ?? [0])));
  const coreLit = $derived(Math.round(Math.min(100, Math.max(0, data?.loadPct ?? 0)) / 10));
  const socLit = $derived(Math.round(Math.min(100, Math.max(0, data?.soc ?? 0)) / 10));

  const battPill = $derived(
    battCharging ? 'CHARGING' : battDischarging ? 'DISCHARGING' : 'STANDBY'
  );
  const gridPill = $derived(
    gridImporting ? 'IMPORT' : gridExporting ? 'EXPORT' : 'NORMAL'
  );
  const solarPill = $derived(pvActive ? 'GENERATING' : 'IDLE');
</script>

<div class="warp-stage">
  <svg viewBox="0 0 1000 620" class="warp-svg" aria-hidden="true">
    <!-- guide tracks -->
    <path d="M 264 200 H 320 V 300 H 380" fill="none" stroke="var(--border-strong)" stroke-width="3" />
    <path d="M 620 122 H 736" fill="none" stroke="var(--border-strong)" stroke-width="3" />
    <path d="M 620 260 H 736" fill="none" stroke="var(--border-strong)" stroke-width="3" />
    <path d="M 620 440 H 736" fill="none" stroke="var(--border-strong)" stroke-width="3" />
    <!-- animated flows (direction follows the sign of the live value) -->
    {#if pvActive}<path d="M 264 200 H 320 V 300 H 380" fill="none" stroke="var(--solar)" stroke-width="4" class="flow-line" />{/if}
    {#if gridExporting}<path d="M 620 122 H 736" fill="none" stroke="var(--grid)" stroke-width="4" class="flow-line" />{/if}
    {#if gridImporting}<path d="M 620 122 H 736" fill="none" stroke="var(--grid)" stroke-width="4" class="flow-line-reverse" />{/if}
    {#if loadActive}<path d="M 620 260 H 736" fill="none" stroke="var(--load)" stroke-width="4" class="flow-line" />{/if}
    {#if battCharging}<path d="M 620 440 H 736" fill="none" stroke="var(--battery)" stroke-width="4" class="flow-line" />{/if}
    {#if battDischarging}<path d="M 620 440 H 736" fill="none" stroke="var(--battery)" stroke-width="4" class="flow-line-reverse" />{/if}
  </svg>

  <!-- LEFT: solar array, one row per MPPT string -->
  <div class="warp-panel warp-solar" style="left:2.4%;top:9.7%;width:24%;height:54%;">
    <div class="warp-head">
      <span class="warp-label">SOLAR ARRAY</span>
      <span class="warp-pill" style="--pill:var(--solar)">{solarPill}</span>
    </div>
    <div class="warp-value mono">{data ? fmtWatts(data.pvW) : '—'}</div>
    <div class="warp-meta mono">
      {data?.pvTodayKwh != null ? `${data.pvTodayKwh.toFixed(1)} kWh today` : 'PV total'}
    </div>
    <div class="warp-strings">
      {#if data && data.strings.length > 0}
        {#each data.strings as s}
          <div class="warp-str">
            <span class="mono warp-str-label">{s.label}</span>
            <span class="mono warp-str-val">{fmtWatts(s.powerW)}</span>
            <span class="mono warp-str-volt">{s.voltageV.toFixed(0)} V</span>
            <span class="warp-str-bar"><span style="width:{(s.powerW / maxStrW) * 100}%"></span></span>
          </div>
        {/each}
      {:else}
        <div class="warp-str">
          <span class="mono warp-str-label">STR-01–04</span>
          <span class="mono warp-str-val">—</span>
          <span class="mono warp-str-volt">live link needed</span>
        </div>
      {/if}
    </div>
  </div>

  <!-- CENTRE: the core — primary inverter as distribution bus -->
  <div class="warp-panel warp-core" style="left:38%;top:9.7%;width:24%;height:78%;">
    <div class="warp-head warp-head-center">
      <span class="warp-label">CORE · INVERTER</span>
    </div>
    <div class="warp-core-name mono">{data?.invName ?? 'RX-12K'}</div>
    <div class="warp-lights" aria-hidden="true">
      <span class="warp-light" class:lit={pvActive} style="--dot:var(--solar)" title="Solar"></span>
      <span class="warp-light" class:lit={battCharging || battDischarging} style="--dot:var(--battery)" title="Battery"></span>
      <span class="warp-light" class:lit={gridImporting || gridExporting} style="--dot:var(--grid)" title="Grid"></span>
    </div>
    <div class="warp-segments" aria-hidden="true">
      {#each Array(10) as _, i}
        <span class="warp-seg" class:lit={i < coreLit}></span>
      {/each}
    </div>
    <div class="warp-core-meta mono">
      {#if data}
        <div>{data.invOnline ? data.deviceMode : 'OFFLINE'}</div>
        <div>{data.dcBusV != null ? `DC BUS ${data.dcBusV.toFixed(0)} V` : 'DC BUS —'}</div>
        <div>{data.invTempC != null ? `INV ${data.invTempC.toFixed(1)}°C` : ''}</div>
        {#if data.faultCount > 0}<div class="warp-fault">FAULT ×{data.faultCount}</div>{/if}
      {:else}
        <div>Waiting for telemetry…</div>
      {/if}
    </div>
  </div>

  <!-- RIGHT, top: grid -->
  <div class="warp-panel warp-grid" style="left:73.6%;top:9.7%;width:24%;height:20%;">
    <div class="warp-head">
      <span class="warp-label">GRID</span>
      <span class="warp-pill" style="--pill:var(--grid)">{gridPill}</span>
    </div>
    <div class="warp-value mono">{data ? fmtWatts(Math.abs(data.gridW)) : '—'}</div>
    <div class="warp-meta mono">
      {#if data}Imp {data.gridImpTodayKwh?.toFixed(1) ?? '—'} · Exp {data.gridExpTodayKwh?.toFixed(1) ?? '—'} kWh{:else}Utility{/if}
    </div>
  </div>

  <!-- RIGHT, middle: home load -->
  <div class="warp-panel warp-load" style="left:73.6%;top:32%;width:24%;height:20%;">
    <div class="warp-head">
      <span class="warp-label">HOME LOAD</span>
      <span class="warp-pill" style="--pill:var(--load)">NORMAL</span>
    </div>
    <div class="warp-value mono">{data ? fmtWatts(data.loadW) : '—'}</div>
    <div class="warp-meta mono">
      {#if data}{data.smartW > 10 ? `Smart +${fmtWatts(data.smartW)}` : data.loadTodayKwh != null ? `${data.loadTodayKwh.toFixed(1)} kWh today` : 'Split-phase'}{:else}Split-phase{/if}
    </div>
  </div>

  <!-- RIGHT, bottom: battery bank -->
  <div class="warp-panel warp-battery" style="left:73.6%;top:54.8%;width:24%;height:32.5%;">
    <div class="warp-head">
      <span class="warp-label">BATTERY BANK</span>
      <span class="warp-pill" style="--pill:var(--battery)">{battPill}</span>
    </div>
    <div class="warp-value mono">{data ? `${data.soc.toFixed(0)}%` : '—'}</div>
    <div class="warp-segments warp-soc" aria-hidden="true">
      {#each Array(10) as _, i}
        <span class="warp-seg" class:lit={i < socLit}></span>
      {/each}
    </div>
    <div class="warp-meta mono">
      {#if data}
        {data.battRemainingKwh != null && data.battFullKwh != null
          ? `${data.battRemainingKwh.toFixed(1)} / ${data.battFullKwh.toFixed(1)} kWh`
          : `${fmtWatts(data.battW)} · ${data.battV != null ? `${data.battV.toFixed(1)} V` : ''}`}
        <br />
        {data.battPacks > 0 ? `${data.battPacks} × RX-LFP48100` : 'RX-LFP48100 bank'}
        {data.battRuntimeMin != null ? ` · ${fmtDuration(data.battRuntimeMin)} left` : ''}
      {:else}
        10 × RX-LFP48100
      {/if}
    </div>
  </div>
</div>

<style>
  .warp-stage {
    position: relative;
    width: 100%;
    aspect-ratio: 1000 / 620;
    min-height: 340px;
  }
  .warp-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .warp-panel {
    position: absolute;
    background: var(--surface);
    border: 2px solid var(--border-strong);
    border-radius: var(--radius);
    padding: 10px 12px;
    box-sizing: border-box;
    overflow: hidden;
  }
  .warp-solar { border-color: var(--solar); }
  .warp-grid { border-color: var(--grid); }
  .warp-load { border-color: var(--load); }
  .warp-battery { border-color: var(--battery); }
  .warp-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .warp-head-center { justify-content: center; }
  .warp-label {
    font-size: 12px;
    font-weight: 700;
    letter-spacing: 0.14em;
    color: var(--text-muted);
  }
  .warp-pill {
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.1em;
    color: var(--pill);
    border: 1.5px solid var(--pill);
    border-radius: 999px;
    padding: 2px 8px;
    white-space: nowrap;
  }
  .warp-value {
    font-size: clamp(22px, 3.4vw, 40px);
    font-weight: 700;
    line-height: 1.15;
  }
  .warp-meta {
    font-size: 12px;
    color: var(--text-muted);
    line-height: 1.5;
  }
  .warp-strings {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .warp-str {
    display: grid;
    grid-template-columns: 52px 1fr 52px;
    gap: 2px 6px;
    align-items: baseline;
    font-size: 12px;
  }
  .warp-str-label { color: var(--solar); font-weight: 700; }
  .warp-str-val { color: var(--text); font-weight: 700; text-align: right; }
  .warp-str-volt { color: var(--text-muted); text-align: right; }
  .warp-str-bar {
    grid-column: 1 / -1;
    height: 6px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    border-radius: 3px;
    overflow: hidden;
  }
  .warp-str-bar span {
    display: block;
    height: 100%;
    background: var(--solar);
  }
  .warp-core {
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
  }
  .warp-core-name {
    font-size: clamp(22px, 3vw, 34px);
    font-weight: 700;
    margin-top: 2px;
  }
  .warp-lights {
    display: flex;
    gap: 10px;
    margin: 8px 0 4px;
  }
  .warp-light {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--dot);
    opacity: 0.18;
  }
  .warp-light.lit { opacity: 1; }
  .warp-segments {
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: 56%;
    margin: 6px 0;
    flex: 1;
    min-height: 0;
  }
  .warp-seg {
    flex: 1;
    min-height: 6px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    border-radius: 3px;
  }
  .warp-seg.lit { background: var(--solar); border-color: var(--solar); }
  .warp-soc { flex-direction: row; width: 100%; margin: 8px 0 4px; flex: none; }
  .warp-soc .warp-seg { flex: 1; min-height: 10px; }
  .warp-soc .warp-seg.lit { background: var(--battery); border-color: var(--battery); }
  .warp-core-meta {
    font-size: 12px;
    color: var(--text-muted);
    line-height: 1.6;
  }
  .warp-fault { color: var(--danger); font-weight: 700; }

  /* Phone widths: the three-column warp layout collapses to ~80px
     panels at 360px, clipping every label, pill and value mid-word.
     Stack the five panels in flow order instead (Solar -> Core ->
     Grid -> Load -> Battery); the SVG conduits no longer line up with
     the panels, so they are hidden. Desktop layout is untouched. */
  @media (max-width: 720px) {
    .warp-stage {
      aspect-ratio: auto;
      min-height: 0;
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .warp-svg {
      display: none;
    }
    .warp-panel {
      position: static !important;
      left: auto !important;
      top: auto !important;
      width: 100% !important;
      height: auto !important;
    }
    .warp-segments {
      /* Keep the core's segmented column visible instead of collapsing
         to its 6px segment minimums once the panel height is content-sized. */
      flex: none;
      height: 108px;
      width: 72px;
    }
    .warp-soc {
      width: 100%;
      height: auto;
    }
  }
</style>
