<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import uPlot from 'uplot';
  import type { HistoryPoint } from '../types';
  import type { ThemePlugin } from '../themes';
  import { darkTheme } from '../themes/dark';

  let {
    points,
    mode = 'power',
    theme = darkTheme
  }: {
    points: HistoryPoint[];
    mode?: 'power' | 'battery';
    theme?: ThemePlugin;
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
    const n = pts.length;
    const ts = new Array<number>(n);
    if (mode === 'power') {
      const pv = new Array<number>(n);
      const load = new Array<number>(n);
      const batt = new Array<number>(n);
      const grid = new Array<number>(n);
      for (let i = 0; i < n; i++) {
        const p = pts[i];
        ts[i] = p.ts;
        pv[i] = p.pv_w;
        load[i] = p.load_w;
        batt[i] = p.battery_w;
        grid[i] = p.grid_w;
      }
      return [ts, pv, load, batt, grid];
    }
    const soc = new Array<number>(n);
    const volts = new Array<number>(n);
    const delta = new Array<number>(n);
    for (let i = 0; i < n; i++) {
      const p = pts[i];
      ts[i] = p.ts;
      soc[i] = p.soc_pct;
      volts[i] = p.battery_v;
      delta[i] = p.cell_delta_mv;
    }
    return [ts, soc, volts, delta];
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
    const width = Math.max(container.clientWidth, 240);
    // Chart colours come from the active theme plugin, so charts follow
    // any theme (including LCARS) instead of a hardcoded dark/light pair.
    const v = theme.vars;
    const axisColor = v['--text-muted'];
    const gridColor = v['--border'];
    const hex = (name: '--solar' | '--battery' | '--load' | '--grid') => v[name];

    const series: uPlot.Series[] =
      mode === 'power'
        ? [
            {},
            { label: 'PV (W)', stroke: hex('--solar'), fill: v['--solar-soft'], width: 2 },
            { label: 'Load (W)', stroke: hex('--load'), width: 2 },
            { label: 'Battery (W)', stroke: hex('--battery'), width: 2 },
            { label: 'Grid (W)', stroke: hex('--grid'), width: 1.8 }
          ]
        : [
            {},
            { label: 'SOC (%)', stroke: hex('--battery'), fill: v['--battery-soft'], width: 2, scale: 'pct' },
            { label: 'Voltage (V)', stroke: hex('--grid'), width: 2, scale: 'v' },
            { label: 'Cell Δ (mV)', stroke: hex('--solar'), width: 1.5, scale: 'mv' }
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
    lastPoints = points;
    lastMode = mode;
  }

  function resetZoom() {
    if (!chart || points.length < 2) return;
    chart.setScale('x', { min: points[0].ts, max: points[points.length - 1].ts });
    selectionStats = null;
  }

  onMount(() => {
    if (!chart) createChart();
    // Start from the width createChart just used, so the observer's
    // initial callback does not fire a redundant setSize.
    let lastWidth = Math.max(container.clientWidth, 240);
    resizeObserver = new ResizeObserver(() => {
      if (chart && container) {
        // Floor guards the hidden-container (0px) mount case; 240px
        // still fits the narrowest supported phone (320px viewport).
        const width = Math.max(container.clientWidth, 240);
        if (width !== lastWidth) {
          lastWidth = width;
          chart.setSize({ width, height: 290 });
        }
      }
    });
    resizeObserver.observe(container);
  });

  // Plain (non-reactive) on purpose: as $state these would re-run
  // the effect below. Initialised to the mount theme/mode so the
  // first effect run is a no-op, not a rebuild.
  // svelte-ignore state_referenced_locally
  let lastThemeId: string | null = theme.id;
  // svelte-ignore state_referenced_locally
  let lastMode: 'power' | 'battery' = mode;
  // Identity of the points array the chart currently shows; history
  // data is replaced wholesale, so identity means "already drawn"
  // and the mount effect need not setData the same array again.
  let lastPoints: HistoryPoint[] | null = null;

  $effect(() => {
    // Re-render when points, mode, or theme changes. A theme/mode
    // change rebuilds the chart (series/axis colours, series set) —
    // including while points is empty, so the next data does not
    // arrive in the old theme.
    const pts = points;
    if (theme.id !== lastThemeId || mode !== lastMode) {
      lastThemeId = theme.id;
      if (container) createChart();
      return;
    }
    if (pts === lastPoints) return;
    if (chart) {
      chart.setData(buildData(pts));
      lastPoints = pts;
    } else if (container) {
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
