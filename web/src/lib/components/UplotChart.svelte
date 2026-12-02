<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import uPlot from 'uplot';
  import type { HistoryPoint } from '../types';

  let {
    points,
    mode = 'power',
    dark = true
  }: {
    points: HistoryPoint[];
    mode?: 'power' | 'battery';
    dark?: boolean;
  } = $props();

  let container: HTMLDivElement;
  let chart: uPlot | null = null;
  let resizeObserver: ResizeObserver | null = null;

  interface RangeStats {
    label: string;
    min: number;
    avg: number;
    max: number;
    kwh?: number;
  }

  let selectionStats = $state<RangeStats[] | null>(null);

  function buildData(pts: HistoryPoint[]): uPlot.AlignedData {
    const ts = pts.map((p) => p.ts);
    if (mode === 'power') {
      return [
        ts,
        pts.map((p) => p.pv_w),
        pts.map((p) => p.load_w),
        pts.map((p) => p.battery_w),
        pts.map((p) => p.grid_w)
      ];
    }
    return [
      ts,
      pts.map((p) => p.soc_pct),
      pts.map((p) => p.battery_v),
      pts.map((p) => p.cell_delta_mv)
    ];
  }

  function computeRangeStats(u: uPlot) {
    const minIdx = u.valToIdx(u.scales.x.min ?? 0);
    const maxIdx = u.valToIdx(u.scales.x.max ?? 0);
    if (maxIdx <= minIdx + 1 || points.length < 2) {
      selectionStats = null;
      return;
    }
    const slice = points.slice(minIdx, maxIdx + 1);
    const spanHrs = (slice[slice.length - 1].ts - slice[0].ts) / 3600;

    const calc = (label: string, vals: number[], isWatts: boolean): RangeStats => {
      let min = Infinity;
      let max = -Infinity;
      let sum = 0;
      for (const v of vals) {
        if (v < min) min = v;
        if (v > max) max = v;
        sum += v;
      }
      const avg = sum / vals.length;
      return {
        label,
        min,
        avg,
        max,
        kwh: isWatts ? (avg * spanHrs) / 1000 : undefined
      };
    };

    if (mode === 'power') {
      selectionStats = [
        calc('Solar PV (W)', slice.map((p) => p.pv_w), true),
        calc('Load (W)', slice.map((p) => p.load_w), true),
        calc('Battery (W)', slice.map((p) => p.battery_w), true),
        calc('Grid (W)', slice.map((p) => p.grid_w), true)
      ];
    } else {
      selectionStats = [
        calc('SOC (%)', slice.map((p) => p.soc_pct), false),
        calc('Voltage (V)', slice.map((p) => p.battery_v), false),
        calc('Cell Δ (mV)', slice.map((p) => p.cell_delta_mv), false)
      ];
    }
  }

  function createChart() {
    if (!container) return;
    if (chart) {
      chart.destroy();
      chart = null;
    }
    const width = Math.max(container.clientWidth, 300);
    const axisColor = dark ? '#9aa3ad' : '#525b65';
    const gridColor = dark ? 'rgba(255,255,255,0.06)' : 'rgba(17,19,21,0.07)';

    const series: uPlot.Series[] =
      mode === 'power'
        ? [
            {},
            { label: 'PV (W)', stroke: '#f59e0b', fill: 'rgba(245,158,11,0.12)', width: 2 },
            { label: 'Load (W)', stroke: '#f97316', width: 2 },
            { label: 'Battery (W)', stroke: '#10b981', width: 2 },
            { label: 'Grid (W)', stroke: '#38bdf8', width: 1.8 }
          ]
        : [
            {},
            { label: 'SOC (%)', stroke: '#10b981', fill: 'rgba(16,185,129,0.12)', width: 2, scale: 'pct' },
            { label: 'Voltage (V)', stroke: '#38bdf8', width: 2, scale: 'v' },
            { label: 'Cell Δ (mV)', stroke: '#f59e0b', width: 1.5, scale: 'mv' }
          ];

    const opts: uPlot.Options = {
      width,
      height: 290,
      series,
      scales:
        mode === 'power'
          ? { x: { time: true } }
          : {
              x: { time: true },
              pct: { range: [0, 100] },
              v: { auto: true },
              mv: { auto: true }
            },
      axes:
        mode === 'power'
          ? [
              { stroke: axisColor, grid: { stroke: gridColor } },
              {
                stroke: axisColor,
                grid: { stroke: gridColor },
                values: (_, vals) => vals.map((v) => (Math.abs(v) >= 1000 ? `${(v / 1000).toFixed(1)}k` : `${v}`))
              }
            ]
          : [
              { stroke: axisColor, grid: { stroke: gridColor } },
              { scale: 'pct', stroke: axisColor, grid: { stroke: gridColor }, values: (_, v) => v.map((n) => `${n}%`) },
              { side: 1, scale: 'v', stroke: axisColor, grid: { show: false }, values: (_, v) => v.map((n) => `${n.toFixed(1)}V`) }
            ],
      cursor: {
        drag: { x: true, y: false, setScale: true }
      },
      hooks: {
        setScale: [(u) => computeRangeStats(u)]
      }
    };

    chart = new uPlot(opts, buildData(points), container);
  }

  function resetZoom() {
    if (!chart || points.length < 2) return;
    chart.setScale('x', { min: points[0].ts, max: points[points.length - 1].ts });
    selectionStats = null;
  }

  onMount(() => {
    createChart();
    resizeObserver = new ResizeObserver(() => {
      if (chart && container) {
        chart.setSize({ width: Math.max(container.clientWidth, 300), height: 290 });
      }
    });
    resizeObserver.observe(container);
  });

  $effect(() => {
    // Re-render when points, mode, or theme changes
    void mode;
    void dark;
    const len = points.length;
    if (chart && len > 0) {
      chart.setData(buildData(points));
    } else if (container && len > 0) {
      createChart();
    }
  });

  onDestroy(() => {
    resizeObserver?.disconnect();
    chart?.destroy();
  });
</script>

<div class="chart-box">
  <div bind:this={container} class="uplot-mount"></div>
  {#if selectionStats}
    <div class="range-bar">
      <div class="range-items">
        {#each selectionStats as s}
          <div class="range-item mono">
            <span class="range-label">{s.label}</span>
            <span>min {s.min.toFixed(0)} · avg {s.avg.toFixed(0)} · max {s.max.toFixed(0)}</span>
            {#if s.kwh !== undefined}
              <span class="range-kwh">{s.kwh.toFixed(2)} kWh</span>
            {/if}
          </div>
        {/each}
      </div>
      <button class="btn sm" onclick={resetZoom}>Reset Zoom</button>
    </div>
  {:else}
    <div class="chart-hint">Drag across the chart to inspect min / avg / max and integrated kWh, then double-click to reset.</div>
  {/if}
</div>

<style>
  .chart-box {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .uplot-mount {
    width: 100%;
    min-height: 290px;
  }
  .chart-hint {
    font-size: 12px;
    color: var(--text-faint);
  }
  .range-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--surface-elevated);
    border: 1px solid var(--border);
  }
  .range-items {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
  }
  .range-item {
    display: flex;
    flex-direction: column;
    font-size: 12px;
  }
  .range-label {
    color: var(--text-muted);
    font-size: 11px;
  }
  .range-kwh {
    color: var(--solar);
    font-weight: 600;
  }
</style>
