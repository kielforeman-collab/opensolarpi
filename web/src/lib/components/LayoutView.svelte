<!--
  LayoutView — the layout-mode screen: picks the layout document for
  the active view (or the open settings subpage) and renders it with
  live data. The six screens + 14 settings subpages are the embedded
  LCARdS Studio v2 layouts (web/src/lib/layouts/).
-->
<script lang="ts">
  import LayoutRenderer from './LayoutRenderer.svelte';
  import {
    loadAllLayouts,
    stemForView,
    type ViewKey
  } from '../layout';
  import type { AlertEventRecord, HistoryPoint, SiteSnapshot } from '../types';

  let {
    view,
    snap = null,
    snapshotAt = null,
    history = [],
    alertEvents = null,
    onViewChange
  }: {
    view: ViewKey;
    snap: SiteSnapshot | null;
    snapshotAt: number | null;
    history?: HistoryPoint[];
    alertEvents?: AlertEventRecord[] | null;
    onViewChange: (view: ViewKey) => void;
  } = $props();

  const layouts = loadAllLayouts();

  let settingsSubpage = $state<string | null>(null);
  // Leaving Settings closes any open subpage.
  $effect(() => {
    if (view !== 'settings') settingsSubpage = null;
  });

  const stem = $derived(
    view === 'settings' && settingsSubpage ? settingsSubpage : stemForView(view)
  );
  const doc = $derived(layouts.get(stem) ?? layouts.get(stemForView(view)));

  // Alert mode for the alert band: fault → red, generator/grid down → yellow.
  const alertMode = $derived.by<'green' | 'yellow' | 'red'>(() => {
    if (!snap) return 'green';
    const inv =
      snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0];
    if (inv && inv.fault_codes.length > 0) return 'red';
    if (inv && !inv.grid_present) return 'yellow';
    return 'green';
  });
</script>

{#if doc}
  <LayoutRenderer
    {doc}
    {snap}
    {snapshotAt}
    {history}
    {alertMode}
    {alertEvents}
    activeView={view}
    onNavigate={(v) => {
      settingsSubpage = null;
      onViewChange(v);
    }}
    onSettingsSubpage={(s) => {
      settingsSubpage = s;
    }}
    onSettingsMenu={() => {
      settingsSubpage = null;
    }}
  />
{:else}
  <div class="layout-missing">
    Layout “{stem}” failed to load — check the console for the validation error.
  </div>
{/if}

<style>
  .layout-missing {
    padding: 24px;
    color: #e7442a;
    font-size: 14px;
  }
</style>
