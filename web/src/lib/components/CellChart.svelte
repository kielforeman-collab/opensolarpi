<script lang="ts">
  import type { BatteryPackMetrics } from '../types';

  let { pack }: { pack: BatteryPackMetrics } = $props();

  const floorMv = $derived(Math.max(2800, pack.cell_min_mv - 35));
  const ceilMv = $derived(Math.min(3650, pack.cell_max_mv + 35));
  const spanMv = $derived(Math.max(10, ceilMv - floorMv));

  function heightPct(mv: number): number {
    return Math.min(100, Math.max(8, ((mv - floorMv) / spanMv) * 100));
  }
</script>

<div class="cells-grid">
  {#each pack.cell_voltages_mv as mv, idx}
    {@const cellNum = idx + 1}
    {@const isMin = cellNum === pack.cell_min_index}
    {@const isMax = cellNum === pack.cell_max_index}
    <div class="cell-col">
      <span class="cell-mv mono">{(mv / 1000).toFixed(3)}</span>
      <div class="cell-bar-wrap">
        <div
          class="cell-bar"
          class:min={isMin}
          class:max={isMax}
          style="transform: scaleY({heightPct(mv) / 100})"
        ></div>
      </div>
      <span class="cell-idx mono">C{cellNum}</span>
    </div>
  {/each}
</div>

<style>
  .cells-grid {
    display: grid;
    grid-template-columns: repeat(16, minmax(26px, 1fr));
    gap: 6px;
    padding-top: 8px;
    overflow-x: auto;
  }
  .cell-col {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }
  .cell-mv {
    font-size: 10px;
    color: var(--text-muted);
  }
  .cell-bar-wrap {
    width: 100%;
    height: 110px;
    background: var(--surface-elevated);
    border-radius: 5px;
    display: flex;
    align-items: flex-end;
    overflow: hidden;
    border: 1px solid var(--border);
  }
  .cell-bar {
    width: 100%;
    height: 100%;
    background: var(--battery);
    /* Compositor-only: animating height on 160 bars forced layout
       + paint every frame on the Pi GPU. */
    transform-origin: bottom;
    transition: transform 280ms ease;
  }
  .cell-bar.min {
    background: var(--grid);
  }
  .cell-bar.max {
    background: var(--solar);
  }
  .cell-idx {
    font-size: 11px;
    color: var(--text-muted);
  }
</style>
